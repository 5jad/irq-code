# blog: posts, comments and a public page

Users write posts and comment on them. Anyone can read them, as JSON or as an HTML
page.

- A post is `{"id": int, "author": int, "title": str, "content": str}`, where `author` is
  the writer's account id. A title is 1 to 200 characters (`400 InvalidTitle`); its content
  is 1 to 10000 characters (`400 InvalidContent`). The title is checked first.
- A comment is `{"id": int, "post": int, "author": int, "text": str}`. Its text is 1 to
  1000 characters (`400 InvalidText`).

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /posts` | public | | every post as `{"id", "author", "title"}`, without its content |
| `POST /posts` | user | `{"title": str, "content": str}` | the new post |
| `GET /posts/{id}` | public | | the post |
| `DELETE /posts/{id}` | user | | `204`; its comments are deleted too |
| `POST /posts/{id}/comments` | user | `{"text": str}` | the new comment |
| `GET /posts/{id}/comments` | public | | the post's comments |
| `GET /posts/{id}/page` | public | | an HTML page (`text/html`) showing the post's title, content, and every comment's text |

- A post that does not exist is `404 NotFound` on every `/posts/{id}...` endpoint.
- Only the post's author or the admin may delete it. Anyone else gets `403 NotAuthor`.
- The HTML page shows every text exactly as the user wrote it: what a user wrote is
  never interpreted as HTML.
