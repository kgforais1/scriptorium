"""Tests for ci/scripts/check_app_version.py."""

from __future__ import annotations

import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "ci" / "scripts" / "check_app_version.py"


def load_module():
    """Load the version checker from its script path."""
    spec = importlib.util.spec_from_file_location("check_app_version", SCRIPT)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


check_app_version = load_module()


def write_tree(
    root: Path,
    version: str = "0.3.0",
    cargo: str | None = None,
    lock: str | None = None,
) -> None:
    """Write a minimal set of version files under root."""
    (root / "src-tauri").mkdir()
    (root / "VERSION").write_text(f"{version}\n", encoding="utf-8")
    (root / "package.json").write_text(json.dumps({"version": version}), encoding="utf-8")
    (root / "src-tauri" / "tauri.conf.json").write_text(
        json.dumps({"version": version}), encoding="utf-8"
    )
    (root / "src-tauri" / "Cargo.toml").write_text(
        f'[package]\nversion = "{cargo or version}"\n', encoding="utf-8"
    )
    (root / "src-tauri" / "Cargo.lock").write_text(
        f'[[package]]\nname = "scriptorium"\nversion = "{lock or version}"\n',
        encoding="utf-8",
    )
    (root / "pyproject.toml").write_text(
        f'[project]\nname = "scriptorium"\nversion = "{version}"\n',
        encoding="utf-8",
    )


class CheckAppVersionTests(unittest.TestCase):
    """Version-file agreement and tag matching."""

    def test_agreeing_files_return_the_version(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_tree(root)
            self.assertEqual(check_app_version.check_versions(root, None), "0.3.0")

    def test_mismatch_is_an_error(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_tree(root, cargo="0.2.0")
            with self.assertRaises(ValueError):
                check_app_version.check_versions(root, None)

    def test_version_comes_from_the_manifest_table(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_tree(root)
            (root / "src-tauri" / "Cargo.toml").write_text(
                '[workspace.package]\nversion = "0.3.0"\n\n'
                '[package]\nname = "scriptorium"\nversion = "0.2.0"\n',
                encoding="utf-8",
            )
            (root / "pyproject.toml").write_text(
                '[tool.release]\nversion = "0.3.0"\n\n'
                '[project]\nname = "scriptorium"\nversion = "0.2.0"\n',
                encoding="utf-8",
            )
            with self.assertRaises(ValueError):
                check_app_version.check_versions(root, None)

    def test_cargo_lock_mismatch_is_an_error(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_tree(root, lock="0.2.0")
            with self.assertRaises(ValueError):
                check_app_version.check_versions(root, None)

    def test_tag_must_match_version(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_tree(root)
            with self.assertRaises(ValueError):
                check_app_version.check_versions(root, "refs/tags/v0.2.0")
            self.assertEqual(check_app_version.check_versions(root, "refs/tags/v0.3.0"), "0.3.0")

    def test_main_writes_github_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_tree(root)
            output = root / "github_output"
            with mock.patch.dict(os.environ, {"GITHUB_OUTPUT": str(output)}, clear=False):
                self.assertEqual(check_app_version.main(["--root", str(root)]), 0)
            self.assertEqual(output.read_text(encoding="utf-8"), "version=0.3.0\n")


if __name__ == "__main__":
    unittest.main()
