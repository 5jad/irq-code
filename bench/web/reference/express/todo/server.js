// todo (bench/web/apps/todo/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, admin, listen } = createApp(`
CREATE TABLE IF NOT EXISTS tasks (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  title TEXT NOT NULL,
  done INTEGER NOT NULL DEFAULT 0
);
`);

const task = (row) => ({ id: row.id, title: row.title, done: row.done === 1 });

function ownTask(owner, id) {
  const row = db.prepare("SELECT id, title, done FROM tasks WHERE id = ? AND owner = ?").get(id, owner);
  if (!row) throw new ApiError(404, "NotFound");
  return row;
}

app.get("/tasks", user, route((req) =>
  db.prepare("SELECT id, title, done FROM tasks WHERE owner = ? ORDER BY id").all(req.user.id).map(task)));

app.post("/tasks", user, route((req) => {
  const title = field(req.body, "title", "string");
  const length = [...title].length;
  if (length < 1 || length > 200) throw new ApiError(400, "InvalidTitle");
  const info = db.prepare("INSERT INTO tasks (owner, title) VALUES (?, ?)").run(req.user.id, title);
  return { id: Number(info.lastInsertRowid), title, done: false };
}));

app.get("/tasks/all", admin, route(() =>
  db.prepare("SELECT id, title, done, owner FROM tasks ORDER BY id").all()
    .map((row) => ({ ...task(row), owner: row.owner }))));

app.get("/tasks/:id", user, route((req) => task(ownTask(req.user.id, recordId(req.params.id)))));

app.patch("/tasks/:id", user, route((req) => {
  const id = recordId(req.params.id);
  const done = field(req.body, "done", "boolean");
  return db.tx(() => {
    ownTask(req.user.id, id);
    db.prepare("UPDATE tasks SET done = ? WHERE id = ?").run(done ? 1 : 0, id);
    return task(ownTask(req.user.id, id));
  });
}));

app.delete("/tasks/:id", user, route((req) => {
  const id = recordId(req.params.id);
  db.tx(() => {
    ownTask(req.user.id, id);
    db.prepare("DELETE FROM tasks WHERE id = ?").run(id);
  });
}));

listen();
