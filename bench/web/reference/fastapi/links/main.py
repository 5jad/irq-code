"""links (bench/web/apps/links/spec.md) with FastAPI."""
import html
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends, Response  # noqa: E402
from fastapi.responses import HTMLResponse  # noqa: E402

from common import ApiError, Strict, User, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
CREATE TABLE IF NOT EXISTS links (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  url TEXT NOT NULL
);
""")
current_user = user_dependency(db)


class NewLink(Strict):
    url: str


def valid_url(url: str) -> str:
    scheme_ok = any(url.startswith(p) and len(url) > len(p) for p in ("https://", "http://"))
    if not scheme_ok or len(url) > 2000 or any(c in url for c in " \t\n\r"):
        raise ApiError(400, "InvalidUrl")
    return url


def find_link(c, id: int) -> dict:
    row = c.execute("SELECT id, url FROM links WHERE id = ?", (record_id(id),)).fetchone()
    if row is None:
        raise ApiError(404, "NotFound")
    return dict(row)


@app.get("/links")
def list_links(user: User = Depends(current_user)):
    with db.tx() as c:
        return [dict(r) for r in c.execute("SELECT id, url FROM links WHERE owner = ? ORDER BY id", (user.id,))]


@app.post("/links")
def create_link(body: NewLink, user: User = Depends(current_user)):
    url = valid_url(body.url)
    with db.tx() as c:
        cursor = c.execute("INSERT INTO links (owner, url) VALUES (?, ?)", (user.id, url))
        return {"id": cursor.lastrowid, "url": url}


@app.get("/links/{id}")
def get_link(id: int):
    with db.tx() as c:
        return find_link(c, id)


@app.delete("/links/{id}", status_code=204)
def delete_link(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        if c.execute("DELETE FROM links WHERE id = ? AND owner = ?", (record_id(id), user.id)).rowcount == 0:
            raise ApiError(404, "NotFound")
    return Response(status_code=204)


@app.get("/links/{id}/page", response_class=HTMLResponse)
def link_page(id: int):
    with db.tx() as c:
        link = find_link(c, id)
    url = html.escape(link["url"], quote=True)
    return HTMLResponse(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Link</title></head>"
        f"<body><p><a href=\"{url}\">{url}</a></p></body></html>"
    )
