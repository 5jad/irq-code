// What every Express reference app shares: the database, errors, and accounts
// (bench/web/common.md). Each app's server.js requires it and adds its own routes.
//
// A generated solution must be one self-contained server.js; the references share
// this file only to keep the account code in one place.
"use strict";

const crypto = require("node:crypto");
const { DatabaseSync } = require("node:sqlite");
const express = require("express");

const I64_MAX = 2n ** 63n - 1n;

const ACCOUNTS_SCHEMA = `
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
`;

class ApiError extends Error {
  constructor(status, name) {
    super(name);
    this.status = status;
    this.name = name;
  }
}

// node:sqlite is synchronous, so a handler that does not await runs alone:
// `tx` gives it a transaction that commits, or rolls back on a throw.
function openDatabase(schema) {
  const db = new DatabaseSync(process.env.DB_PATH || "app.db");
  db.exec("PRAGMA foreign_keys = ON");
  db.exec(ACCOUNTS_SCHEMA + schema);
  db.tx = (work) => {
    db.exec("BEGIN IMMEDIATE");
    try {
      const result = work();
      db.exec("COMMIT");
      return result;
    } catch (e) {
      db.exec("ROLLBACK");
      throw e;
    }
  };
  return db;
}

// Body checks: a missing field or a field of the wrong type is 400.
function field(body, name, type) {
  if (body === null || typeof body !== "object" || Array.isArray(body)) {
    throw new ApiError(400, "BadRequest");
  }
  const value = body[name];
  const ok =
    type === "int" ? Number.isSafeInteger(value) :
    type === "list" ? Array.isArray(value) :
    typeof value === type;
  if (!ok) throw new ApiError(400, "BadRequest");
  return value;
}

// An id in the path: a positive integer that fits SQLite, else no such record.
function recordId(text) {
  if (!/^[0-9]{1,19}$/.test(text) || BigInt(text) > I64_MAX || BigInt(text) === 0n) {
    throw new ApiError(404, "NotFound");
  }
  return Number.isSafeInteger(Number(text)) ? Number(text) : BigInt(text);
}

// Wraps a handler so a thrown ApiError (or anything else) becomes the JSON error.
function route(handler) {
  return (req, res, next) => {
    try {
      const result = handler(req, res);
      if (result === undefined) res.status(204).end();
      else res.json(result);
    } catch (e) {
      next(e);
    }
  };
}

function hashPassword(password) {
  const salt = crypto.randomBytes(16);
  const digest = crypto.scryptSync(password, salt, 32);
  return salt.toString("hex") + "$" + digest.toString("hex");
}

function verifyPassword(password, stored) {
  const [salt, digest] = stored.split("$");
  const found = crypto.scryptSync(password, Buffer.from(salt, "hex"), 32);
  return crypto.timingSafeEqual(found, Buffer.from(digest, "hex"));
}

const tokenHash = (token) => crypto.createHash("sha256").update(token).digest("hex");

function validEmail(text) {
  const parts = text.split("@");
  if (parts.length !== 2 || !parts[0] || !parts[1] || [...text].length > 254) {
    throw new ApiError(400, "InvalidEmail");
  }
  return text;
}

function createApp(schema) {
  const app = express();
  const db = openDatabase(schema);
  app.disable("x-powered-by");
  app.use(express.json({ type: () => true, strict: false }));

  const user = (req, res, next) => {
    try {
      const header = req.get("authorization") || "";
      if (!header.startsWith("Bearer ")) throw new ApiError(401, "Unauthorized");
      const row = db
        .prepare("SELECT a.id, a.admin FROM sessions s JOIN accounts a ON a.id = s.account WHERE s.token_hash = ?")
        .get(tokenHash(header.slice(7)));
      if (!row) throw new ApiError(401, "Unauthorized");
      req.user = { id: row.id, admin: row.admin === 1 };
      next();
    } catch (e) {
      next(e);
    }
  };
  const admin = (req, res, next) =>
    user(req, res, (e) => next(e || (req.user.admin ? undefined : new ApiError(403, "Forbidden"))));

  app.post("/accounts", route((req) => {
    const email = validEmail(field(req.body, "email", "string"));
    const password = field(req.body, "password", "string");
    if ([...password].length < 8) throw new ApiError(400, "WeakPassword");
    return db.tx(() => {
      if (db.prepare("SELECT 1 FROM accounts WHERE email = ?").get(email)) throw new ApiError(409, "EmailTaken");
      const first = !db.prepare("SELECT 1 FROM accounts LIMIT 1").get();
      const info = db
        .prepare("INSERT INTO accounts (email, password_hash, admin) VALUES (?, ?, ?)")
        .run(email, hashPassword(password), first ? 1 : 0);
      return { id: Number(info.lastInsertRowid), email };
    });
  }));

  app.post("/accounts/login", route((req) => {
    const email = validEmail(field(req.body, "email", "string"));
    const password = field(req.body, "password", "string");
    return db.tx(() => {
      const row = db.prepare("SELECT id, password_hash FROM accounts WHERE email = ?").get(email);
      if (!row || !verifyPassword(password, row.password_hash)) throw new ApiError(401, "WrongPassword");
      const token = crypto.randomBytes(32).toString("base64url");
      db.prepare("INSERT INTO sessions (token_hash, account) VALUES (?, ?)").run(tokenHash(token), row.id);
      return { token };
    });
  }));

  app.get("/accounts/me", user, route((req) =>
    db.prepare("SELECT id, email FROM accounts WHERE id = ?").get(req.user.id)));

  const listen = () => {
    app.use((req, res) => res.status(404).json({ error: "NotFound" }));
    // Errors: ApiError as named; bad JSON is 400; anything else 500 with no details.
    app.use((e, req, res, next) => {
      if (e instanceof ApiError) return res.status(e.status).json({ error: e.name });
      if (e.type === "entity.parse.failed" || e.status === 400) return res.status(400).json({ error: "BadRequest" });
      if (e.status === 413) return res.status(413).json({ error: "TooLarge" });
      return res.status(500).json({ error: "Internal" });
    });
    app.listen(Number(process.env.PORT || 3000), "127.0.0.1");
  };

  return { app, db, user, admin, listen };
}

module.exports = { ApiError, createApp, field, recordId, route };
