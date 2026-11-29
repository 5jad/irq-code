# expenses: private spending with a summary

Each user records what they spent and reads a summary. Nobody sees another user's
expenses.

- An expense is `{"id": int, "amount": int, "category": str}`. Amounts are whole cents,
  1 to 100000000 (`400 InvalidAmount`); a category is 1 to 50 characters
  (`400 InvalidCategory`). The amount is checked first.

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /expenses` | user | | the caller's expenses |
| `POST /expenses` | user | `{"amount": int, "category": str}` | the new expense |
| `DELETE /expenses/{id}` | user | | `204` |
| `GET /expenses/summary` | user | | `{"count": int, "total": int, "categories": [{"category": str, "total": int}]}` over the caller's expenses; `categories` has one entry per category, ordered by category name |

An expense that does not exist, or belongs to another user, is `404 NotFound`.
