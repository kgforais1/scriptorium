#!/usr/bin/env python3
"""Refuse to publish a release unless the tagged commit passed the required checks.

What it does:
    Reads GitHub check runs for ``GITHUB_SHA``. A required check counts only when
    it comes from the GitHub Actions app, the expected workflow path, the expected
    event, and the commit being checked. ``SAST — Semgrep`` is required only from
    a ``pull_request`` run of ``security.yml`` on the head of the merged ``main``
    pull request whose merge commit is the tagged SHA.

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
import urllib.parse
import urllib.request
from typing import Any

GITHUB_API_HOST = "api.github.com"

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
# Match workflow path and event. Display names can be shared, and CodeQL's
# default-setup run uses event ``dynamic`` rather than ``push``.
CHECK_SOURCE = {
    **{name: (".github/workflows/ci.yml", "push") for name in CI_CHECKS},
    **{name: ("dynamic/github-code-scanning/codeql", "dynamic") for name in CODEQL_CHECKS},
    SEMGREP_CHECK: (".github/workflows/security.yml", "pull_request"),
}
PENDING_STATUSES = {"queued", "in_progress", "pending", "waiting", "requested"}
RUN_URL = re.compile(r"/actions/runs/(\d+)/job/\d+(?:$|[/?#])")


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


def actions_run_id(details_url: object) -> int | None:
    """Return the Actions run id from a check run's details URL.

    Args:
        details_url: The check run ``details_url`` value.

    Returns:
        The workflow run id, or None when the URL is not an Actions job URL.
    """
    if not isinstance(details_url, str):
        return None
    match = RUN_URL.search(details_url)
    if match is None:
        return None
    return int(match.group(1))


def accepted_check_runs(runs: list[dict[str, Any]], expected_sha: str) -> list[dict[str, Any]]:
    """Keep check runs from the expected workflow path, event, and commit.

    Args:
        runs: Check-run objects. Each accepted run must already carry
            ``workflow_path``, ``workflow_event``, and ``workflow_head_sha``.
        expected_sha: The commit the check must have run on.

    Returns:
        The runs whose app, source, event, and commit match the release gate.
    """
    accepted: list[dict[str, Any]] = []
    for run in runs:
        name = run.get("name")
        if not isinstance(name, str) or not is_github_actions(run):
            continue
        expected = CHECK_SOURCE.get(name)
        if expected is None:
            continue
        path, event = expected
        if run.get("head_sha") != expected_sha or run.get("workflow_head_sha") != expected_sha:
            continue
        if run.get("workflow_path") != path or run.get("workflow_event") != event:
            continue
        accepted.append(run)
    return accepted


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


def github_api_url(path: str) -> str:
    """Return the HTTPS GitHub API URL for a relative path.

    Args:
        path: Path and query, starting with ``/``.

    Returns:
        The absolute URL on ``api.github.com``.

    Raises:
        ValueError: The path is not relative, or the URL is not HTTPS on
            ``api.github.com``.
    """
    if not path.startswith("/") or path.startswith("//") or "://" in path:
        raise ValueError("GitHub API path must start with /")
    url = f"https://{GITHUB_API_HOST}{path}"
    parsed = urllib.parse.urlparse(url)
    if (
        parsed.scheme != "https"
        or parsed.hostname != GITHUB_API_HOST
        or parsed.username is not None
        or "@" in parsed.netloc
        or parsed.port not in (None, 443)
    ):
        raise ValueError("GitHub API URL must be https://api.github.com")
    return url


def redirect_stays_on_github_api(url: str) -> bool:
    """Return whether a redirect target is still the HTTPS GitHub API.

    Args:
        url: Absolute redirect URL.

    Returns:
        True only for ``https://api.github.com`` with no userinfo and the
        default HTTPS port.
    """
    parsed = urllib.parse.urlparse(url)
    try:
        port = parsed.port
    except ValueError:
        return False
    return (
        parsed.scheme == "https"
        and parsed.hostname == GITHUB_API_HOST
        and port in (None, 443)
        and parsed.username is None
        and "@" not in parsed.netloc
    )


class GitHubApiRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Follow a redirect only when the next request stays on the GitHub API."""

    def redirect_request(
        self,
        req: urllib.request.Request,
        fp: Any,
        code: int,
        msg: str,
        headers: Any,
        newurl: str,
    ) -> urllib.request.Request | None:
        """Return the redirected request, or refuse a target off the API host.

        Args:
            req: The request that received the redirect.
            fp: The redirect response body.
            code: The redirect status.
            msg: The redirect reason.
            headers: The redirect response headers.
            newurl: The ``Location`` URL, which may be relative.

        Returns:
            The next request when it stays on ``https://api.github.com``.

        Raises:
            urllib.error.HTTPError: The redirect leaves that HTTPS host.
        """
        absolute = urllib.parse.urljoin(req.full_url, newurl)
        if not redirect_stays_on_github_api(absolute):
            raise urllib.error.HTTPError(
                absolute,
                code,
                "redirect left https://api.github.com",
                headers,
                fp,
            )
        return super().redirect_request(req, fp, code, msg, headers, absolute)


