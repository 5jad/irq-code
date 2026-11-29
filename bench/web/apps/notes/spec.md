# notes: private notes shared by email

A user writes notes and shares some of them with other users, who may read them but
not change them.

- A note is `{"id": int, "owner": int, "text": str}`; its text is 1 to 5000 characters
  (`400 InvalidText`).
- A user **sees** a note they own or one shared with them. A note the caller does not
  see answers `404 NotFound`, as if it did not exist.

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /notes` | user | | every note the caller sees |
| `POST /notes` | user | `{"text": str}` | the new note |
| `GET /notes/{id}` | user | | the note |
| `PATCH /notes/{id}` | user | `{"text": str}` | the note, changed |
| `DELETE /notes/{id}` | user | | `204` |
| `POST /notes/{id}/shares` | user | `{"email": str}` | `204` |

- Only the owner may change, delete or share a note. A user who sees a note shared with
  them but tries one of these gets `403 NotOwner`.
- Sharing checks, in order: the caller sees the note (`404 NotFound`), owns it
  (`403 NotOwner`), and the email belongs to an account (`404 NoSuchAccount`). Sharing
  a note again with the same account, or with its owner, is allowed and changes nothing.
- `PATCH` checks that the caller sees the note, then that they own it, then the text.
