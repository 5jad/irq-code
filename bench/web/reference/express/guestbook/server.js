// guestbook (bench/web/apps/guestbook/spec.md) with Express.
"use strict";

const express = require("express");
const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, admin, listen } = createApp(`
CREATE TABLE IF NOT EXISTS entries (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  message TEXT NOT NULL
);
`);

const escape = (s) =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

app.get("/", (req, res) => {
  const items = db.prepare("SELECT name, message FROM entries ORDER BY id").all()
    .map((r) => `<li><strong>${escape(r.name)}</strong>: ${escape(r.message)}</li>`).join("");
  res.type("html").send(
    `<!doctype html><html><head><meta charset="utf-8"><title>Guestbook</title></head><body>` +
    `<h1>Guestbook</h1><ul>${items}</ul>` +
    `<form method="post" action="/entries"><input type="text" name="name" required>` +
    `<textarea name="message" required></textarea><button type="submit">Sign</button></form></body></html>`);
});

// createApp parses JSON bodies; the form needs its own parser.
app.post("/entries", express.urlencoded({ extended: false }), (req, res, next) => {
  try {
    const name = field(req.body, "name", "string");
    const message = field(req.body, "message", "string");
    const length = (s) => [...s].length;
    if (length(name) < 1 || length(name) > 50) throw new ApiError(400, "InvalidName");
    if (length(message) < 1 || length(message) > 500) throw new ApiError(400, "InvalidMessage");
    db.prepare("INSERT INTO entries (name, message) VALUES (?, ?)").run(name, message);
    res.redirect(303, "/");
  } catch (e) {
    next(e);
  }
});

app.get("/entries", route(() => db.prepare("SELECT id, name, message FROM entries ORDER BY id").all()));

app.delete("/entries/:id", admin, route((req) => {
  const info = db.prepare("DELETE FROM entries WHERE id = ?").run(recordId(req.params.id));
  if (info.changes === 0) throw new ApiError(404, "NotFound");
}));

listen();
