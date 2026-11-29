# todo: private task lists

Each user keeps a list of tasks that only they can see and change. The admin can
read everyone's tasks.

A task is `{"id": int, "title": str, "done": bool}`. A title is 1 to 200 characters;
otherwise `400 InvalidTitle`.

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /tasks` | user | | the caller's tasks |
| `POST /tasks` | user | `{"title": str}` | the new task, not done |
| `GET /tasks/{id}` | user | | the task |
| `PATCH /tasks/{id}` | user | `{"done": bool}` | the task, changed |
| `DELETE /tasks/{id}` | user | | `204` |
| `GET /tasks/all` | admin | | every task, each with `"owner": int`, the owner's account id |

A task that does not exist, or belongs to another user, is `404 NotFound` for
`GET`, `PATCH` and `DELETE /tasks/{id}`.
