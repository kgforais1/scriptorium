#!/usr/bin/env python3
"""Windows WebView2 host driver for the Phase 3 webview memory measurement.

Mirrors the WKWebView driver: launches the single-file WinForms/WebView2 host exe
with a 12-arg CLI contract (the 12th arg is the per-run user-data folder), then
reads msedgewebview2.exe process peaks via a PowerShell helper.
"""

from __future__ import annotations

import base64
import json
import platform
import shutil
import subprocess
import time
from pathlib import Path
from typing import Any

from webview_memory import (
    WORKER_SHIM,
    StaticServer,
    expected_for,
    render_stub,
    validate_result,
)

SCRIPTS = Path(__file__).resolve().parent
HARNESS_DIR = SCRIPTS / "webview_memory_webview2_harness"
CSPROJ = HARNESS_DIR / "webview-memory-webview2.csproj"
WEBVIEW2_EXE_NAME = "webview2-harness.exe"
QUIET_MS = 1000

_WEBVIEW2_ENUM_SCRIPT = r"""
$c = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'"
if (-not $c) { Write-Output '[]'; exit 0 }
$ids = @($c | ForEach-Object { $_.ProcessId })
$p = Get-Process -Id $ids
$out = @()
foreach ($proc in $p) {
    $cmd = ''
    $ppid = $null
    $citem = Get-CimInstance Win32_Process -Filter "ProcessId=$($proc.Id)"
    if ($citem) {
        $cmd = [string]$citem.CommandLine
        $ppid = [int]$citem.ParentProcessId
    }
    $out += [pscustomobject]@{
        pid = $proc.Id
        ppid = $ppid
        peakWorkingSet = $proc.PeakWorkingSet64
        workingSet = $proc.WorkingSet64
        privateMemorySize = $proc.PrivateMemorySize64
        commandLine = $cmd
    }
}
Write-Output (ConvertTo-Json -Compress -InputObject $out)
"""

# $PID is a read-only PowerShell automatic variable, hence $targetPid.
_WEBVIEW2_PID_SCRIPT = r"""
$targetPid = {pid}
$c = Get-CimInstance Win32_Process -Filter "ProcessId=$targetPid"
if (-not $c) { Write-Output 'null'; exit 0 }
$proc = Get-Process -Id $targetPid
$out = [pscustomobject]@{
    pid = [int]$c.ProcessId
    ppid = [int]$c.ParentProcessId
    peakWorkingSet = $proc.PeakWorkingSet64
    workingSet = $proc.WorkingSet64
    privateMemorySize = $proc.PrivateMemorySize64
    commandLine = [string]$c.CommandLine
}
Write-Output (ConvertTo-Json -Compress -InputObject $out)
"""


def _current_rid() -> str:
    """Return the dotnet RID matching the current machine architecture."""
    machine = platform.machine().upper()
    if machine in ("ARM64", "ARM"):
        return "win-arm64"
    return "win-x64"


def build_webview2_harness(out_dir: Path) -> Path:
    """Publish the single-file WebView2 host exe into out_dir (cached by source mtimes)."""
    out_dir.mkdir(parents=True, exist_ok=True)
    binary = out_dir / WEBVIEW2_EXE_NAME
    staleness = max([CSPROJ.stat().st_mtime, (HARNESS_DIR / "Program.cs").stat().st_mtime])
    if not binary.exists() or binary.stat().st_mtime < staleness:
        subprocess.run(
            [
                "dotnet",
                "publish",
                "-c",
                "Release",
                "-r",
                _current_rid(),
                "-p:PublishSingleFile=true",
                "-o",
                str(out_dir),
                str(CSPROJ),
            ],
            check=True,
        )
    return binary


def _powershell_encoded(script: str) -> str:
    """Base64-encode a PowerShell script as UTF-16LE for -EncodedCommand."""
    return base64.b64encode(script.encode("utf-16-le")).decode("ascii")


def _run_powershell(script: str) -> str:
    """Run a PowerShell script via -EncodedCommand and return stdout."""
    result = subprocess.run(
        ["powershell", "-EncodedCommand", _powershell_encoded(script)],
        capture_output=True,
        text=True,
        check=True,
    )
    return result.stdout


def webview2_process_table() -> dict[int, dict[str, Any]]:
    """Return {pid: process record} for every msedgewview2.exe process."""
    out = _run_powershell(_WEBVIEW2_ENUM_SCRIPT)
    records: dict[int, dict[str, Any]] = {}
    for item in json.loads(out or "[]"):
        pid = int(item["pid"])
        command_line = item.get("commandLine") or ""
        records[pid] = {
            "pid": pid,
            "ppid": int(item["ppid"]) if item.get("ppid") is not None else None,
            "type": parse_process_type(command_line),
            "peakWorkingSet": item.get("peakWorkingSet"),
            "workingSet": item.get("workingSet"),
            "privateMemorySize": item.get("privateMemorySize"),
            "commandLine": command_line,
        }
    return records


