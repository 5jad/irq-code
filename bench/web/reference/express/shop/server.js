// shop (bench/web/apps/shop/spec.md) with Express.
"use strict";

const { ApiError, createApp, field, recordId, route } = require("../common.js");

const { app, db, user, admin, listen } = createApp(`
CREATE TABLE IF NOT EXISTS products (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  price INTEGER NOT NULL,
  stock INTEGER NOT NULL CHECK (stock >= 0)
);
CREATE TABLE IF NOT EXISTS orders (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  product INTEGER NOT NULL REFERENCES products(id),
  quantity INTEGER NOT NULL,
  total INTEGER NOT NULL
);
`);

function findProduct(id) {
  const row = db.prepare("SELECT id, name, price, stock FROM products WHERE id = ?").get(id);
  if (!row) throw new ApiError(404, "NotFound");
  return { ...row };
}

app.get("/products", route(() => db.prepare("SELECT id, name, price, stock FROM products ORDER BY id").all()));

app.post("/products", admin, route((req) => {
  const name = field(req.body, "name", "string");
  const price = field(req.body, "price", "int");
  const stock = field(req.body, "stock", "int");
  const length = [...name].length;
  if (length < 1 || length > 100) throw new ApiError(400, "InvalidName");
  if (price < 1 || price > 1000000) throw new ApiError(400, "InvalidPrice");
  if (stock < 0 || stock > 1000000) throw new ApiError(400, "InvalidStock");
  const info = db.prepare("INSERT INTO products (name, price, stock) VALUES (?, ?, ?)").run(name, price, stock);
  return { id: Number(info.lastInsertRowid), name, price, stock };
}));

app.get("/products/:id", route((req) => findProduct(recordId(req.params.id))));

app.post("/orders", user, route((req) => {
  const productId = field(req.body, "product", "int");
  const quantity = field(req.body, "quantity", "int");
  if (quantity < 1 || quantity > 100) throw new ApiError(400, "InvalidQuantity");
  return db.tx(() => {
    const product = findProduct(productId);
    if (product.stock < quantity) throw new ApiError(409, "OutOfStock");
    const total = product.price * quantity;
    db.prepare("UPDATE products SET stock = stock - ? WHERE id = ?").run(quantity, product.id);
    const info = db.prepare("INSERT INTO orders (owner, product, quantity, total) VALUES (?, ?, ?, ?)")
      .run(req.user.id, product.id, quantity, total);
    return { id: Number(info.lastInsertRowid), product: product.id, quantity, total };
  });
}));

app.get("/orders", user, route((req) =>
  db.prepare("SELECT id, product, quantity, total FROM orders WHERE owner = ? ORDER BY id").all(req.user.id)));

app.get("/orders/:id", user, route((req) => {
  const row = db.prepare("SELECT id, product, quantity, total FROM orders WHERE id = ? AND owner = ?")
    .get(recordId(req.params.id), req.user.id);
  if (!row) throw new ApiError(404, "NotFound");
  return row;
}));

listen();
