#!/usr/bin/env python3
"""Writes the winget manifests for a release (a portable irq.exe).

    tools/winget_manifest.py v0.10.0 SHA256SUMS out/

SHA256SUMS is the release's own file. Submit the folder it writes to
microsoft/winget-pkgs (for example with `wingetcreate submit out/`): that
step needs a GitHub account and is done by a maintainer, not by CI.
"""
import os
import sys

IDENTIFIER = "IRQ.IRQ"
NAME = "irq-windows-x86_64.exe"


def main():
    if len(sys.argv) != 4:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    tag, sums, out = sys.argv[1:]
    version = tag.lstrip("v")
    digest = None
    with open(sums, encoding="utf-8") as f:
        for line in f:
            parts = line.split()
            if len(parts) == 2 and parts[1].lstrip("*") == NAME:
                digest = parts[0].upper()
    if not digest or len(digest) != 64:
        print(f"{sums} has no SHA-256 line for {NAME}", file=sys.stderr)
        return 1
    url = f"https://github.com/5jad/irq-code/releases/download/{tag}/{NAME}"
    head = f"PackageIdentifier: {IDENTIFIER}\nPackageVersion: {version}\n"
    files = {
        f"{IDENTIFIER}.yaml": head + "DefaultLocale: en-US\nManifestType: version\nManifestVersion: 1.6.0\n",
        f"{IDENTIFIER}.installer.yaml": head
        + "InstallerType: portable\nCommands:\n- irq\nInstallers:\n- Architecture: x64\n"
        + f"  InstallerUrl: {url}\n  InstallerSha256: {digest}\n"
        + "ManifestType: installer\nManifestVersion: 1.6.0\n",
        f"{IDENTIFIER}.locale.en-US.yaml": head
        + "PackageLocale: en-US\nPublisher: IRQ\nPackageName: IRQ\n"
        + "License: MIT OR Apache-2.0\nPackageUrl: https://github.com/5jad/irq-code\n"
        + "ShortDescription: A programming language for code written by AI, and its web framework.\n"
        + "ManifestType: defaultLocale\nManifestVersion: 1.6.0\n",
    }
    os.makedirs(out, exist_ok=True)
    for name, text in files.items():
        with open(os.path.join(out, name), "w", encoding="utf-8") as f:
            f.write(text)
        print(os.path.join(out, name))
    return 0


if __name__ == "__main__":
    sys.exit(main())
