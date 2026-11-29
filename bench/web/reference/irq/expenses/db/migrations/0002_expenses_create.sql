CREATE TABLE expenses (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL,
  amount INTEGER NOT NULL CHECK (amount BETWEEN 1 AND 100000000),
  category TEXT NOT NULL
);
CREATE INDEX expenses_by_owner ON expenses (owner);
