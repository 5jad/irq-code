CREATE TABLE orders (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL,
  product INTEGER NOT NULL,
  quantity INTEGER NOT NULL,
  total INTEGER NOT NULL
);
CREATE INDEX orders_by_owner ON orders (owner);
