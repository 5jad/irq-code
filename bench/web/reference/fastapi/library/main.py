"""library (bench/web/apps/library/spec.md) with FastAPI."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends  # noqa: E402

from common import ApiError, Strict, User, admin_dependency, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
CREATE TABLE IF NOT EXISTS books (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  holder INTEGER REFERENCES accounts(id)
);
""")
current_user = user_dependency(db)
current_admin = admin_dependency(db)


class NewBook(Strict):
    title: str


def book(row) -> dict:
    return {"id": row["id"], "title": row["title"], "available": row["holder"] is None}


def find_book(c, id: int):
    row = c.execute("SELECT id, title, holder FROM books WHERE id = ?", (record_id(id),)).fetchone()
    if row is None:
        raise ApiError(404, "NotFound")
    return row


@app.get("/books")
def list_books():
    with db.tx() as c:
        return [book(r) for r in c.execute("SELECT id, title, holder FROM books ORDER BY id")]


@app.post("/books")
def create_book(body: NewBook, user: User = Depends(current_admin)):
    if not 1 <= len(body.title) <= 200:
        raise ApiError(400, "InvalidTitle")
    with db.tx() as c:
        cursor = c.execute("INSERT INTO books (title) VALUES (?)", (body.title,))
        return {"id": cursor.lastrowid, "title": body.title, "available": True}


@app.post("/books/{id}/borrow")
def borrow(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        row = find_book(c, id)
        if row["holder"] is not None:
            raise ApiError(409, "Unavailable")
        held = c.execute("SELECT COUNT(*) FROM books WHERE holder = ?", (user.id,)).fetchone()[0]
        if held >= 3:
            raise ApiError(409, "LimitReached")
        c.execute("UPDATE books SET holder = ? WHERE id = ?", (user.id, row["id"]))
        return {"id": row["id"], "title": row["title"], "available": False}


@app.post("/books/{id}/return")
def give_back(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        row = find_book(c, id)
        if row["holder"] != user.id:
            raise ApiError(409, "NotBorrowed")
        c.execute("UPDATE books SET holder = NULL WHERE id = ?", (row["id"],))
        return {"id": row["id"], "title": row["title"], "available": True}


@app.get("/loans")
def loans(user: User = Depends(current_user)):
    with db.tx() as c:
        return [dict(r) for r in c.execute("SELECT id, title FROM books WHERE holder = ? ORDER BY id", (user.id,))]
