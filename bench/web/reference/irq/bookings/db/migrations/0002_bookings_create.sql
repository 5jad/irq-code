-- Both tables belong to the bookings feature: a booking must check its room, and the
-- rooms feature reads its bookings through the bookings service.
CREATE TABLE rooms (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL
);
CREATE TABLE bookings (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL,
  room INTEGER NOT NULL,
  start INTEGER NOT NULL,
  end INTEGER NOT NULL
);
CREATE INDEX bookings_by_room ON bookings (room);
