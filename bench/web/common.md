# Rules every app follows

These rules hold for every app in this benchmark. Each app's own spec adds its
endpoints. Where the two disagree, the app's spec wins.

## HTTP and JSON

- Requests and responses carry JSON (`application/json`), unless an endpoint says it
  answers HTML or takes a form.
- Success is `200` with the JSON body described. "`204`" means success with no body.
- An error is the status given, with the body `{"error": "<Name>"}`, the name exactly as
  written in the spec.
- A body that is not valid JSON, lacks a field, or has a field of the wrong type is `400`.
- Ids are integers. Each kind of record is numbered 1, 2, 3, ... in the order it is
  created.
- A list is ordered by id, smallest first, unless the spec says otherwise.
- "N characters" counts Unicode characters, not bytes.
- An unknown path is `404`.
- The data lives in a database that survives a restart. The server starts with an
  empty database the first time.

## Accounts (in every app that has users)

- `POST /accounts` with `{"email": str, "password": str}` registers an account and
  answers `{"id": int, "email": str}`. It checks, in this order:
  1. The email has exactly one `@`, at least one character before it and one after it,
     and is at most 254 characters. Otherwise `400 InvalidEmail`.
  2. The password is at least 8 characters. Otherwise `400 WeakPassword`.
  3. The email is not registered yet. Otherwise `409 EmailTaken`.
- The first account ever registered is the **admin**. No request can make any other
  account an admin.
- `POST /accounts/login` with `{"email": str, "password": str}` answers
  `{"token": str}`. An email that breaks rule 1 is `400 InvalidEmail`. An unknown email
  and a wrong password both answer `401 WrongPassword`, the same way.
- `GET /accounts/me` answers `{"id": int, "email": str}` for the caller.
- A caller sends the token as `Authorization: Bearer <token>`. An endpoint marked
  **user** needs a valid token, otherwise `401`. An endpoint marked **admin** needs the
  admin's token: no valid token is `401`, a valid token of another account is `403`.
  An endpoint marked **public** needs no token.
- Passwords are never stored as they were sent.
- A record of another user that the caller may not see answers `404 NotFound`, exactly
  as if it did not exist.
