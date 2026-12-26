#!/usr/bin/env python3
"""Refuse to publish a release unless the tagged commit passed the required checks.

What it does:
    Reads GitHub check runs for ``GITHUB_SHA``. A required check counts only when
    it comes from the GitHub Actions app and the expected workflow. ``SAST — Semgrep``
    runs on pull requests, not on ``main``, so this script requires that check on
    the head of the merged ``main`` pull request whose merge commit is the tagged SHA.

Inputs:
    ``GITHUB_REPOSITORY``, ``GITHUB_SHA``, and ``GH_TOKEN`` or ``GITHUB_TOKEN``.
    Optional ``RELEASE_CHECK_TIMEOUT_SEC`` (default 900) and
    ``RELEASE_CHECK_POLL_SEC`` (default 30).

Output:
    Exit 0 when every required check succeeded. Exit 1 when a check failed, or
    when a check is still missing or pending at the timeout.

Requirements:
    Network access to the GitHub API, and a token that can read checks, Actions
    jobs, and pull requests.
"""

from __future__ import annotations

import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from typing import Any

# Checks the default-branch ruleset requires, limited to jobs that run on a push
# to main. Semgrep is required separately, on the pull-request head.
CI_CHECKS = (
    "Policy (file size, docs, backlog)",
    "Lint & format",
    "Type check (Python)",
    "Tests & coverage",
    "Secret scan (gitleaks)",
    "Rust (src-tauri)",
    "Rust (windows-latest)",
    "Rust (macos-latest)",
    "Rust coverage",
    "Type check (TypeScript)",
    "Lint & test (TypeScript)",
    "Third-party licences",
    "Dependency audit",
)
CODEQL_CHECKS = (
    "Analyze (actions)",
    "Analyze (javascript-typescript)",
    "Analyze (python)",
    "Analyze (rust)",
)
REQUIRED_ON_COMMIT = CI_CHECKS + CODEQL_CHECKS

SEMGREP_CHECK = "SAST — Semgrep"
GITHUB_ACTIONS_SLUG = "github-actions"
GITHUB_ACTIONS_APP_ID = 15368
# CodeQL default setup names the main-branch workflow after the push event.
CHECK_WORKFLOW = {
    **{name: "CI" for name in CI_CHECKS},
    **{name: "Push on main" for name in CODEQL_CHECKS},
    SEMGREP_CHECK: "Security",
}
PENDING_STATUSES = {"queued", "in_progress", "pending", "waiting", "requested"}
JOB_URL = re.compile(r"/actions/runs/\d+/job/(\d+)(?:$|[/?#])")


def is_github_actions(run: dict[str, Any]) -> bool:
    """Return whether a check run was posted by the GitHub Actions app.

    Args:
        run: One check-run object.

    Returns:
        True when the app slug and id match GitHub Actions.
    """
    app = run.get("app")
    if not isinstance(app, dict):
        return False
    return app.get("slug") == GITHUB_ACTIONS_SLUG and app.get("id") == GITHUB_ACTIONS_APP_ID


def actions_job_id(details_url: object) -> int | None:
    """Return the Actions job id from a check run's details URL.

    Args:
        details_url: The check run ``details_url`` value.

    Returns:
        The job id, or None when the URL is not an Actions job URL.
    """
    if not isinstance(details_url, str):
        return None
    match = JOB_URL.search(details_url)
    if match is None:
        return None
    return int(match.group(1))


