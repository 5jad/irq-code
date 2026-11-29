-- `holder` is the account that holds the book now, or 0 when it is on the shelf.
CREATE TABLE books (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  holder INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX books_by_holder ON books (holder);
