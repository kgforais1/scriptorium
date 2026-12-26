"""Tests for ci/scripts/require_release_checks.py."""

from __future__ import annotations

import importlib.util
import unittest
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "ci" / "scripts" / "require_release_checks.py"
SHA = "tagged-sha"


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
    path: str = ".github/workflows/ci.yml",
    event: str = "push",
    sha: str = SHA,
    slug: str = "github-actions",
    app_id: int = 15368,
) -> dict:
    """Build one check-run object."""
    return {
        "name": name,
        "id": run_id,
        "status": status,
        "conclusion": conclusion,
        "head_sha": sha,
        "workflow_path": path,
        "workflow_event": event,
        "workflow_head_sha": sha,
        "app": {"slug": slug, "id": app_id},
    }


class RequireReleaseChecksTests(unittest.TestCase):
    """Decision logic for the release check gate."""

    def test_latest_run_wins(self) -> None:
        """A newer rerun replaces an older failure of the same check."""
        latest = checks.latest_by_name(
            checks.accepted_check_runs(
                [
                    run("Lint & format", 1, "completed", "failure"),
                    run("Lint & format", 4, "completed", "success"),
                ],
                SHA,
            )
        )
        state, detail = checks.evaluate_checks(("Lint & format",), latest)
        self.assertEqual(state, "pass")
        self.assertEqual(detail, "")

    def test_failed_check_fails_closed(self) -> None:
        """A completed check that did not succeed blocks the release."""
        latest = checks.latest_by_name(
            checks.accepted_check_runs([run("Tests & coverage", 2, "completed", "failure")], SHA)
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
            checks.accepted_check_runs([run("Rust (src-tauri)", 3, "in_progress", None)], SHA)
        )
        state, detail = checks.evaluate_checks(("Rust (src-tauri)",), latest)
        self.assertEqual(state, "wait")
        self.assertIn("in_progress", detail)

    def test_other_apps_events_and_commits_are_ignored(self) -> None:
        """A matching name from another source, event, or commit does not count."""
        accepted = checks.accepted_check_runs(
            [
                run(
                    "Lint & format",
                    1,
                    "completed",
                    "success",
                    slug="sonarqubecloud",
                    app_id=12526,
                ),
                run("Lint & format", 2, "completed", "success", event="pull_request"),
                run("Lint & format", 3, "completed", "success", sha="other-sha"),
                run(
                    "SAST — Semgrep",
                    4,
                    "completed",
                    "success",
                    path=".github/workflows/security.yml",
                    event="schedule",
                ),
                run("Lint & format", 5, "completed", "success"),
            ],
            SHA,
        )
        self.assertEqual([item["id"] for item in accepted], [5])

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
        self.assertEqual(
            checks.CHECK_SOURCE["SAST — Semgrep"],
            (".github/workflows/security.yml", "pull_request"),
        )
        self.assertEqual(
            checks.CHECK_SOURCE["Analyze (python)"],
            ("dynamic/github-code-scanning/codeql", "dynamic"),
        )
        self.assertIn("Rust coverage", checks.REQUIRED_ON_COMMIT)
        self.assertNotIn(checks.SEMGREP_CHECK, checks.REQUIRED_ON_COMMIT)

    def test_github_api_url_requires_https_api_host(self) -> None:
        """Only a relative path on the GitHub API host is opened."""
        self.assertEqual(
            checks.github_api_url("/repos/owner/name"),
            "https://api.github.com/repos/owner/name",
        )
        with self.assertRaises(ValueError):
            checks.github_api_url("https://example.com/repos/owner/name")
        with self.assertRaises(ValueError):
            checks.github_api_url("//example.com/repos/owner/name")

    def test_logged_text_drops_the_credential(self) -> None:
        """A failure message does not repeat the GitHub token."""
        self.assertEqual(
            checks.without_credential("lookup failed: ghp_example", "ghp_example"),
            "lookup failed: [redacted]",
        )
        self.assertEqual(checks.without_credential("check failed", "ghp_example"), "check failed")

    def test_redirect_stays_on_the_github_api(self) -> None:
        """A redirect may continue only on https://api.github.com."""
        handler = checks.GitHubApiRedirectHandler()
        request = urllib.request.Request("https://api.github.com/repos/owner/name")
        redirected = handler.redirect_request(
            request,
            None,
            302,
            "Found",
            {},
            "https://api.github.com/repos/owner/other",
        )
        self.assertIsNotNone(redirected)
        assert redirected is not None
        self.assertEqual(redirected.full_url, "https://api.github.com/repos/owner/other")
        with self.assertRaises(urllib.error.HTTPError):
            handler.redirect_request(request, None, 302, "Found", {}, "https://example.com/steal")
        with self.assertRaises(urllib.error.HTTPError):
            handler.redirect_request(
                request, None, 302, "Found", {}, "http://api.github.com/repos/owner/name"
            )


if __name__ == "__main__":
    unittest.main()
