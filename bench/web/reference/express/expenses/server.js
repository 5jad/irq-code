// expenses (bench/web/apps/expenses/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, listen } = createApp(`
CREATE TABLE IF NOT EXISTS expenses (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  amount INTEGER NOT NULL,
  category TEXT NOT NULL
);
`);

app.get("/expenses", user, route((req) =>
  db.prepare("SELECT id, amount, category FROM expenses WHERE owner = ? ORDER BY id").all(req.user.id)));

app.post("/expenses", user, route((req) => {
  const amount = field(req.body, "amount", "int");
  const category = field(req.body, "category", "string");
  if (amount < 1 || amount > 100000000) throw new ApiError(400, "InvalidAmount");
  const length = [...category].length;
  if (length < 1 || length > 50) throw new ApiError(400, "InvalidCategory");
  const info = db.prepare("INSERT INTO expenses (owner, amount, category) VALUES (?, ?, ?)").run(req.user.id, amount, category);
  return { id: Number(info.lastInsertRowid), amount, category };
}));

app.get("/expenses/summary", user, route((req) => {
  const totals = db.prepare("SELECT COUNT(*) AS count, COALESCE(SUM(amount), 0) AS total FROM expenses WHERE owner = ?")
    .get(req.user.id);
  const categories = db.prepare(
    "SELECT category, SUM(amount) AS total FROM expenses WHERE owner = ? GROUP BY category ORDER BY category")
    .all(req.user.id);
  return { count: totals.count, total: totals.total, categories };
}));

app.delete("/expenses/:id", user, route((req) => {
  const info = db.prepare("DELETE FROM expenses WHERE id = ? AND owner = ?").run(recordId(req.params.id), req.user.id);
  if (info.changes === 0) throw new ApiError(404, "NotFound");
}));

listen();
