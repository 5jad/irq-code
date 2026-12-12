#!/bin/sh
# Copies the database while the server runs (SQLite's online backup), keeps
# the last 14 days, and checks that the copy opens.
set -eu
cd /srv/irq-site
mkdir -p backups
copy="backups/irq_site-$(date +%Y-%m-%d).db"
sqlite3 data/irq_site.db ".backup '$copy'"
sqlite3 "$copy" "PRAGMA integrity_check;" | grep -qx ok
find backups -name 'irq_site-*.db' -mtime +14 -delete
