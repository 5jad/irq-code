# IRQ Digital Technologies: the company website

A whole site built with irq-web: Arabic pages (right to left) in the colours of the
logo, a contact form, and an admin area for the messages it brings.

| URL | What |
| --- | --- |
| `/` | the home page: the logo, what the company does, how it works |
| `/services` | six services, each with its points |
| `/about` | who the company is and its values |
| `/contact` | the contact form; a message is kept in the database and mailed to `CONTACT_INBOX` |
| `/admin` | the admin's sign-in page |
| `/admin/messages` | every message, newest first; "تم الرد" marks one as answered |

## Run it

```sh
irq web dev examples/web/irq-site                 # http://127.0.0.1:8080
# The first account is the admin:
curl -X POST localhost:8080/accounts -H 'Content-Type: application/json' \
     -d '{"email":"admin@irq.example","password":"choose a long one"}'
```

Then sign in at `/admin`. Messages are mailed to the address in the `CONTACT_INBOX`
environment variable; mail waits in `data/outbox/` until `[mail] smtp` is set in
`irq.toml`. Every morning the `digest` job mails how many messages still wait for an
answer.

```sh
irq web test examples/web/irq-site                # 28 cases, plus the IRQ tests
irq web build examples/web/irq-site ./irq-site    # one file, with the CSS and images inside
CONTACT_INBOX=info@irq.example ./irq-site --port 8080
```

In production it runs behind Caddy for HTTPS: [docs/deploy.md](../../../docs/deploy.md)
walks through a server from nothing.

## What the framework guarantees here

- Whatever a visitor types is shown as text: a `<script>` in a message stays text in the
  admin page.
- The contact form accepts exactly its four fields (`name`, `email`, `phone`, `message`);
  any other field is refused.
- `/admin/messages` answers only the admin (`auth: role(admin)`); anyone else gets
  `401` or `403`.
- The admin session is an `HttpOnly; Secure; SameSite=Strict` cookie, and a form posted
  from another site does not carry it.
- A message is mailed only if it was saved, and the inbox address is a secret, never in
  the code.
- Only one account exists: the first, the admin. After it, `POST /accounts` answers
  `403 RegistrationClosed`.
- The logins and the contact form take 20 requests a minute from each visitor, then
  `429`; behind Caddy each visitor is counted by address (`behind_proxy = true`).
- `irq web audit examples/web/irq-site` lists what still deserves a look.

The texts are a starting point: edit them in `app/root/routes/*.irq`.
