"""blog (bench/web/apps/blog/spec.md) with FastAPI."""
import html
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends, Response  # noqa: E402
from fastapi.responses import HTMLResponse  # noqa: E402

from common import ApiError, Strict, User, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
CREATE TABLE IF NOT EXISTS posts (
  id INTEGER PRIMARY KEY,
  author INTEGER NOT NULL REFERENCES accounts(id),
  title TEXT NOT NULL,
  content TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS comments (
  id INTEGER PRIMARY KEY,
  post INTEGER NOT NULL REFERENCES posts(id),
  author INTEGER NOT NULL REFERENCES accounts(id),
  text TEXT NOT NULL
);
""")
current_user = user_dependency(db)


class NewPost(Strict):
    title: str
    content: str


class NewComment(Strict):
    text: str


def find_post(c, id: int) -> dict:
    row = c.execute("SELECT id, author, title, content FROM posts WHERE id = ?", (record_id(id),)).fetchone()
    if row is None:
        raise ApiError(404, "NotFound")
    return dict(row)


def post_comments(c, post: int) -> list[dict]:
    rows = c.execute("SELECT id, post, author, text FROM comments WHERE post = ? ORDER BY id", (post,))
    return [dict(r) for r in rows]


@app.get("/posts")
def list_posts():
    with db.tx() as c:
        return [dict(r) for r in c.execute("SELECT id, author, title FROM posts ORDER BY id")]


@app.post("/posts")
def create_post(body: NewPost, user: User = Depends(current_user)):
    if not 1 <= len(body.title) <= 200:
        raise ApiError(400, "InvalidTitle")
    if not 1 <= len(body.content) <= 10000:
        raise ApiError(400, "InvalidContent")
    with db.tx() as c:
        cursor = c.execute("INSERT INTO posts (author, title, content) VALUES (?, ?, ?)",
                           (user.id, body.title, body.content))
        return {"id": cursor.lastrowid, "author": user.id, "title": body.title, "content": body.content}


@app.get("/posts/{id}")
def get_post(id: int):
    with db.tx() as c:
        return find_post(c, id)


@app.delete("/posts/{id}", status_code=204)
def delete_post(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        post = find_post(c, id)
        if post["author"] != user.id and not user.admin:
            raise ApiError(403, "NotAuthor")
        c.execute("DELETE FROM comments WHERE post = ?", (id,))
        c.execute("DELETE FROM posts WHERE id = ?", (id,))
    return Response(status_code=204)


@app.get("/posts/{id}/comments")
def list_comments(id: int):
    with db.tx() as c:
        return post_comments(c, find_post(c, id)["id"])


@app.post("/posts/{id}/comments")
def create_comment(id: int, body: NewComment, user: User = Depends(current_user)):
    if not 1 <= len(body.text) <= 1000:
        raise ApiError(400, "InvalidText")
    with db.tx() as c:
        post = find_post(c, id)
        cursor = c.execute("INSERT INTO comments (post, author, text) VALUES (?, ?, ?)",
                           (post["id"], user.id, body.text))
        return {"id": cursor.lastrowid, "post": post["id"], "author": user.id, "text": body.text}


@app.get("/posts/{id}/page", response_class=HTMLResponse)
def post_page(id: int):
    with db.tx() as c:
        post = find_post(c, id)
        comments = post_comments(c, post["id"])
    e = html.escape
    items = "".join(f"<li>{e(c['text'])}</li>" for c in comments)
    return HTMLResponse(
        f"<!doctype html><html><head><meta charset=\"utf-8\"><title>{e(post['title'])}</title></head>"
        f"<body><h1>{e(post['title'])}</h1><p>{e(post['content'])}</p><ul>{items}</ul></body></html>"
    )
