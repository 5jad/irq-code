#!/bin/sh
# Installs `irq` from a GitHub release, after checking its SHA-256 against the
# release's SHA256SUMS:
#
#   curl -fsSL https://raw.githubusercontent.com/5jad/irq-code/main/install.sh | sh
#
# IRQ_VERSION=v1.0.0-rc.1  a release tag (default: the latest final release)
# IRQ_INSTALL_DIR=dir  where `irq` goes (default: ~/.irq/bin)
# IRQ_BASE_URL=url     where the release files are (for mirrors and tests)
set -eu

repo="5jad/irq-code"
version="${IRQ_VERSION:-latest}"
dir="${IRQ_INSTALL_DIR:-$HOME/.irq/bin}"
if [ -n "${IRQ_BASE_URL:-}" ]; then
  base="$IRQ_BASE_URL"
elif [ "$version" = "latest" ]; then
  base="https://github.com/$repo/releases/latest/download"
else
  base="https://github.com/$repo/releases/download/$version"
fi

fail() {
  echo "irq install: $*" >&2
  exit 1
}

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) name="irq-linux-x86_64" ;;
  Darwin-arm64 | Darwin-aarch64) name="irq-macos-arm64" ;;
  *) fail "no release binary for $(uname -s) $(uname -m); build from source: cargo install --path crates/irq-cli" ;;
esac

if command -v curl > /dev/null 2>&1; then
  fetch() { curl -fsSL --proto '=https' --tlsv1.2 -o "$2" "$1"; }
  case "$base" in http://127.0.0.1:* | http://localhost:*) fetch() { curl -fsSL -o "$2" "$1"; } ;; esac
elif command -v wget > /dev/null 2>&1; then
  fetch() { wget -q -O "$2" "$1"; }
else
  fail "needs curl or wget"
fi

if command -v sha256sum > /dev/null 2>&1; then
  digest() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum > /dev/null 2>&1; then
  digest() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
  fail "needs sha256sum or shasum to check the download"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "irq install: downloading $name ($version)"
fetch "$base/$name" "$tmp/irq" || fail "cannot download $base/$name"
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || fail "cannot download $base/SHA256SUMS"

expected="$(awk -v n="$name" '$2 == n || $2 == "*" n { print $1 }' "$tmp/SHA256SUMS")"
[ -n "$expected" ] || fail "SHA256SUMS has no line for $name"
actual="$(digest "$tmp/irq")"
[ "$actual" = "$expected" ] || fail "checksum mismatch for $name: expected $expected, got $actual; nothing was installed"

chmod +x "$tmp/irq"
"$tmp/irq" --version > /dev/null 2>&1 || fail "the downloaded irq does not run on this machine"
mkdir -p "$dir"
mv "$tmp/irq" "$dir/irq"
echo "irq install: $("$dir/irq" --version) is in $dir"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "irq install: add it to your PATH, e.g. echo 'export PATH=\"$dir:\$PATH\"' >> ~/.profile" ;;
esac
