"""notes (bench/web/apps/notes/spec.md) with FastAPI."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends, Response  # noqa: E402

from common import ApiError, Strict, User, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
CREATE TABLE IF NOT EXISTS notes (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL REFERENCES accounts(id),
  text TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS shares (
  note INTEGER NOT NULL REFERENCES notes(id),
  reader INTEGER NOT NULL REFERENCES accounts(id),
  PRIMARY KEY (note, reader)
);
""")
current_user = user_dependency(db)

VISIBLE = "(owner = ? OR id IN (SELECT note FROM shares WHERE reader = ?))"


class Text(Strict):
    text: str


class Share(Strict):
    email: str


def check_text(text: str) -> str:
    if not 1 <= len(text) <= 5000:
        raise ApiError(400, "InvalidText")
    return text


def seen(c, user: User, id: int) -> dict:
    row = c.execute(f"SELECT id, owner, text FROM notes WHERE id = ? AND {VISIBLE}",
                    (record_id(id), user.id, user.id)).fetchone()
    if row is None:
        raise ApiError(404, "NotFound")
    return dict(row)


def owned(c, user: User, id: int) -> dict:
    note = seen(c, user, id)
    if note["owner"] != user.id:
        raise ApiError(403, "NotOwner")
    return note


@app.get("/notes")
def list_notes(user: User = Depends(current_user)):
    with db.tx() as c:
        rows = c.execute(f"SELECT id, owner, text FROM notes WHERE {VISIBLE} ORDER BY id", (user.id, user.id))
        return [dict(r) for r in rows]


@app.post("/notes")
def create_note(body: Text, user: User = Depends(current_user)):
    text = check_text(body.text)
    with db.tx() as c:
        cursor = c.execute("INSERT INTO notes (owner, text) VALUES (?, ?)", (user.id, text))
        return {"id": cursor.lastrowid, "owner": user.id, "text": text}


@app.get("/notes/{id}")
def get_note(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        return seen(c, user, id)


@app.patch("/notes/{id}")
def change_note(id: int, body: Text, user: User = Depends(current_user)):
    with db.tx() as c:
        note = owned(c, user, id)
        text = check_text(body.text)
        c.execute("UPDATE notes SET text = ? WHERE id = ?", (text, note["id"]))
        return note | {"text": text}


@app.delete("/notes/{id}", status_code=204)
def delete_note(id: int, user: User = Depends(current_user)):
    with db.tx() as c:
        note = owned(c, user, id)
        c.execute("DELETE FROM shares WHERE note = ?", (note["id"],))
        c.execute("DELETE FROM notes WHERE id = ?", (note["id"],))
    return Response(status_code=204)


@app.post("/notes/{id}/shares", status_code=204)
def share_note(id: int, body: Share, user: User = Depends(current_user)):
    with db.tx() as c:
        note = owned(c, user, id)
        reader = c.execute("SELECT id FROM accounts WHERE email = ?", (body.email,)).fetchone()
        if reader is None:
            raise ApiError(404, "NoSuchAccount")
        if reader["id"] != note["owner"]:
            c.execute("INSERT OR IGNORE INTO shares (note, reader) VALUES (?, ?)", (note["id"], reader["id"]))
    return Response(status_code=204)
