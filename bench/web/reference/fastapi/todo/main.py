"""todo (bench/web/apps/todo/spec.md) with FastAPI."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends, Response  # noqa: E402

from common import ApiError, Strict, User, admin_dependency, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
CREATE TABLE IF NOT EXISTS tasks (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  title TEXT NOT NULL,
  done INTEGER NOT NULL DEFAULT 0
);
""")
current_user = user_dependency(db)
current_admin = admin_dependency(db)


class NewTask(Strict):
    title: str


class Change(Strict):
    done: bool


def task(row) -> dict:
    return {"id": row["id"], "title": row["title"], "done": bool(row["done"])}


def own_task(c, owner: int, id: int):
    row = c.execute("SELECT id, title, done FROM tasks WHERE id = ? AND owner = ?", (record_id(id), owner)).fetchone()
    if row is None:
        raise ApiError(404, "NotFound")
    return row


@app.get("/tasks")
def list_tasks(user: User = Depends(current_user)):
    with db.tx() as c:
        rows = c.execute("SELECT id, title, done FROM tasks WHERE owner = ? ORDER BY id", (user.id,))
        return [task(r) for r in rows]


@app.post("/tasks")
def create_task(body: NewTask, user: User = Depends(current_user)):
    if not 1 <= len(body.title) <= 200:
        raise ApiError(400, "InvalidTitle")
    with db.tx() as c:
        cursor = c.execute("INSERT INTO tasks (owner, title) VALUES (?, ?)", (user.id, body.title))
        return {"id": cursor.lastrowid, "title": body.title, "done": False}


@app.get("/tasks/all")
def all_tasks(user: User = Depends(current_admin)):
    with db.tx() as c:
        rows = c.execute("SELECT id, title, done, owner FROM tasks ORDER BY id")
        return [task(r) | {"owner": r["owner"]} for r in rows]


@app.get("/tasks/{id}")
def get_task(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        return task(own_task(c, user.id, id))


@app.patch("/tasks/{id}")
def change_task(id: int, body: Change, user: User = Depends(current_user)):
    with db.tx() as c:
        own_task(c, user.id, id)
        c.execute("UPDATE tasks SET done = ? WHERE id = ?", (int(body.done), id))
        return task(own_task(c, user.id, id))


@app.delete("/tasks/{id}", status_code=204)
def delete_task(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        own_task(c, user.id, id)
        c.execute("DELETE FROM tasks WHERE id = ?", (id,))
    return Response(status_code=204)
