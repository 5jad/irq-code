// bookings (bench/web/apps/bookings/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, admin, listen } = createApp(`
CREATE TABLE IF NOT EXISTS rooms (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS bookings (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  room INTEGER NOT NULL REFERENCES rooms(id),
  "start" INTEGER NOT NULL,
  "end" INTEGER NOT NULL
);
`);

function findRoom(id) {
  const row = db.prepare("SELECT id, name FROM rooms WHERE id = ?").get(id);
  if (!row) throw new ApiError(404, "NotFound");
  return row;
}

app.get("/rooms", route(() => db.prepare("SELECT id, name FROM rooms ORDER BY id").all()));

app.post("/rooms", admin, route((req) => {
  const name = field(req.body, "name", "string");
  const length = [...name].length;
  if (length < 1 || length > 100) throw new ApiError(400, "InvalidName");
  const info = db.prepare("INSERT INTO rooms (name) VALUES (?)").run(name);
  return { id: Number(info.lastInsertRowid), name };
}));

app.get("/rooms/:id/bookings", route((req) => {
  const room = findRoom(recordId(req.params.id));
  return db.prepare('SELECT "start", "end" FROM bookings WHERE room = ? ORDER BY "start"').all(room.id);
}));

app.post("/bookings", user, route((req) => {
  const roomId = field(req.body, "room", "int");
  const start = field(req.body, "start", "int");
  const end = field(req.body, "end", "int");
  if (!(start >= 0 && start < end && end <= 8760)) throw new ApiError(400, "InvalidTime");
  return db.tx(() => {
    const room = findRoom(roomId);
    const clash = db.prepare('SELECT 1 FROM bookings WHERE room = ? AND "start" < ? AND ? < "end"').get(room.id, end, start);
    if (clash) throw new ApiError(409, "Overlap");
    const info = db.prepare('INSERT INTO bookings (owner, room, "start", "end") VALUES (?, ?, ?, ?)')
      .run(req.user.id, room.id, start, end);
    return { id: Number(info.lastInsertRowid), room: room.id, start, end };
  });
}));

app.get("/bookings", user, route((req) =>
  db.prepare('SELECT id, room, "start", "end" FROM bookings WHERE owner = ? ORDER BY id').all(req.user.id)));

app.delete("/bookings/:id", user, route((req) => {
  const info = db.prepare("DELETE FROM bookings WHERE id = ? AND owner = ?").run(recordId(req.params.id), req.user.id);
  if (info.changes === 0) throw new ApiError(404, "NotFound");
}));

listen();
