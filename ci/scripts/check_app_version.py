#!/usr/bin/env python3
"""
check_app_version.py — keep the app version files on one value.

Reads VERSION and checks that package.json, src-tauri/tauri.conf.json,
src-tauri/Cargo.toml, src-tauri/Cargo.lock, and pyproject.toml carry the same
MAJOR.MINOR.PATCH. When GITHUB_REF is a v-tag, the tag must match that version.

Inputs:
  --root PATH   repository root (default: current working directory)
  GITHUB_REF    optional; refs/tags/vX.Y.Z is checked against VERSION
  GITHUB_OUTPUT optional; writes version=X.Y.Z for a later workflow step

Outputs:
  Prints the agreed version. Exit 0 on success; exit 1 on a mismatch or a
  malformed VERSION; exit 2 on a usage error.

Requirements:
  Python 3.11+ (stdlib only).
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tomllib
from pathlib import Path

VERSION_RE = re.compile(r"^\d+\.\d+\.\d+$", re.ASCII)


def read_version_file(root: Path) -> str:
    """Return the stripped contents of VERSION."""
    return (root / "VERSION").read_text(encoding="utf-8").strip()


def read_cargo_lock_version(root: Path) -> str | None:
    """Return the scriptorium package version from Cargo.lock, if it is unique."""
    lock = tomllib.loads((root / "src-tauri" / "Cargo.lock").read_text(encoding="utf-8"))
    matches = [
        package.get("version")
        for package in lock.get("package", [])
        if package.get("name") == "scriptorium"
    ]
    if len(matches) != 1 or not isinstance(matches[0], str):
        return None
    return matches[0]


def read_toml_table_version(path: Path, table: str) -> str | None:
    """Return table.version from a TOML file, or None when that value is missing."""
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    section = data.get(table)
    if not isinstance(section, dict):
        return None
    version = section.get("version")
    return version if isinstance(version, str) else None


def collect_versions(root: Path) -> dict[str, str | None]:
    """Return the version string found in each tracked version file."""
    package = json.loads((root / "package.json").read_text(encoding="utf-8"))
    tauri = json.loads((root / "src-tauri" / "tauri.conf.json").read_text(encoding="utf-8"))
    return {
        "package.json": package.get("version"),
        "src-tauri/tauri.conf.json": tauri.get("version"),
        "src-tauri/Cargo.toml": read_toml_table_version(
            root / "src-tauri" / "Cargo.toml", "package"
        ),
        "src-tauri/Cargo.lock": read_cargo_lock_version(root),
        "pyproject.toml": read_toml_table_version(root / "pyproject.toml", "project"),
    }


def check_versions(root: Path, github_ref: str | None) -> str:
    """Return VERSION after confirming the other files, and the tag, agree."""
    version = read_version_file(root)
    if not VERSION_RE.fullmatch(version):
        raise ValueError(f"VERSION must be MAJOR.MINOR.PATCH, got: {version}")
    mismatches = [
        f"{name} is {found}, VERSION is {version}"
        for name, found in collect_versions(root).items()
        if found != version
    ]
    if mismatches:
        raise ValueError("; ".join(mismatches))
    if github_ref and github_ref.startswith("refs/tags/v"):
        tag = github_ref.removeprefix("refs/tags/v")
        if tag != version:
            raise ValueError(f"tag {github_ref} does not match VERSION {version}")
    return version


def main(argv: list[str] | None = None) -> int:
    """Run the version check and write the GitHub Actions output when asked."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path.cwd())
    args = parser.parse_args(argv)
    try:
        version = check_versions(args.root, os.environ.get("GITHUB_REF"))
    except (OSError, ValueError) as exc:
        print(exc, file=sys.stderr)
        return 1
    print(version)
    output = os.environ.get("GITHUB_OUTPUT")
    if output:
        with Path(output).open("a", encoding="utf-8") as handle:
            handle.write(f"version={version}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
