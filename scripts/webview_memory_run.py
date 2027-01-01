"""Run helpers shared by the native webview drivers of the Phase 3 measurement."""

from __future__ import annotations

import subprocess
from typing import Any

from webview_memory import StaticServer, expected_for, validate_result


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
