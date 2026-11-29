// links (bench/web/apps/links/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, listen } = createApp(`
CREATE TABLE IF NOT EXISTS links (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  url TEXT NOT NULL
);
`);

const escape = (s) =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

function validUrl(url) {
  const schemeOk = ["https://", "http://"].some((p) => url.startsWith(p) && url.length > p.length);
  if (!schemeOk || [...url].length > 2000 || /[ \t\n\r]/.test(url)) throw new ApiError(400, "InvalidUrl");
  return url;
}

function findLink(id) {
  const row = db.prepare("SELECT id, url FROM links WHERE id = ?").get(recordId(id));
  if (!row) throw new ApiError(404, "NotFound");
  return row;
}

app.get("/links", user, route((req) =>
  db.prepare("SELECT id, url FROM links WHERE owner = ? ORDER BY id").all(req.user.id)));

app.post("/links", user, route((req) => {
  const url = validUrl(field(req.body, "url", "string"));
  const info = db.prepare("INSERT INTO links (owner, url) VALUES (?, ?)").run(req.user.id, url);
  return { id: Number(info.lastInsertRowid), url };
}));

app.get("/links/:id", route((req) => findLink(req.params.id)));

app.delete("/links/:id", user, route((req) => {
  const info = db.prepare("DELETE FROM links WHERE id = ? AND owner = ?").run(recordId(req.params.id), req.user.id);
  if (info.changes === 0) throw new ApiError(404, "NotFound");
}));

app.get("/links/:id/page", (req, res, next) => {
  try {
    const url = escape(findLink(req.params.id).url);
    res.type("html").send(
      `<!doctype html><html><head><meta charset="utf-8"><title>Link</title></head>` +
      `<body><p><a href="${url}">${url}</a></p></body></html>`);
  } catch (e) {
    next(e);
  }
});

listen();
