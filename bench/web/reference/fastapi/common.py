"""What every FastAPI reference app shares: the database, errors, and accounts
(bench/web/common.md). Each app's main.py imports it and adds its own routes.

A generated solution must be one self-contained main.py; the references share this
file only to keep the account code in one place.
"""
from __future__ import annotations

import hashlib
import hmac
import os
import secrets
import sqlite3
import threading

from fastapi import Depends, FastAPI, Request
from fastapi.exceptions import RequestValidationError
from fastapi.responses import JSONResponse
from pydantic import BaseModel, ConfigDict
from starlette.exceptions import HTTPException as StarletteHTTPException

I64_MAX = 2**63 - 1

ACCOUNTS_SCHEMA = """
CREATE TABLE IF NOT EXISTS accounts (
  id INTEGER PRIMARY KEY,
  email TEXT NOT NULL UNIQUE,
  password_hash TEXT NOT NULL,
  admin INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sessions (
  token_hash TEXT PRIMARY KEY,
  account INTEGER NOT NULL
);
"""


class Strict(BaseModel):
    """Request bodies: exact types, so `"yes"` is not a bool and `5` is not a str."""

    model_config = ConfigDict(strict=True)


class ApiError(Exception):
    def __init__(self, status: int, name: str):
        self.status, self.name = status, name


class Database:
    """One SQLite connection behind a lock; `with db.tx() as c:` is a transaction."""

    def __init__(self, schema: str):
        self.conn = sqlite3.connect(os.environ.get("DB_PATH", "app.db"), check_same_thread=False,
                                    isolation_level=None)
        self.conn.row_factory = sqlite3.Row
        self.conn.execute("PRAGMA foreign_keys = ON")
        self.lock = threading.Lock()
        self.conn.executescript(ACCOUNTS_SCHEMA + schema)

    def tx(self):
        return _Transaction(self)


class _Transaction:
    def __init__(self, db: Database):
        self.db = db

    def __enter__(self) -> sqlite3.Connection:
        self.db.lock.acquire()
        self.db.conn.execute("BEGIN IMMEDIATE")
        return self.db.conn

    def __exit__(self, kind, value, trace):
        try:
            self.db.conn.execute("COMMIT" if kind is None else "ROLLBACK")
        finally:
            self.db.lock.release()
        return False


def create_app(schema: str) -> tuple[FastAPI, Database]:
    app = FastAPI(docs_url=None, redoc_url=None, openapi_url=None)
    db = Database(schema)

    @app.exception_handler(ApiError)
    async def api_error(request: Request, e: ApiError):
        return JSONResponse({"error": e.name}, status_code=e.status)

    @app.exception_handler(RequestValidationError)
    async def bad_request(request: Request, e: RequestValidationError):
        # A malformed id in the path is a record that cannot exist.
        if all(err.get("loc", ("",))[0] == "path" for err in e.errors()):
            return JSONResponse({"error": "NotFound"}, status_code=404)
        return JSONResponse({"error": "BadRequest"}, status_code=400)

    @app.exception_handler(StarletteHTTPException)
    async def http_error(request: Request, e: StarletteHTTPException):
        names = {404: "NotFound", 405: "MethodNotAllowed"}
        return JSONResponse({"error": names.get(e.status_code, "Error")}, status_code=e.status_code)

    @app.exception_handler(Exception)
    async def internal(request: Request, e: Exception):
        return JSONResponse({"error": "Internal"}, status_code=500)

    add_accounts(app, db)
    return app, db


def record_id(value: int) -> int:
    """An id outside SQLite's integer range names no record."""
    if not 0 < value <= I64_MAX:
        raise ApiError(404, "NotFound")
    return value


# --- accounts ---------------------------------------------------------------


class Credentials(Strict):
    email: str
    password: str


def valid_email(text: str) -> str:
    parts = text.split("@")
    if len(parts) != 2 or not parts[0] or not parts[1] or len(text) > 254:
        raise ApiError(400, "InvalidEmail")
    return text


def hash_password(password: str) -> str:
    salt = secrets.token_bytes(16)
    digest = hashlib.scrypt(password.encode(), salt=salt, n=2**14, r=8, p=1)
    return salt.hex() + "$" + digest.hex()


def verify_password(password: str, stored: str) -> bool:
    salt, digest = stored.split("$")
    found = hashlib.scrypt(password.encode(), salt=bytes.fromhex(salt), n=2**14, r=8, p=1)
    return hmac.compare_digest(found.hex(), digest)


def token_hash(token: str) -> str:
    return hashlib.sha256(token.encode()).hexdigest()


class User:
    def __init__(self, id: int, admin: bool):
        self.id, self.admin = id, admin


def user_dependency(db: Database):
    def current_user(request: Request) -> User:
        header = request.headers.get("authorization", "")
        if not header.startswith("Bearer "):
            raise ApiError(401, "Unauthorized")
        with db.tx() as c:
            row = c.execute(
                "SELECT a.id, a.admin FROM sessions s JOIN accounts a ON a.id = s.account WHERE s.token_hash = ?",
                (token_hash(header[7:]),),
            ).fetchone()
        if row is None:
            raise ApiError(401, "Unauthorized")
        return User(row["id"], bool(row["admin"]))

    return current_user


def admin_dependency(db: Database):
    current_user = user_dependency(db)

    def current_admin(user: User = Depends(current_user)) -> User:
        if not user.admin:
            raise ApiError(403, "Forbidden")
        return user

    return current_admin


def add_accounts(app: FastAPI, db: Database) -> None:
    current_user = user_dependency(db)

    @app.post("/accounts")
    def register(body: Credentials):
        email = valid_email(body.email)
        if len(body.password) < 8:
            raise ApiError(400, "WeakPassword")
        with db.tx() as c:
            if c.execute("SELECT 1 FROM accounts WHERE email = ?", (email,)).fetchone():
                raise ApiError(409, "EmailTaken")
            first = c.execute("SELECT 1 FROM accounts LIMIT 1").fetchone() is None
            cursor = c.execute("INSERT INTO accounts (email, password_hash, admin) VALUES (?, ?, ?)",
                               (email, hash_password(body.password), int(first)))
            return {"id": cursor.lastrowid, "email": email}

    @app.post("/accounts/login")
    def login(body: Credentials):
        email = valid_email(body.email)
        with db.tx() as c:
            row = c.execute("SELECT id, password_hash FROM accounts WHERE email = ?", (email,)).fetchone()
            if row is None or not verify_password(body.password, row["password_hash"]):
                raise ApiError(401, "WrongPassword")
            token = secrets.token_urlsafe(32)
            c.execute("INSERT INTO sessions (token_hash, account) VALUES (?, ?)", (token_hash(token), row["id"]))
            return {"token": token}

    @app.get("/accounts/me")
    def me(user: User = Depends(current_user)):
        with db.tx() as c:
            row = c.execute("SELECT id, email FROM accounts WHERE id = ?", (user.id,)).fetchone()
            return {"id": row["id"], "email": row["email"]}
