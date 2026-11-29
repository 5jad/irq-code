// library (bench/web/apps/library/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, admin, listen } = createApp(`
CREATE TABLE IF NOT EXISTS books (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  holder INTEGER REFERENCES accounts(id)
);
`);

const book = (row) => ({ id: row.id, title: row.title, available: row.holder === null });

function findBook(id) {
  const row = db.prepare("SELECT id, title, holder FROM books WHERE id = ?").get(recordId(id));
  if (!row) throw new ApiError(404, "NotFound");
  return row;
}

app.get("/books", route(() => db.prepare("SELECT id, title, holder FROM books ORDER BY id").all().map(book)));

app.post("/books", admin, route((req) => {
  const title = field(req.body, "title", "string");
  const length = [...title].length;
  if (length < 1 || length > 200) throw new ApiError(400, "InvalidTitle");
  const info = db.prepare("INSERT INTO books (title) VALUES (?)").run(title);
  return { id: Number(info.lastInsertRowid), title, available: true };
}));

app.post("/books/:id/borrow", user, route((req) => db.tx(() => {
  const row = findBook(req.params.id);
  if (row.holder !== null) throw new ApiError(409, "Unavailable");
  const held = db.prepare("SELECT COUNT(*) AS n FROM books WHERE holder = ?").get(req.user.id).n;
  if (held >= 3) throw new ApiError(409, "LimitReached");
  db.prepare("UPDATE books SET holder = ? WHERE id = ?").run(req.user.id, row.id);
  return { id: row.id, title: row.title, available: false };
})));

app.post("/books/:id/return", user, route((req) => db.tx(() => {
  const row = findBook(req.params.id);
  if (row.holder !== req.user.id) throw new ApiError(409, "NotBorrowed");
  db.prepare("UPDATE books SET holder = NULL WHERE id = ?").run(row.id);
  return { id: row.id, title: row.title, available: true };
})));

app.get("/loans", user, route((req) =>
  db.prepare("SELECT id, title FROM books WHERE holder = ? ORDER BY id").all(req.user.id)));

listen();
