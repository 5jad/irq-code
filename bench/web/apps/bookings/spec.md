# bookings: rooms without double bookings

The admin lists rooms. Users book a room for a span of hours; two bookings of one room
never overlap.

- A room is `{"id": int, "name": str}`; its name is 1 to 100 characters
  (`400 InvalidName`).
- A booking is `{"id": int, "room": int, "start": int, "end": int}`. `start` and `end`
  count hours from the start of the year, and the booking covers `start` up to, but not
  including, `end`.

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /rooms` | public | | every room |
| `POST /rooms` | admin | `{"name": str}` | the new room |
| `GET /rooms/{id}/bookings` | public | | the room's bookings, as `{"start": int, "end": int}`, by start; nothing about who booked |
| `POST /bookings` | user | `{"room": int, "start": int, "end": int}` | the new booking |
| `GET /bookings` | user | | the caller's bookings |
| `DELETE /bookings/{id}` | user | | `204` |

Booking checks, in order:

1. `0 <= start < end <= 8760`. Otherwise `400 InvalidTime`.
2. The room exists. Otherwise `404 NotFound`.
3. No booking of that room overlaps it (two spans overlap when each starts before the
   other ends). Otherwise `409 Overlap`.

A room that does not exist is `404 NotFound`. A booking that does not exist, or belongs
to another user, is `404 NotFound`.
