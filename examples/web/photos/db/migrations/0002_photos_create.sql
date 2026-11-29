CREATE TABLE photos (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL,
  title TEXT NOT NULL,
  file TEXT NOT NULL,
  name TEXT NOT NULL,
  type TEXT NOT NULL,
  size INTEGER NOT NULL
);
CREATE INDEX photos_by_owner ON photos (owner);
