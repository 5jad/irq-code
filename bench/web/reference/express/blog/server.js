// blog (bench/web/apps/blog/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, listen } = createApp(`
CREATE TABLE IF NOT EXISTS posts (
  id INTEGER PRIMARY KEY,
  author INTEGER NOT NULL REFERENCES accounts(id),
  title TEXT NOT NULL,
  content TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS comments (
  id INTEGER PRIMARY KEY,
  post INTEGER NOT NULL REFERENCES posts(id),
  author INTEGER NOT NULL REFERENCES accounts(id),
  text TEXT NOT NULL
);
`);

const length = (s) => [...s].length;
const escape = (s) =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

function findPost(id) {
  const row = db.prepare("SELECT id, author, title, content FROM posts WHERE id = ?").get(recordId(id));
  if (!row) throw new ApiError(404, "NotFound");
  return { ...row };
}

const comments = (post) =>
  db.prepare("SELECT id, post, author, text FROM comments WHERE post = ? ORDER BY id").all(post).map((r) => ({ ...r }));

app.get("/posts", route(() => db.prepare("SELECT id, author, title FROM posts ORDER BY id").all()));

app.post("/posts", user, route((req) => {
  const title = field(req.body, "title", "string");
  const content = field(req.body, "content", "string");
  if (length(title) < 1 || length(title) > 200) throw new ApiError(400, "InvalidTitle");
  if (length(content) < 1 || length(content) > 10000) throw new ApiError(400, "InvalidContent");
  const info = db.prepare("INSERT INTO posts (author, title, content) VALUES (?, ?, ?)").run(req.user.id, title, content);
  return { id: Number(info.lastInsertRowid), author: req.user.id, title, content };
}));

app.get("/posts/:id", route((req) => findPost(req.params.id)));

app.delete("/posts/:id", user, route((req) => {
  db.tx(() => {
    const post = findPost(req.params.id);
    if (post.author !== req.user.id && !req.user.admin) throw new ApiError(403, "NotAuthor");
    db.prepare("DELETE FROM comments WHERE post = ?").run(post.id);
    db.prepare("DELETE FROM posts WHERE id = ?").run(post.id);
  });
}));

app.get("/posts/:id/comments", route((req) => comments(findPost(req.params.id).id)));

app.post("/posts/:id/comments", user, route((req) => {
  const text = field(req.body, "text", "string");
  if (length(text) < 1 || length(text) > 1000) throw new ApiError(400, "InvalidText");
  const post = findPost(req.params.id);
  const info = db.prepare("INSERT INTO comments (post, author, text) VALUES (?, ?, ?)").run(post.id, req.user.id, text);
  return { id: Number(info.lastInsertRowid), post: post.id, author: req.user.id, text };
}));

app.get("/posts/:id/page", (req, res, next) => {
  try {
    const post = findPost(req.params.id);
    const items = comments(post.id).map((c) => `<li>${escape(c.text)}</li>`).join("");
    res.type("html").send(
      `<!doctype html><html><head><meta charset="utf-8"><title>${escape(post.title)}</title></head>` +
      `<body><h1>${escape(post.title)}</h1><p>${escape(post.content)}</p><ul>${items}</ul></body></html>`);
  } catch (e) {
    next(e);
  }
});

listen();
