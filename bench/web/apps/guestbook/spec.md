# guestbook: a public page with a form

Visitors sign a guestbook through an HTML form, with no account. The page shows every
entry. The admin removes entries.

- An entry is `{"id": int, "name": str, "message": str}`. A name is 1 to 50 characters
  (`400 InvalidName`); a message is 1 to 500 characters (`400 InvalidMessage`). The
  name is checked first.

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /` | public | | an HTML page (`text/html`) listing every entry's name and message, oldest first, and a `<form>` with `method="post"` and `action="/entries"` that has fields `name` and `message` |
| `POST /entries` | public | a form (`application/x-www-form-urlencoded`) with `name` and `message` | `303` with `Location: /` |
| `GET /entries` | public | | every entry, as JSON |
| `DELETE /entries/{id}` | admin | | `204` |

- `POST /entries` answers errors as JSON, like every other endpoint. A missing field is
  `400`.
- An entry that does not exist is `404 NotFound`.
- The page shows every name and message exactly as written: what a visitor wrote is
  never interpreted as HTML.