def trusted_check_runs(runs: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Keep check runs from the expected GitHub Actions workflow.

    Args:
        runs: Check-run objects. Each trusted run must already carry
            ``workflow_name``.

    Returns:
        The runs whose app, name, and workflow match the release gate.
    """
    trusted: list[dict[str, Any]] = []
    for run in runs:
        name = run.get("name")
        if not isinstance(name, str) or not is_github_actions(run):
            continue
        expected = CHECK_WORKFLOW.get(name)
        if expected is None or run.get("workflow_name") != expected:
            continue
        trusted.append(run)
    return trusted


def latest_by_name(runs: list[dict[str, Any]]) -> dict[str, dict[str, Any]]:
    """Return the newest check run for each check name.

    Args:
        runs: Check-run objects from the GitHub API.

    Returns:
        A mapping of check name to the run with the greatest id.
    """
    latest: dict[str, dict[str, Any]] = {}
    for run in runs:
        name = run.get("name")
        run_id = run.get("id")
        if not isinstance(name, str) or not isinstance(run_id, int):
            continue
        previous = latest.get(name)
        previous_id = previous.get("id") if previous is not None else None
        if not isinstance(previous_id, int) or run_id > previous_id:
            latest[name] = run
    return latest


def evaluate_checks(
    required: tuple[str, ...], latest: dict[str, dict[str, Any]]
) -> tuple[str, str]:
    """Classify required checks as pass, wait, or fail.

    Args:
        required: Check names that must succeed.
        latest: Newest check run for each name.

    Returns:
        ``("pass", "")``, ``("wait", reason)``, or ``("fail", reason)``.
    """
    waiting: list[str] = []
    for name in required:
        run = latest.get(name)
        if run is None:
            waiting.append(f"{name} has not started")
            continue
        status = run.get("status")
        conclusion = run.get("conclusion")
        if status in PENDING_STATUSES or status != "completed":
            waiting.append(f"{name} is {status}")
            continue
        if conclusion != "success":
            return "fail", f"{name} concluded {conclusion}"
    if waiting:
        return "wait", "; ".join(waiting)
    return "pass", ""


def release_pull_head(pulls: list[dict[str, Any]], tagged_sha: str) -> str | None:
    """Return the head SHA of the merged main pull request for this release commit.

    Args:
        pulls: Pull-request objects associated with the tagged commit.
        tagged_sha: The commit the release tag points at.

    Returns:
        The pull-request head SHA when exactly one merged ``main`` pull request
        has ``tagged_sha`` as its merge commit. Otherwise None.
    """
    heads: list[str] = []
    for pull in pulls:
        if pull.get("merge_commit_sha") != tagged_sha or not pull.get("merged_at"):
            continue
        base = pull.get("base")
        head = pull.get("head")
        if not isinstance(base, dict) or base.get("ref") != "main":
            continue
        if not isinstance(head, dict):
            continue
        sha = head.get("sha")
        if isinstance(sha, str) and sha:
            heads.append(sha)
    if len(heads) != 1:
        return None
    return heads[0]


def github_get(path: str, token: str) -> Any:
    """GET a GitHub API path and decode the JSON body.

    Args:
        path: Path and query, starting with ``/``.
        token: Token sent as a bearer credential.

    Returns:
        The decoded JSON value.

    Raises:
        urllib.error.URLError: The request failed.
        json.JSONDecodeError: The body was not JSON.
    """
    request = urllib.request.Request(
        f"https://api.github.com{path}",
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {token}",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "scriptorium-release-checks",
        },
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.loads(response.read().decode("utf-8"))


def fetch_check_runs(repo: str, sha: str, token: str) -> list[dict[str, Any]]:
    """Fetch every check run for one commit.

    Args:
        repo: ``owner/name``.
        sha: Commit SHA.
        token: GitHub token.

    Returns:
        The check-run objects.
    """
    runs: list[dict[str, Any]] = []
    page = 1
    while True:
        payload = github_get(
            f"/repos/{repo}/commits/{sha}/check-runs?per_page=100&page={page}",
            token,
        )
        if not isinstance(payload, dict):
            raise ValueError("check-runs response was not an object")
        batch = payload.get("check_runs")
        if not isinstance(batch, list):
            raise ValueError("check-runs response had no check_runs list")
        runs.extend(item for item in batch if isinstance(item, dict))
        if len(batch) < 100:
            return runs
        page += 1


def attach_workflow_names(repo: str, runs: list[dict[str, Any]], token: str) -> None:
    """Fill ``workflow_name`` on GitHub Actions check runs.

    Args:
        repo: ``owner/name``.
        runs: Check-run objects to annotate in place.
        token: GitHub token.

    Raises:
        ValueError: A job response had no workflow name.
    """
    cache: dict[int, str] = {}
    for run in runs:
        if not is_github_actions(run):
            continue
        job_id = actions_job_id(run.get("details_url"))
        if job_id is None:
            continue
        if job_id not in cache:
            payload = github_get(f"/repos/{repo}/actions/jobs/{job_id}", token)
            if not isinstance(payload, dict) or not isinstance(payload.get("workflow_name"), str):
                raise ValueError(f"Actions job {job_id} had no workflow name")
            cache[job_id] = payload["workflow_name"]
        run["workflow_name"] = cache[job_id]


def fetch_pulls(repo: str, sha: str, token: str) -> list[dict[str, Any]]:
    """Fetch pull requests associated with one commit.

    Args:
        repo: ``owner/name``.
        sha: Commit SHA.
        token: GitHub token.

    Returns:
        The pull-request objects.
    """
    payload = github_get(f"/repos/{repo}/commits/{sha}/pulls?per_page=100", token)
    if not isinstance(payload, list):
        raise ValueError("associated pulls response was not a list")
    return [item for item in payload if isinstance(item, dict)]


def latest_trusted_runs(repo: str, sha: str, token: str) -> dict[str, dict[str, Any]]:
    """Return the newest trusted check run for each name on one commit.

    Args:
        repo: ``owner/name``.
        sha: Commit SHA.
        token: GitHub token.

    Returns:
        A mapping of check name to the newest trusted run.
    """
    runs = fetch_check_runs(repo, sha, token)
    attach_workflow_names(repo, runs, token)
    return latest_by_name(trusted_check_runs(runs))


def semgrep_state(
    repo: str, sha: str, token: str, tagged_latest: dict[str, dict[str, Any]]
) -> tuple[str, str]:
    """Require Semgrep on the tagged commit, or on its merged pull-request head.

    Args:
        repo: ``owner/name``.
        sha: Tagged commit SHA.
        token: GitHub token.
        tagged_latest: Newest trusted check runs on the tagged commit.

    Returns:
        ``("pass", "")``, ``("wait", reason)``, or ``("fail", reason)``.
    """
    tagged = evaluate_checks((SEMGREP_CHECK,), tagged_latest)
    if tagged[0] != "wait" or SEMGREP_CHECK in tagged_latest:
        return tagged
    head = release_pull_head(fetch_pulls(repo, sha, token), sha)
    if head is None:
        return "wait", "no merged main pull request has this commit as its merge commit"
    latest = latest_trusted_runs(repo, head, token)
    state, detail = evaluate_checks((SEMGREP_CHECK,), latest)
    if state == "pass":
        return "pass", ""
    return state, f"pull request head {head}: {detail}"


def required_env(name: str) -> str:
    """Return a required environment variable.

    Args:
        name: Variable name.

    Returns:
        The variable value.

    Raises:
        ValueError: The variable is missing or empty.
    """
    value = os.environ.get(name, "")
    if not value:
        raise ValueError(f"{name} is required")
    return value


def positive_int(name: str, default: int) -> int:
    """Read a positive integer environment variable.

    Args:
        name: Variable name.
        default: Value used when the variable is unset.

    Returns:
        The integer value.

    Raises:
        ValueError: The value is not a positive integer.
    """
    raw = os.environ.get(name)
    if raw is None or raw == "":
        return default
    if not raw.isdigit() or int(raw) < 1:
        raise ValueError(f"{name} must be a positive integer")
    return int(raw)


def main() -> int:
    """Poll until the tagged commit's required checks pass or the timeout ends."""
    try:
        repo = required_env("GITHUB_REPOSITORY")
        sha = required_env("GITHUB_SHA")
        token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN") or ""
        if not token:
            raise ValueError("GH_TOKEN or GITHUB_TOKEN is required")
        timeout = positive_int("RELEASE_CHECK_TIMEOUT_SEC", 900)
        poll = positive_int("RELEASE_CHECK_POLL_SEC", 30)
    except ValueError as exc:
        print(exc, file=sys.stderr)
        return 1

    deadline = time.monotonic() + timeout
    last_wait = "required checks have not been read"
    while True:
        try:
            latest = latest_trusted_runs(repo, sha, token)
            commit_state, commit_detail = evaluate_checks(REQUIRED_ON_COMMIT, latest)
            if commit_state == "fail":
                print(commit_detail, file=sys.stderr)
                return 1
            semgrep, semgrep_detail = semgrep_state(repo, sha, token, latest)
            if semgrep == "fail":
                print(semgrep_detail, file=sys.stderr)
                return 1
            if commit_state == "pass" and semgrep == "pass":
                print(f"required checks passed for {sha}")
                return 0
            last_wait = "; ".join(part for part in (commit_detail, semgrep_detail) if part)
        except (urllib.error.URLError, TimeoutError, ValueError, json.JSONDecodeError) as exc:
            last_wait = f"GitHub check lookup failed: {exc}"
        if time.monotonic() >= deadline:
            print(f"required checks did not pass: {last_wait}", file=sys.stderr)
            return 1
        print(f"waiting for required checks: {last_wait}")
        time.sleep(poll)


if __name__ == "__main__":
    sys.exit(main())
