"""guestbook (bench/web/apps/guestbook/spec.md) with FastAPI."""
import html
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends, Form, Response  # noqa: E402
from fastapi.responses import HTMLResponse, RedirectResponse  # noqa: E402

from common import ApiError, User, admin_dependency, create_app, record_id  # noqa: E402

app, db = create_app("""
CREATE TABLE IF NOT EXISTS entries (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  message TEXT NOT NULL
);
""")
current_admin = admin_dependency(db)


@app.get("/", response_class=HTMLResponse)
def page():
    with db.tx() as c:
        rows = c.execute("SELECT name, message FROM entries ORDER BY id").fetchall()
    e = html.escape
    items = "".join(f"<li><strong>{e(r['name'])}</strong>: {e(r['message'])}</li>" for r in rows)
    return HTMLResponse(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Guestbook</title></head><body>"
        f"<h1>Guestbook</h1><ul>{items}</ul>"
        "<form method=\"post\" action=\"/entries\"><input type=\"text\" name=\"name\" required>"
        "<textarea name=\"message\" required></textarea><button type=\"submit\">Sign</button></form>"
        "</body></html>"
    )


@app.post("/entries")
def sign(name: str = Form(...), message: str = Form(...)):
    if not 1 <= len(name) <= 50:
        raise ApiError(400, "InvalidName")
    if not 1 <= len(message) <= 500:
        raise ApiError(400, "InvalidMessage")
    with db.tx() as c:
        c.execute("INSERT INTO entries (name, message) VALUES (?, ?)", (name, message))
    return RedirectResponse("/", status_code=303)


@app.get("/entries")
def list_entries():
    with db.tx() as c:
        return [dict(r) for r in c.execute("SELECT id, name, message FROM entries ORDER BY id")]


@app.delete("/entries/{id}", status_code=204)
def delete_entry(id: int, user: User = Depends(current_admin)):
    with db.tx() as c:
        if c.execute("DELETE FROM entries WHERE id = ?", (record_id(id),)).rowcount == 0:
            raise ApiError(404, "NotFound")
    return Response(status_code=204)
