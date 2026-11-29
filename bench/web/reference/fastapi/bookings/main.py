"""bookings (bench/web/apps/bookings/spec.md) with FastAPI."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends, Response  # noqa: E402

from common import ApiError, Strict, User, admin_dependency, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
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
""")
current_user = user_dependency(db)
current_admin = admin_dependency(db)


class NewRoom(Strict):
    name: str


class NewBooking(Strict):
    room: int
    start: int
    end: int


def find_room(c, id: int) -> dict:
    row = c.execute("SELECT id, name FROM rooms WHERE id = ?", (record_id(id),)).fetchone()
    if row is None:
        raise ApiError(404, "NotFound")
    return dict(row)


@app.get("/rooms")
def list_rooms():
    with db.tx() as c:
        return [dict(r) for r in c.execute("SELECT id, name FROM rooms ORDER BY id")]


@app.post("/rooms")
def create_room(body: NewRoom, user: User = Depends(current_admin)):
    if not 1 <= len(body.name) <= 100:
        raise ApiError(400, "InvalidName")
    with db.tx() as c:
        cursor = c.execute("INSERT INTO rooms (name) VALUES (?)", (body.name,))
        return {"id": cursor.lastrowid, "name": body.name}


@app.get("/rooms/{id}/bookings")
def room_bookings(id: int):
    with db.tx() as c:
        room = find_room(c, id)
        rows = c.execute('SELECT "start", "end" FROM bookings WHERE room = ? ORDER BY "start"', (room["id"],))
        return [dict(r) for r in rows]


@app.post("/bookings")
def create_booking(body: NewBooking, user: User = Depends(current_user)):
    if not 0 <= body.start < body.end <= 8760:
        raise ApiError(400, "InvalidTime")
    with db.tx() as c:
        room = find_room(c, body.room)
        clash = c.execute('SELECT 1 FROM bookings WHERE room = ? AND "start" < ? AND ? < "end"',
                          (room["id"], body.end, body.start)).fetchone()
        if clash:
            raise ApiError(409, "Overlap")
        cursor = c.execute('INSERT INTO bookings (owner, room, "start", "end") VALUES (?, ?, ?, ?)',
                           (user.id, room["id"], body.start, body.end))
        return {"id": cursor.lastrowid, "room": room["id"], "start": body.start, "end": body.end}


@app.get("/bookings")
def list_bookings(user: User = Depends(current_user)):
    with db.tx() as c:
        rows = c.execute('SELECT id, room, "start", "end" FROM bookings WHERE owner = ? ORDER BY id', (user.id,))
        return [dict(r) for r in rows]


@app.delete("/bookings/{id}", status_code=204)
def cancel_booking(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        if c.execute("DELETE FROM bookings WHERE id = ? AND owner = ?", (record_id(id), user.id)).rowcount == 0:
            raise ApiError(404, "NotFound")
    return Response(status_code=204)
