"""Tests for ci/scripts/require_release_checks.py."""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "ci" / "scripts" / "require_release_checks.py"


def load_module():
    """Load the release-check gate from its script path."""
    spec = importlib.util.spec_from_file_location("require_release_checks", SCRIPT)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


checks = load_module()


def run(
    name: str,
    run_id: int,
    status: str,
    conclusion: str | None,
    workflow: str = "CI",
    slug: str = "github-actions",
    app_id: int = 15368,
) -> dict:
    """Build one check-run object."""
    return {
        "name": name,
        "id": run_id,
        "status": status,
        "conclusion": conclusion,
        "workflow_name": workflow,
        "app": {"slug": slug, "id": app_id},
    }


class RequireReleaseChecksTests(unittest.TestCase):
    """Decision logic for the release check gate."""

    def test_latest_run_wins(self) -> None:
        """A newer rerun replaces an older failure of the same check."""
        latest = checks.latest_by_name(
            checks.trusted_check_runs(
                [
                    run("Lint & format", 1, "completed", "failure"),
                    run("Lint & format", 4, "completed", "success"),
                ]
            )
        )
        state, detail = checks.evaluate_checks(("Lint & format",), latest)
        self.assertEqual(state, "pass")
        self.assertEqual(detail, "")

    def test_failed_check_fails_closed(self) -> None:
        """A completed check that did not succeed blocks the release."""
        latest = checks.latest_by_name(
            checks.trusted_check_runs([run("Tests & coverage", 2, "completed", "failure")])
        )
        state, detail = checks.evaluate_checks(("Tests & coverage",), latest)
        self.assertEqual(state, "fail")
        self.assertIn("Tests & coverage", detail)

    def test_missing_check_waits(self) -> None:
        """A required check that has not appeared yet is not treated as a pass."""
        state, detail = checks.evaluate_checks(("Dependency audit",), {})
        self.assertEqual(state, "wait")
        self.assertIn("Dependency audit", detail)

    def test_pending_check_waits(self) -> None:
        """An in-progress check keeps the gate waiting."""
        latest = checks.latest_by_name(
            checks.trusted_check_runs([run("Rust (src-tauri)", 3, "in_progress", None)])
        )
        state, detail = checks.evaluate_checks(("Rust (src-tauri)",), latest)
        self.assertEqual(state, "wait")
        self.assertIn("in_progress", detail)

    def test_other_apps_and_workflows_are_ignored(self) -> None:
        """A matching name from another app or workflow does not satisfy the gate."""
        trusted = checks.trusted_check_runs(
            [
                run(
                    "Lint & format", 1, "completed", "success", slug="sonarqubecloud", app_id=12526
                ),
                run("Lint & format", 2, "completed", "success", workflow="Other"),
                run("Lint & format", 3, "completed", "success"),
            ]
        )
        self.assertEqual([item["id"] for item in trusted], [3])

    def test_release_pull_requires_main_merge_commit(self) -> None:
        """Semgrep is read only from the pull request that merged this commit to main."""
        head = checks.release_pull_head(
            [
                {
                    "merged_at": "2026-12-26T00:00:00Z",
                    "merge_commit_sha": "other",
                    "base": {"ref": "main"},
                    "head": {"sha": "aaa"},
                },
                {
                    "merged_at": "2026-12-26T00:00:00Z",
                    "merge_commit_sha": "tagged",
                    "base": {"ref": "release"},
                    "head": {"sha": "bbb"},
                },
                {
                    "merged_at": "2026-12-26T00:00:00Z",
                    "merge_commit_sha": "tagged",
                    "base": {"ref": "main"},
                    "head": {"sha": "ccc"},
                },
            ],
            "tagged",
        )
        self.assertEqual(head, "ccc")

    def test_semgrep_is_required(self) -> None:
        """The Semgrep check name matches the ruleset context."""
        self.assertEqual(checks.SEMGREP_CHECK, "SAST — Semgrep")
        self.assertEqual(checks.CHECK_WORKFLOW["SAST — Semgrep"], "Security")
        self.assertEqual(checks.CHECK_WORKFLOW["Analyze (python)"], "Push on main")
        self.assertIn("Rust coverage", checks.REQUIRED_ON_COMMIT)
        self.assertNotIn(checks.SEMGREP_CHECK, checks.REQUIRED_ON_COMMIT)


if __name__ == "__main__":
    unittest.main()
