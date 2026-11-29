# library: borrowing books

The admin adds books. A user borrows a book, keeps it, and returns it.

- A book is `{"id": int, "title": str, "available": bool}`. A title is 1 to 200
  characters (`400 InvalidTitle`). A new book is available.

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /books` | public | | every book |
| `POST /books` | admin | `{"title": str}` | the new book |
| `POST /books/{id}/borrow` | user | | the book, now not available |
| `POST /books/{id}/return` | user | | the book, available again |
| `GET /loans` | user | | the books the caller holds now, as `{"id": int, "title": str}`, by book id |

Borrowing checks, in order:

1. The book exists. Otherwise `404 NotFound`.
2. Nobody holds it. Otherwise `409 Unavailable`.
3. The caller holds fewer than 3 books. Otherwise `409 LimitReached`.

Returning checks that the book exists (`404 NotFound`) and that the caller holds it
(`409 NotBorrowed`): nobody returns a book for someone else.