def without_credential(text: str, credential: str) -> str:
    """Return text with the GitHub credential removed.

    Args:
        text: Message that might include the credential.
        credential: The token read from the environment.

    Returns:
        The message, with the credential replaced when it was present.
    """
    if credential and credential in text:
        return text.replace(credential, "[redacted]")
    return text


def github_get(path: str, token: str) -> Any:
    """GET a GitHub API path and decode the JSON body.

    Args:
        path: Path and query, starting with ``/``.
        token: Token sent as a bearer credential.

    Returns:
        The decoded JSON value.

    Raises:
        ValueError: The path is not an HTTPS URL on ``api.github.com``.
        urllib.error.URLError: The request failed, or a redirect left that host.
        json.JSONDecodeError: The body was not JSON.
    """
    request = urllib.request.Request(
        github_api_url(path),
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {token}",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "scriptorium-release-checks",
        },
    )
    # The first URL and every redirect must stay on https://api.github.com.
    opener = urllib.request.build_opener(GitHubApiRedirectHandler())
    with opener.open(request, timeout=30) as response:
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


def attach_workflow_sources(repo: str, runs: list[dict[str, Any]], token: str) -> None:
    """Fill workflow path, event, and head SHA on GitHub Actions check runs.

    Args:
        repo: ``owner/name``.
        runs: Check-run objects to annotate in place.
        token: GitHub token.

    Raises:
        ValueError: A workflow run response was missing path, event, or head SHA.
    """
    cache: dict[int, tuple[str, str, str]] = {}
    for run in runs:
        if not is_github_actions(run):
            continue
        run_id = actions_run_id(run.get("details_url"))
        if run_id is None:
            continue
        if run_id not in cache:
            payload = github_get(f"/repos/{repo}/actions/runs/{run_id}", token)
            if not isinstance(payload, dict):
                raise ValueError(f"Actions run {run_id} was not an object")
            path = payload.get("path")
            event = payload.get("event")
            head_sha = payload.get("head_sha")
            if (
                not isinstance(path, str)
                or not isinstance(event, str)
                or not isinstance(head_sha, str)
            ):
                raise ValueError(f"Actions run {run_id} had no path, event, or head SHA")
            cache[run_id] = (path, event, head_sha)
        path, event, head_sha = cache[run_id]
        run["workflow_path"] = path
        run["workflow_event"] = event
        run["workflow_head_sha"] = head_sha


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


def latest_accepted_runs(repo: str, sha: str, token: str) -> dict[str, dict[str, Any]]:
    """Return the newest accepted check run for each name on one commit.

    Args:
        repo: ``owner/name``.
        sha: Commit SHA.
        token: GitHub token.

    Returns:
        A mapping of check name to the newest accepted run.
    """
    runs = fetch_check_runs(repo, sha, token)
    attach_workflow_sources(repo, runs, token)
    return latest_by_name(accepted_check_runs(runs, sha))


def semgrep_state(repo: str, sha: str, token: str) -> tuple[str, str]:
    """Require a pull-request Semgrep run on the merged pull request head.

    Args:
        repo: ``owner/name``.
        sha: Tagged commit SHA.
        token: GitHub token.

    Returns:
        ``("pass", "")``, ``("wait", reason)``, or ``("fail", reason)``.
    """
    head = release_pull_head(fetch_pulls(repo, sha, token), sha)
    if head is None:
        return "wait", "no merged main pull request has this commit as its merge commit"
    latest = latest_accepted_runs(repo, head, token)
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
            latest = latest_accepted_runs(repo, sha, token)
            commit_state, commit_detail = evaluate_checks(REQUIRED_ON_COMMIT, latest)
            if commit_state == "fail":
                print(without_credential(commit_detail, token), file=sys.stderr)
                return 1
            semgrep, semgrep_detail = semgrep_state(repo, sha, token)
            if semgrep == "fail":
                print(without_credential(semgrep_detail, token), file=sys.stderr)
                return 1
            if commit_state == "pass" and semgrep == "pass":
                print(f"required checks passed for {sha}")
                return 0
            last_wait = "; ".join(part for part in (commit_detail, semgrep_detail) if part)
        except (urllib.error.URLError, TimeoutError, ValueError) as exc:
            last_wait = f"GitHub check lookup failed: {exc}"
        last_wait = without_credential(last_wait, token)
        if time.monotonic() >= deadline:
            print(f"required checks did not pass: {last_wait}", file=sys.stderr)
            return 1
        print(f"waiting for required checks: {last_wait}")
        time.sleep(poll)


if __name__ == "__main__":
    sys.exit(main())
