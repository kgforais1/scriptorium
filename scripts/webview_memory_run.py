"""Run and matrix helpers shared by the webview drivers of the Phase 3 measurement."""

from __future__ import annotations

import contextlib
import json
import os
import subprocess
from collections.abc import Callable, Iterator
from datetime import datetime
from pathlib import Path
from typing import Any

from webview_memory import StaticServer, expected_for, validate_result

Job = tuple[str, int, str]  # case, repeat, build
RunOnce = Callable[[str, str, int, Path, Path, float], dict[str, Any]]
# These reject one run. Anything else, such as a failed harness build, stops the matrix.
RUN_FAILURES = (RuntimeError, OSError, json.JSONDecodeError, subprocess.TimeoutExpired)


def build_run_result(
    mode: str,
    case: str,
    build: str,
    repeat: int,
    js: dict[str, Any],
    measure: dict[str, Any],
    server: StaticServer,
) -> dict[str, Any]:
    """Return the validated result record for one measurement run."""
    indicator, loaded, require_worker, worker_pages = expected_for(case)
    result: dict[str, Any] = {
        "runId": f"{case}-{build}-r{repeat}",
        "case": case,
        "mode": mode,
        "build": build,
        "repeat": repeat,
        "expected": {
            "indicator": indicator,
            "loaded": loaded,
            "requireWorker": require_worker,
            "workerPages": worker_pages,
        },
        "js": js,
        "measure": measure,
        "server": {
            "fixtureRequests": [r for r in server.requests if r["kind"] == "fixture"],
            "mismatches": server.mismatches,
        },
    }
    result["validationErrors"] = validate_result(result)
    return result


def stop_process(proc: subprocess.Popen[bytes] | None) -> None:
    """Terminate a host process, killing it if it does not exit in time."""
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=5)


def write_json(path: Path, data: Any) -> None:
    """Write pretty JSON atomically under the out directory."""
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    try:
        temp.write_text(json.dumps(data, indent=2), encoding="utf-8")
        os.replace(temp, path)
    finally:
        temp.unlink(missing_ok=True)


@contextlib.contextmanager
def output_lock(out_dir: Path) -> Iterator[None]:
    """Hold an exclusive non-blocking lock for one measurement runner."""
    out_dir.mkdir(parents=True, exist_ok=True)
    handle = (out_dir / ".measure.lock").open("a+", encoding="utf-8")
    try:
        if os.name == "nt":
            import msvcrt

            handle.seek(0, os.SEEK_END)
            if handle.tell() == 0:
                handle.write(" ")
                handle.flush()
            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl

            fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError as exc:
        handle.close()
        raise SystemExit(f"another measurement run is using {out_dir}") from exc
    try:
        yield
    finally:
        if os.name == "nt":
            import msvcrt

            handle.seek(0)
            msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(handle.fileno(), fcntl.LOCK_UN)
        handle.close()


def _ordered_builds(repeat: int, builds: list[str]) -> list[str]:
    order = ("capped", "baseline") if repeat % 2 == 1 else ("baseline", "capped")
    return [item for item in order if item in builds]


def matrix_jobs(cases: list[str], builds: list[str], repeats: int) -> list[Job]:
    """Return (case, repeat, build) jobs, alternating which build runs first."""
    return [
        (case, repeat, build)
        for case in cases
        for repeat in range(1, repeats + 1)
        for build in _ordered_builds(repeat, builds)
    ]


def new_results_dir(out_dir: Path, mode: str) -> Path:
    """Create and return a results folder that no earlier matrix has used."""
    stem = f"{mode}-{datetime.now():%Y-%m-%dT%H%M%S}"
    attempt = 1
    while True:
        path = out_dir / "results" / (stem if attempt == 1 else f"{stem}-{attempt}")
        try:
            path.mkdir(parents=True)
        except FileExistsError:
            attempt += 1
            continue
        return path


def _run_job(
    job: Job, out_dir: Path, runs_dir: Path, timeout: float, run_once: RunOnce
) -> tuple[dict[str, Any] | None, list[str]]:
    """Run one job and return its saved result, if any, and its errors."""
    case, repeat, build = job
    try:
        result = run_once(case, build, repeat, out_dir, runs_dir, timeout)
    except RUN_FAILURES as exc:
        return None, [f"{type(exc).__name__}: {exc}"]
    write_json(runs_dir / f"{result['runId']}.full.json", result)
    return result, result.get("validationErrors") or []


def run_matrix(
    mode: str,
    jobs: list[Job],
    out_dir: Path,
    timeout: float,
    run_once: RunOnce,
    label: Callable[[dict[str, Any]], str],
) -> None:
    """Run jobs in order, saving everything in a new results folder.

    The combined file is rewritten after every run and stays marked incomplete until all
    jobs have produced a valid result, so a partial matrix cannot look finished.
    """
    with output_lock(out_dir):
        results_dir = new_results_dir(out_dir, mode)
        runs_dir = results_dir / "runs"
        runs_dir.mkdir()
        path = results_dir / f"runs-{mode}-all.json"
        runs: list[dict[str, Any]] = []
        invalid: list[dict[str, Any]] = []
        combined = {
            "mode": mode,
            "complete": False,
            "planned": len(jobs),
            "invalid": invalid,
            "runs": runs,
        }
        write_json(path, combined)
        for job in jobs:
            case, repeat, build = job
            print(f"RUN {case} {build} r{repeat}", flush=True)
            result, errors = _run_job(job, out_dir, runs_dir, timeout, run_once)
            if result is None or errors:
                invalid.append({"runId": f"{case}-{build}-r{repeat}", "errors": errors})
                print(f"  INVALID: {'; '.join(errors)}", flush=True)
            else:
                runs.append(result)
                print(label(result), flush=True)
            combined["complete"] = len(runs) == len(jobs)
            write_json(path, combined)
        print(f"wrote {len(runs)} of {len(jobs)} runs to {path}")
        if invalid:
            raise SystemExit(f"{len(invalid)} invalid {mode} run(s); results marked incomplete")
