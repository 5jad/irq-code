"""shop (bench/web/apps/shop/spec.md) with FastAPI."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends  # noqa: E402

from common import ApiError, Strict, User, admin_dependency, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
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
""")
current_user = user_dependency(db)
current_admin = admin_dependency(db)


class NewProduct(Strict):
    name: str
    price: int
    stock: int


class NewOrder(Strict):
    product: int
    quantity: int


def find_product(c, id: int) -> dict:
    row = c.execute("SELECT id, name, price, stock FROM products WHERE id = ?", (record_id(id),)).fetchone()
    if row is None:
        raise ApiError(404, "NotFound")
    return dict(row)


@app.get("/products")
def list_products():
    with db.tx() as c:
        return [dict(r) for r in c.execute("SELECT id, name, price, stock FROM products ORDER BY id")]


@app.post("/products")
def create_product(body: NewProduct, user: User = Depends(current_admin)):
    if not 1 <= len(body.name) <= 100:
        raise ApiError(400, "InvalidName")
    if not 1 <= body.price <= 1_000_000:
        raise ApiError(400, "InvalidPrice")
    if not 0 <= body.stock <= 1_000_000:
        raise ApiError(400, "InvalidStock")
    with db.tx() as c:
        cursor = c.execute("INSERT INTO products (name, price, stock) VALUES (?, ?, ?)",
                           (body.name, body.price, body.stock))
        return {"id": cursor.lastrowid, "name": body.name, "price": body.price, "stock": body.stock}


@app.get("/products/{id}")
def get_product(id: int):
    with db.tx() as c:
        return find_product(c, id)


@app.post("/orders")
def place_order(body: NewOrder, user: User = Depends(current_user)):
    if not 1 <= body.quantity <= 100:
        raise ApiError(400, "InvalidQuantity")
    with db.tx() as c:
        product = find_product(c, body.product)
        if product["stock"] < body.quantity:
            raise ApiError(409, "OutOfStock")
        total = product["price"] * body.quantity
        c.execute("UPDATE products SET stock = stock - ? WHERE id = ?", (body.quantity, product["id"]))
        cursor = c.execute("INSERT INTO orders (owner, product, quantity, total) VALUES (?, ?, ?, ?)",
                           (user.id, product["id"], body.quantity, total))
        return {"id": cursor.lastrowid, "product": product["id"], "quantity": body.quantity, "total": total}


@app.get("/orders")
def list_orders(user: User = Depends(current_user)):
    with db.tx() as c:
        rows = c.execute("SELECT id, product, quantity, total FROM orders WHERE owner = ? ORDER BY id", (user.id,))
        return [dict(r) for r in rows]


@app.get("/orders/{id}")
def get_order(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        row = c.execute("SELECT id, product, quantity, total FROM orders WHERE id = ? AND owner = ?",
                        (record_id(id), user.id)).fetchone()
        if row is None:
            raise ApiError(404, "NotFound")
        return dict(row)
