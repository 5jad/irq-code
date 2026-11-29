// notes (bench/web/apps/notes/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, listen } = createApp(`
CREATE TABLE IF NOT EXISTS notes (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  text TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS shares (
  note INTEGER NOT NULL REFERENCES notes(id),
  reader INTEGER NOT NULL REFERENCES accounts(id),
  PRIMARY KEY (note, reader)
);
`);

const VISIBLE = "(owner = ? OR id IN (SELECT note FROM shares WHERE reader = ?))";

function checkText(text) {
  const length = [...text].length;
  if (length < 1 || length > 5000) throw new ApiError(400, "InvalidText");
  return text;
}

function seen(caller, id) {
  const row = db.prepare(`SELECT id, owner, text FROM notes WHERE id = ? AND ${VISIBLE}`).get(recordId(id), caller, caller);
  if (!row) throw new ApiError(404, "NotFound");
  return { ...row };
}

function owned(caller, id) {
  const note = seen(caller, id);
  if (note.owner !== caller) throw new ApiError(403, "NotOwner");
  return note;
}

app.get("/notes", user, route((req) =>
  db.prepare(`SELECT id, owner, text FROM notes WHERE ${VISIBLE} ORDER BY id`).all(req.user.id, req.user.id)));

app.post("/notes", user, route((req) => {
  const text = checkText(field(req.body, "text", "string"));
  const info = db.prepare("INSERT INTO notes (owner, text) VALUES (?, ?)").run(req.user.id, text);
  return { id: Number(info.lastInsertRowid), owner: req.user.id, text };
}));

app.get("/notes/:id", user, route((req) => seen(req.user.id, req.params.id)));

app.patch("/notes/:id", user, route((req) => db.tx(() => {
  const note = owned(req.user.id, req.params.id);
  const text = checkText(field(req.body, "text", "string"));
  db.prepare("UPDATE notes SET text = ? WHERE id = ?").run(text, note.id);
  return { ...note, text };
})));

app.delete("/notes/:id", user, route((req) => {
  db.tx(() => {
    const note = owned(req.user.id, req.params.id);
    db.prepare("DELETE FROM shares WHERE note = ?").run(note.id);
    db.prepare("DELETE FROM notes WHERE id = ?").run(note.id);
  });
}));

app.post("/notes/:id/shares", user, route((req) => {
  db.tx(() => {
    const note = owned(req.user.id, req.params.id);
    const email = field(req.body, "email", "string");
    const reader = db.prepare("SELECT id FROM accounts WHERE email = ?").get(email);
    if (!reader) throw new ApiError(404, "NoSuchAccount");
    if (reader.id !== note.owner) {
      db.prepare("INSERT OR IGNORE INTO shares (note, reader) VALUES (?, ?)").run(note.id, reader.id);
    }
  });
}));

listen();
