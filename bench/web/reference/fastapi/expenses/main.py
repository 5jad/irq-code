"""expenses (bench/web/apps/expenses/spec.md) with FastAPI."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends, Response  # noqa: E402

from common import ApiError, Strict, User, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
CREATE TABLE IF NOT EXISTS expenses (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  amount INTEGER NOT NULL,
  category TEXT NOT NULL
);
""")
current_user = user_dependency(db)


class NewExpense(Strict):
    amount: int
    category: str


@app.get("/expenses")
def list_expenses(user: User = Depends(current_user)):
    with db.tx() as c:
        rows = c.execute("SELECT id, amount, category FROM expenses WHERE owner = ? ORDER BY id", (user.id,))
        return [dict(r) for r in rows]


@app.post("/expenses")
def create_expense(body: NewExpense, user: User = Depends(current_user)):
    if not 1 <= body.amount <= 100_000_000:
        raise ApiError(400, "InvalidAmount")
    if not 1 <= len(body.category) <= 50:
        raise ApiError(400, "InvalidCategory")
    with db.tx() as c:
        cursor = c.execute("INSERT INTO expenses (owner, amount, category) VALUES (?, ?, ?)",
                           (user.id, body.amount, body.category))
        return {"id": cursor.lastrowid, "amount": body.amount, "category": body.category}


@app.get("/expenses/summary")
def summary(user: User = Depends(current_user)):
    with db.tx() as c:
        count, total = c.execute("SELECT COUNT(*), COALESCE(SUM(amount), 0) FROM expenses WHERE owner = ?",
                                 (user.id,)).fetchone()
        rows = c.execute("SELECT category, SUM(amount) AS total FROM expenses WHERE owner = ? "
                         "GROUP BY category ORDER BY category", (user.id,))
        return {"count": count, "total": total, "categories": [dict(r) for r in rows]}


@app.delete("/expenses/{id}", status_code=204)
def delete_expense(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        if c.execute("DELETE FROM expenses WHERE id = ? AND owner = ?", (record_id(id), user.id)).rowcount == 0:
            raise ApiError(404, "NotFound")
    return Response(status_code=204)
