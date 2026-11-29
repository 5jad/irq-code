CREATE TABLE links (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL,
  url TEXT NOT NULL
);
CREATE INDEX links_by_owner ON links (owner);
