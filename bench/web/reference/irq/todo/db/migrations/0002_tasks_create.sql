CREATE TABLE tasks (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL,
  title TEXT NOT NULL,
  done INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1))
);
CREATE INDEX tasks_by_owner ON tasks (owner);
