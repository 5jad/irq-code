// polls (bench/web/apps/polls/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, listen } = createApp(`
CREATE TABLE IF NOT EXISTS polls (
  id INTEGER PRIMARY KEY,
  author INTEGER NOT NULL REFERENCES accounts(id),
  question TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS options (
  poll INTEGER NOT NULL REFERENCES polls(id),
  position INTEGER NOT NULL,
  text TEXT NOT NULL,
  PRIMARY KEY (poll, position)
);
CREATE TABLE IF NOT EXISTS votes (
  poll INTEGER NOT NULL REFERENCES polls(id),
  voter INTEGER NOT NULL REFERENCES accounts(id),
  position INTEGER NOT NULL,
  PRIMARY KEY (poll, voter)
);
`);

const length = (s) => [...s].length;

function findPoll(id) {
  const row = db.prepare("SELECT id, question FROM polls WHERE id = ?").get(id);
  if (!row) throw new ApiError(404, "NotFound");
  const options = db.prepare(
    "SELECT o.position AS id, o.text, COUNT(v.voter) AS votes FROM options o " +
    "LEFT JOIN votes v ON v.poll = o.poll AND v.position = o.position " +
    "WHERE o.poll = ? GROUP BY o.position, o.text ORDER BY o.position").all(row.id);
  return { id: row.id, question: row.question, options };
}

app.get("/polls", route(() => db.prepare("SELECT id, question FROM polls ORDER BY id").all()));

app.post("/polls", user, route((req) => {
  const question = field(req.body, "question", "string");
  const options = field(req.body, "options", "list");
  if (!options.every((o) => typeof o === "string")) throw new ApiError(400, "BadRequest");
  if (length(question) < 1 || length(question) > 200) throw new ApiError(400, "InvalidQuestion");
  if (options.length < 2 || options.length > 10 || !options.every((o) => length(o) >= 1 && length(o) <= 100)) {
    throw new ApiError(400, "InvalidOptions");
  }
  return db.tx(() => {
    const id = Number(db.prepare("INSERT INTO polls (author, question) VALUES (?, ?)").run(req.user.id, question).lastInsertRowid);
    options.forEach((text, i) => db.prepare("INSERT INTO options (poll, position, text) VALUES (?, ?, ?)").run(id, i + 1, text));
    return findPoll(id);
  });
}));

app.get("/polls/:id", route((req) => findPoll(recordId(req.params.id))));

app.post("/polls/:id/votes", user, route((req) => {
  const option = field(req.body, "option", "int");
  return db.tx(() => {
    const poll = findPoll(recordId(req.params.id));
    if (option < 1 || option > poll.options.length) throw new ApiError(400, "InvalidOption");
    if (db.prepare("SELECT 1 FROM votes WHERE poll = ? AND voter = ?").get(poll.id, req.user.id)) {
      throw new ApiError(409, "AlreadyVoted");
    }
    db.prepare("INSERT INTO votes (poll, voter, position) VALUES (?, ?, ?)").run(poll.id, req.user.id, option);
    return findPoll(poll.id);
  });
}));

listen();
