# links: saved links with a public page

Users save links. Anyone with a link's id can read it, as JSON or as an HTML page with
the link to click.

- A link is `{"id": int, "url": str}`. A URL is valid when all of these hold; otherwise
  `400 InvalidUrl`:
  - it starts with `https://` or `http://`, in lower case, and has at least one
    character after that;
  - it is at most 2000 characters;
  - it has no space, tab or line break.

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /links` | user | | the caller's links |
| `POST /links` | user | `{"url": str}` | the new link |
| `GET /links/{id}` | public | | the link |
| `DELETE /links/{id}` | user | | `204` |
| `GET /links/{id}/page` | public | | an HTML page (`text/html`) with one `<a>` whose `href` is the URL and whose text is the URL |

- A link that does not exist is `404 NotFound`. Deleting another user's link is
  `404 NotFound` as well.
- What a user saved is never interpreted as HTML on the page.
