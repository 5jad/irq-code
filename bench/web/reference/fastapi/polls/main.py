"""polls (bench/web/apps/polls/spec.md) with FastAPI."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from fastapi import Depends  # noqa: E402

from common import ApiError, Strict, User, create_app, record_id, user_dependency  # noqa: E402

app, db = create_app("""
CREATE TABLE IF NOT EXISTS polls (
  id INTEGER PRIMARY KEY,
  author INTEGER NOT NULL REFERENCES accounts(id),
  question TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS options (
  poll INTEGER NOT NULL REFERENCES polls(id),
  position INTEGER NOT NULL,
  text TEXT NOT NULL,
  PRIMARY KEY (poll, position)
);
CREATE TABLE IF NOT EXISTS votes (
  poll INTEGER NOT NULL REFERENCES polls(id),
  voter INTEGER NOT NULL REFERENCES accounts(id),
  position INTEGER NOT NULL,
  PRIMARY KEY (poll, voter)
);
""")
current_user = user_dependency(db)


class NewPoll(Strict):
    question: str
    options: list[str]


class Vote(Strict):
    option: int


def find_poll(c, id: int) -> dict:
    row = c.execute("SELECT id, question FROM polls WHERE id = ?", (record_id(id),)).fetchone()
    if row is None:
        raise ApiError(404, "NotFound")
    options = c.execute(
        "SELECT o.position AS id, o.text, COUNT(v.voter) AS votes FROM options o "
        "LEFT JOIN votes v ON v.poll = o.poll AND v.position = o.position "
        "WHERE o.poll = ? GROUP BY o.position, o.text ORDER BY o.position", (row["id"],))
    return {"id": row["id"], "question": row["question"], "options": [dict(o) for o in options]}


@app.get("/polls")
def list_polls():
    with db.tx() as c:
        return [dict(r) for r in c.execute("SELECT id, question FROM polls ORDER BY id")]


@app.post("/polls")
def create_poll(body: NewPoll, user: User = Depends(current_user)):
    if not 1 <= len(body.question) <= 200:
        raise ApiError(400, "InvalidQuestion")
    if not 2 <= len(body.options) <= 10 or not all(1 <= len(o) <= 100 for o in body.options):
        raise ApiError(400, "InvalidOptions")
    with db.tx() as c:
        id = c.execute("INSERT INTO polls (author, question) VALUES (?, ?)", (user.id, body.question)).lastrowid
        for position, text in enumerate(body.options, start=1):
            c.execute("INSERT INTO options (poll, position, text) VALUES (?, ?, ?)", (id, position, text))
        return find_poll(c, id)


@app.get("/polls/{id}")
def get_poll(id: int):
    with db.tx() as c:
        return find_poll(c, id)


@app.post("/polls/{id}/votes")
def vote(id: int, body: Vote, user: User = Depends(current_user)):
    with db.tx() as c:
        poll = find_poll(c, id)
        if not 1 <= body.option <= len(poll["options"]):
            raise ApiError(400, "InvalidOption")
        if c.execute("SELECT 1 FROM votes WHERE poll = ? AND voter = ?", (poll["id"], user.id)).fetchone():
            raise ApiError(409, "AlreadyVoted")
        c.execute("INSERT INTO votes (poll, voter, position) VALUES (?, ?, ?)", (poll["id"], user.id, body.option))
        return find_poll(c, poll["id"])
