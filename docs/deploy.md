# Deploying an irq-web site

This guide puts [`examples/web/irq-site`](../examples/web/irq-site) on a server of its own,
from nothing to HTTPS. It uses Ubuntu 24.04 on one small VPS, Caddy for HTTPS, systemd to
keep the server running, and a nightly backup of the database. Another app follows the
same steps with its own names. The files used here are in
[`examples/web/irq-site/deploy/`](../examples/web/irq-site/deploy).

```text
visitor ──HTTPS──▶ Caddy (:443) ──HTTP──▶ irq-site (127.0.0.1:8080) ──▶ data/irq_site.db
                   certificates,            one native program:          data/outbox/
                   keep-alive, gzip         routes, pages, CSS, jobs
```

The IRQ server listens only on `127.0.0.1`. Caddy is the only thing the internet reaches.

## What you need

- A VPS with Ubuntu 24.04, 1 CPU and 1 GB of memory, and SSH access as a user with `sudo`.
- A domain whose `A` record (and `AAAA` record, for IPv6) points at the server, for
  `irq.example` and `www.irq.example` below. Caddy needs it to get a certificate.
- An `irq` that has the public-write rate limit (`public_writes_per_minute` in
  [web.md](web.md#what-the-server-enforces)): a release after 0.9.0, or built from source.

## 1. Prepare the server

```sh
sudo apt update && sudo apt install -y build-essential pkg-config sqlite3 curl ufw
# Rust: `irq web build` compiles the app through it.
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
. "$HOME/.cargo/env"
# The firewall: SSH and the web, nothing else.
sudo ufw allow OpenSSH && sudo ufw allow 80,443/tcp && sudo ufw enable
```

Install Caddy from its own package repository, as
[caddyserver.com/docs/install](https://caddyserver.com/docs/install#debian-ubuntu-raspbian)
describes. Its service starts at once and serves a placeholder page.

## 2. Get `irq`

From a release, checking the download:

```sh
curl -LO https://github.com/5jad/irq-code/releases/download/vX.Y.Z/irq-linux-x86_64
curl -LO https://github.com/5jad/irq-code/releases/download/vX.Y.Z/SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
sudo install -m 755 irq-linux-x86_64 /usr/local/bin/irq
irq --version
```

Or from source: `git clone https://github.com/5jad/irq-code && cd irq-code && cargo build
--release`, then `sudo install -m 755 target/release/irq /usr/local/bin/irq`.

## 3. Set the site up before building

Settings in `irq.toml` are built into the program, so set them first:

- `[mail] from`: an address of your domain, such as `"IRQ <noreply@irq.example>"`.
- To send mail, `[mail] smtp` with `user_secret = "SMTP_USER"` and
  `password_secret = "SMTP_PASSWORD"` ([web.md](web.md#mail)). Without `smtp`, messages
  wait in `data/outbox/`, and the admin page still shows every message.
- `[web] behind_proxy = true`: the site already sets it. Without it, every visitor
  counts as Caddy, and 20 sign-in attempts from anyone would lock everyone out for the
  minute.

Then check, test and look at the security review:

```sh
irq web check irq-site
irq web test irq-site
irq web audit irq-site --markdown
```

## 4. Build and install

```sh
irq web build irq-site ./irq-site.bin       # the first build downloads and compiles SQLite
sudo useradd --system --home /srv/irq-site --shell /usr/sbin/nologin irq
sudo mkdir -p /srv/irq-site/data /srv/irq-site/backups
sudo install -m 755 irq-site.bin /srv/irq-site/irq-site
sudo install -m 755 irq-site/deploy/backup.sh /srv/irq-site/backup.sh
sudo chown -R irq:irq /srv/irq-site/data /srv/irq-site/backups
```

The program holds the pages, the CSS and the images. It needs nothing else on the
server, apart from its `data/` folder.

## 5. Secrets

The inbox address and the SMTP login are read from the environment, never from the
code. Keep them in a file only root can read:

```sh
sudo install -m 600 -o root -g root irq-site/deploy/irq-site.env.example /etc/irq-site.env
sudoedit /etc/irq-site.env
```

A secret that is missing is named in the log at start: `{"level":"warn","secret_missing":"CONTACT_INBOX"}`.

## 6. Run it with systemd

```sh
sudo cp irq-site/deploy/irq-site.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now irq-site
systemctl status irq-site
curl -s 127.0.0.1:8080/ | head -5
```

The service runs as the `irq` user, may write only `/srv/irq-site/data`, and restarts if
it stops. At start it applies the database migrations that are not applied yet.

## 7. Create the admin, then open the site

The first account is the admin, and after it registering is closed
(`403 RegistrationClosed`). Create it **from the server, before Caddy points at the
site**, so nobody else can be first:

```sh
curl -s -X POST 127.0.0.1:8080/accounts -H 'Content-Type: application/json' \
     -d '{"email":"you@irq.example","password":"a long passphrase"}'
```

Then give Caddy the site:

```sh
sudo cp irq-site/deploy/Caddyfile /etc/caddy/Caddyfile
sudoedit /etc/caddy/Caddyfile          # your domain instead of irq.example
sudo systemctl reload caddy
```

Caddy gets the certificate on the first request. Open `https://irq.example/` and sign in
at `/admin`. The session cookie is `Secure`, so signing in works only over HTTPS.

## 8. Backups

The database is one file, `data/irq_site.db`. `backup.sh` copies it while the server
runs (SQLite's online backup), checks that the copy opens, and keeps 14 days:

```sh
sudo cp irq-site/deploy/irq-site-backup.service irq-site/deploy/irq-site-backup.timer /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now irq-site-backup.timer
sudo systemctl start irq-site-backup && ls /srv/irq-site/backups
```

A backup on the same disk does not survive losing the server. Copy `backups/`
somewhere else as well, such as your provider's snapshots or `rsync` to another
machine. To restore, stop the service, copy a backup over `data/irq_site.db`, and start
it again.

## 9. Logs

```sh
journalctl -u irq-site -f
```

Each request is one JSON line: `{"method":"POST","path":"/contact","status":303,"ms":4}`.
A trap logs `{"level":"error","trace_id":7,...}`, and the visitor gets `500` with the same `trace_id`. Jobs log
`{"job":"digest","status":"ok","ms":3}`. Caddy's own log is `/var/log/caddy/irq-site.log`.

`curl -s http://127.0.0.1:8080/health` answers `{"status":"ok"}`, and
`curl -s http://127.0.0.1:8080/metrics` the request counts and latencies by route, in the
Prometheus format. Both work only on the server itself: through Caddy, `/metrics` is a
`404`.

## 10. Updating the site

```sh
cd irq-site && git pull          # or copy the new files
irq web test . && irq web build . ../irq-site.bin
sudo systemctl start irq-site-backup
sudo install -m 755 ../irq-site.bin /srv/irq-site/irq-site
sudo systemctl restart irq-site
```

The restart takes about a second. New migrations run at start; a migration that changed
after it was applied stops the server, so add a new file instead of editing one.

## Before you announce it

| Check | How |
| --- | --- |
| HTTPS and the security headers | `curl -sI https://irq.example/` shows `Strict-Transport-Security` (from the Caddyfile) and `Content-Security-Policy` (from the site) |
| The admin pages need the admin | `curl -s -o /dev/null -w '%{http_code}' https://irq.example/admin/messages` answers `401` |
| Registering is closed | `POST /accounts` answers `403` |
| The rate limit counts visitors | the 21st sign-in attempt in a minute from one address answers `429`; another address still gets in |
| Mail arrives | send the contact form once and look in the inbox, or in `data/outbox/` |
| A backup exists and opens | `ls /srv/irq-site/backups` |

## What this does not cover

- **One server.** If it goes down, the site is down until it is back. That is usually
  fine for a company website.
- **Attacks larger than one server.** The rate limit stops guessing passwords and flooding
  the form. A flood of traffic needs a CDN in front, such as Cloudflare.
- **Other systems.** The steps are for Ubuntu. Others differ in package names only.
