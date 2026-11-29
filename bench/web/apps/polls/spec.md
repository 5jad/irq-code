# polls: one vote per user

Users ask questions with fixed answers. Every user votes once per poll; anyone reads
the counts.

- A poll is `{"id": int, "question": str, "options": [{"id": int, "text": str,
  "votes": int}]}`. Within a poll, options are numbered 1, 2, 3, ... in the order given.
- Creating a poll checks, in order: the question is 1 to 200 characters
  (`400 InvalidQuestion`); there are 2 to 10 options, each 1 to 100 characters
  (`400 InvalidOptions`).

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /polls` | public | | every poll as `{"id": int, "question": str}` |
| `POST /polls` | user | `{"question": str, "options": [str]}` | the new poll, every count 0 |
| `GET /polls/{id}` | public | | the poll with its counts |
| `POST /polls/{id}/votes` | user | `{"option": int}` | the poll with its new counts |

Voting checks, in order: the poll exists (`404 NotFound`); the option is one of the
poll's (`400 InvalidOption`); the caller has not voted in this poll
(`409 AlreadyVoted`).
