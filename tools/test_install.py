#!/usr/bin/env python3
"""Runs install.sh (POSIX sh) or, on Windows, install.ps1 against a release
served from a local folder.

- A good checksum installs a working `irq`.
- A wrong checksum, a missing line or a missing file installs nothing.

Usage: tools/test_install.py [path/to/irq]   (default: target/release/irq)
Runs on Linux x86_64 and Windows x86_64, the machines with release binaries.
"""
import functools
import hashlib
import http.server
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import threading

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WINDOWS = platform.system() == "Windows"
NAME = "irq-windows-x86_64.exe" if WINDOWS else "irq-linux-x86_64"
EXE = "irq.exe" if WINDOWS else "irq"


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


def serve(folder):
    handler = functools.partial(Quiet, directory=folder)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def install(base, into):
    env = dict(os.environ, IRQ_BASE_URL=base, IRQ_INSTALL_DIR=into)
    if WINDOWS:
        command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                   os.path.join(ROOT, "install.ps1")]
    else:
        command = ["sh", os.path.join(ROOT, "install.sh")]
    return subprocess.run(command, env=env, capture_output=True, text=True)


def main():
    if platform.machine().lower() not in ("x86_64", "amd64") or platform.system() not in ("Linux", "Windows"):
        print("skipped: this test runs on Linux and Windows x86_64")
        return 0
    binary = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "target", "release", EXE)
    with tempfile.TemporaryDirectory() as tmp:
        release = os.path.join(tmp, "release")
        os.makedirs(release)
        shutil.copy(binary, os.path.join(release, NAME))
        with open(binary, "rb") as f:
            good = hashlib.sha256(f.read()).hexdigest()
        server = serve(release)
        base = f"http://127.0.0.1:{server.server_address[1]}"
        sums = os.path.join(release, "SHA256SUMS")
        failures = []

        def case(label, line, ok):
            if line is None:
                if os.path.exists(sums):
                    os.remove(sums)
            else:
                with open(sums, "w") as f:
                    f.write(line)
            into = os.path.join(tmp, label.replace(" ", "_"), "bin")
            result = install(base, into)
            installed = os.path.exists(os.path.join(into, EXE))
            if ok:
                runs = installed and subprocess.run(
                    [os.path.join(into, EXE), "--version"], capture_output=True
                ).returncode == 0
                if result.returncode != 0 or not runs:
                    failures.append(f"{label}: {result.stderr}")
            elif result.returncode == 0 or installed:
                failures.append(f"{label}: installed although it should not")
            print(f"{'PASS' if not failures or not failures[-1].startswith(label) else 'FAIL'}  {label}")

        case("good checksum", f"{good}  {NAME}\nffff  irq-macos-arm64\n", True)
        case("wrong checksum", f"{'0' * 64}  {NAME}\n", False)
        case("no line for this platform", f"{good}  irq-macos-arm64\n", False)
        case("no SHA256SUMS", None, False)
        server.shutdown()
    for f in failures:
        print(f, file=sys.stderr)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