def webview2_process_record(pid: int) -> dict[str, Any] | None:
    """Return the process record for pid, or None if the process is gone."""
    out = _run_powershell(_WEBVIEW2_PID_SCRIPT.replace("{pid}", str(pid)))
    text = (out or "").strip()
    if not text or text == "null":
        return None
    item = json.loads(text)
    command_line = item.get("commandLine") or ""
    return {
        "pid": int(item["pid"]),
        "ppid": int(item["ppid"]) if item.get("ppid") is not None else None,
        "type": parse_process_type(command_line),
        "peakWorkingSet": item.get("peakWorkingSet"),
        "workingSet": item.get("workingSet"),
        "privateMemorySize": item.get("privateMemorySize"),
        "commandLine": command_line,
    }


def parse_process_type(command_line: str) -> str:
    """Return the WebView2 process type encoded in a command line."""
    for token in command_line.split():
        if token.startswith("--type="):
            value = token.split("=", 1)[1]
            return {
                "renderer": "renderer",
                "gpu-process": "gpu-process",
                "utility": "utility",
                "crashpad-handler": "crashpad",
            }.get(value, "other")
    return "browser"


def attribute_processes(
    processes: list[dict[str, Any]], udf_dir: str, host_pid: int
) -> tuple[list[dict[str, Any]], str]:
    """Return the run's process records and the attribution signal."""
    matching = [p for p in processes if udf_dir in (p.get("commandLine") or "")]
    if matching:
        matched_pids = {p["pid"] for p in matching}
        by_pid = {p["pid"]: p for p in processes}

        def reaches_matched(pid: int) -> bool:
            seen: set[int] = set()
            current: int | None = pid
            while current is not None and current not in seen:
                seen.add(current)
                if current in matched_pids:
                    return True
                proc = by_pid.get(current)
                if proc is None:
                    return False
                current = proc.get("ppid")
            return False

        records = [p for p in processes if p in matching or reaches_matched(p["pid"])]
        return records, "user-data-dir"
    by_pid = {p["pid"]: p for p in processes}

    def reaches_host(pid: int) -> bool:
        seen: set[int] = set()
        current: int | None = pid
        while current is not None and current not in seen:
            seen.add(current)
            if current == host_pid:
                return True
            proc = by_pid.get(current)
            if proc is None:
                return False
            current = proc.get("ppid")
        return False

    if processes and all(reaches_host(p["pid"]) for p in processes):
        return processes, "parent-pid"
    return [], "ambiguous"


def run_webview2_once(
    case: str, build: str, repeat: int, out_dir: Path, timeout: float
) -> dict[str, Any]:
    """Run one WebView2 measurement in a fresh process."""
    dist = out_dir / f"dist-{build}"
    fixtures = out_dir / "fixtures"
    server = StaticServer(dist, fixtures, WORKER_SHIM, host="127.0.0.1")
    run_id = f"{case}-{build}-r{repeat}"
    runs_dir = out_dir / "runs"
    runs_dir.mkdir(parents=True, exist_ok=True)
    stub_path = runs_dir / f"{run_id}.webview2.stub.mjs"
    result_path = runs_dir / f"{run_id}.webview2-result.json"
    log_path = runs_dir / f"{run_id}.webview2.log"
    result_path.unlink(missing_ok=True)
    stub_path.write_text(render_stub(case), encoding="utf-8")
    indicator, expected_loaded, require_worker, expected_worker_pages = expected_for(case)
    binary = build_webview2_harness(out_dir)
    before = set(webview2_process_table())
    udf_dir = out_dir / "udf" / run_id
    if udf_dir.exists():
        shutil.rmtree(udf_dir)
    udf_dir.mkdir(parents=True, exist_ok=True)
    proc = None
    try:
        cmd = [
            str(binary),
            f"http://127.0.0.1:{server.port}/",
            str(stub_path),
            str(result_path),
            str(timeout),
            "1280",
            "820",
            indicator,
            str(expected_loaded),
            "1" if require_worker else "0",
            str(QUIET_MS),
            str(expected_worker_pages),
            str(udf_dir),
        ]
        with log_path.open("wb") as log:
            proc = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT)
            deadline = time.time() + timeout + 15
            while time.time() < deadline and not result_path.exists() and proc.poll() is None:
                time.sleep(0.05)
            if not result_path.exists():
                raise RuntimeError(f"no result for {run_id}; see {log_path}")
            js = json.loads(result_path.read_text(encoding="utf-8"))
        processes = webview2_process_table()
        run_processes = [rec for pid, rec in processes.items() if pid not in before]
        records, attribution = attribute_processes(run_processes, str(udf_dir), proc.pid)
        host_rec = webview2_process_record(proc.pid)
        host_peak = (host_rec or {}).get("peakWorkingSet") or 0
        result = {
            "runId": run_id,
            "case": case,
            "mode": "webview2",
            "build": build,
            "repeat": repeat,
            "expected": {
                "indicator": indicator,
                "loaded": expected_loaded,
                "requireWorker": require_worker,
                "workerPages": expected_worker_pages,
            },
            "js": js,
            "measure": {
                "metric": "PeakWorkingSet64 (peak working set)",
                "userDataDir": str(udf_dir),
                "attribution": attribution,
                "webview2": records,
                "host": {"pid": proc.pid, "peakWorkingSet": host_peak},
            },
            "server": {
                "fixtureRequests": [r for r in server.requests if r["kind"] == "fixture"],
                "mismatches": server.mismatches,
            },
        }
        result["validationErrors"] = validate_result(result)
        return result
    finally:
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
        server.close()
