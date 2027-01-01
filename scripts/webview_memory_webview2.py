#!/usr/bin/env python3
"""Windows WebView2 host driver for the Phase 3 webview memory measurement.

Mirrors the WKWebView driver: launches the single-file WinForms/WebView2 host exe
with a 12-arg CLI contract (the 12th arg is the per-run user-data folder), then
reads msedgewebview2.exe process peaks via a PowerShell helper.
"""

from __future__ import annotations

import base64
import json
import os
import platform
import re
import shutil
import signal
import subprocess
import time
from pathlib import Path
from typing import Any

from webview_memory import (
    WORKER_SHIM,
    StaticServer,
    expected_for,
    render_stub,
)
from webview_memory_run import build_run_result, stop_process

SCRIPTS = Path(__file__).resolve().parent
HARNESS_DIR = SCRIPTS / "webview_memory_webview2_harness"
CSPROJ = HARNESS_DIR / "webview-memory-webview2.csproj"
HARNESS_SOURCES = (CSPROJ, HARNESS_DIR / "Program.cs", HARNESS_DIR / "packages.lock.json")
WEBVIEW2_EXE_NAME = "webview2-harness.exe"
QUIET_MS = 1000
POWERSHELL_TIMEOUT_S = 30
PUBLISH_TIMEOUT_S = 600

_PROCESS_SCRIPT = r"""
$ErrorActionPreference = 'Stop'
$out = @()
try {
    foreach ($c in @(Get-CimInstance Win32_Process -Filter "{filter}")) {
        $p = Get-Process -Id $c.ProcessId -ErrorAction SilentlyContinue
        if (-not $p) { continue }
        $out += [pscustomobject]@{
            pid = [int]$c.ProcessId
            ppid = [int]$c.ParentProcessId
            peakWorkingSet = $p.PeakWorkingSet64
            workingSet = $p.WorkingSet64
            privateMemorySize = $p.PrivateMemorySize64
            commandLine = [string]$c.CommandLine
        }
    }
    Write-Output (ConvertTo-Json -Compress -InputObject $out)
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"""


def _current_rid() -> str:
    """Return the dotnet RID matching the current machine architecture."""
    machine = platform.machine().upper()
    if machine in ("ARM64", "ARM"):
        return "win-arm64"
    return "win-x64"


def build_webview2_harness(out_dir: Path) -> Path:
    """Publish the single-file host exe (cached per architecture by source mtimes)."""
    rid = _current_rid()
    publish_dir = out_dir / f"webview2-harness-{rid}"
    publish_dir.mkdir(parents=True, exist_ok=True)
    binary = publish_dir / WEBVIEW2_EXE_NAME
    staleness = max(source.stat().st_mtime for source in HARNESS_SOURCES)
    if not binary.exists() or binary.stat().st_mtime < staleness:
        command = ["dotnet", "publish", "-c", "Release", "-r", rid]
        command += [
            "-p:RestoreLockedMode=true",
            "-p:PublishSingleFile=true",
            "-o",
            str(publish_dir),
            str(CSPROJ),
        ]
        try:
            # Command is fixed dotnet args plus a fixed RID and repo paths; no shell.
            subprocess.run(  # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit
                command, check=True, timeout=PUBLISH_TIMEOUT_S
            )
        except (OSError, subprocess.SubprocessError) as exc:
            # Drop any partial exe so it is not reused, and stop: every run needs the host.
            binary.unlink(missing_ok=True)
            raise SystemExit(f"WebView2 harness build failed: {exc}") from exc
    return binary


def _powershell_encoded(script: str) -> str:
    """Base64-encode a PowerShell script as UTF-16LE for -EncodedCommand."""
    return base64.b64encode(script.encode("utf-16-le")).decode("ascii")


def _run_powershell(script: str) -> str:
    """Run a PowerShell script via -EncodedCommand and return stdout."""
    command = ["powershell", "-NoProfile", "-NonInteractive", "-EncodedCommand"]
    try:
        # Static encoded script only; callers pass fixed filters or an integer PID.
        # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit
        result = subprocess.run(
            [*command, _powershell_encoded(script)],
            capture_output=True,
            text=True,
            timeout=POWERSHELL_TIMEOUT_S,
        )
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError(f"process query timed out after {POWERSHELL_TIMEOUT_S} s") from exc
    if result.returncode != 0:
        # RuntimeError rejects this run only; the matrix continues.
        raise RuntimeError(f"process query failed: {result.stderr.strip()}")
    return result.stdout


def _process_records(wmi_filter: str) -> dict[int, dict[str, Any]]:
    """Return {pid: process record} for live processes matching a Win32_Process filter."""
    out = _run_powershell(_PROCESS_SCRIPT.replace("{filter}", wmi_filter))
    try:
        return {
            item["pid"]: {**item, "type": parse_process_type(item["commandLine"])}
            for item in json.loads(out)
        }
    except (ValueError, TypeError, KeyError) as exc:
        raise RuntimeError(f"process query returned unexpected output: {out[:200]!r}") from exc


def webview2_process_table() -> dict[int, dict[str, Any]]:
    """Return {pid: process record} for every msedgewebview2.exe process."""
    return _process_records("Name='msedgewebview2.exe'")


def webview2_process_record(pid: int) -> dict[str, Any] | None:
    """Return the process record for pid, or None if the process is gone."""
    return _process_records(f"ProcessId={pid}").get(pid)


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


def _descends_from(pid: int, ancestors: set[int], by_pid: dict[int, dict[str, Any]]) -> bool:
    """Return whether pid is, or has a parent chain reaching, one of ancestors."""
    seen: set[int] = set()
    current: int | None = pid
    while current is not None and current not in seen:
        if current in ancestors:
            return True
        seen.add(current)
        current = by_pid.get(current, {}).get("ppid")
    return False


def _uses_user_data_dir(command_line: str, udf_dir: str) -> bool:
    """Return whether --user-data-dir is udf_dir or a folder inside it."""
    path = re.escape(udf_dir)
    # Inside quotes a space is part of the path, so only an unquoted value ends at one.
    pattern = rf'--user-data-dir=(?:"{path}(?=[\\/"])|{path}(?=[\\/\s]|$))'
    return re.search(pattern, command_line, re.IGNORECASE) is not None


def attribute_processes(
    processes: list[dict[str, Any]], udf_dir: str, host_pid: int
) -> tuple[list[dict[str, Any]], str]:
    """Return the run's process records and the attribution signal."""
    by_pid = {p["pid"]: p for p in processes}
    matched = {
        p["pid"] for p in processes if _uses_user_data_dir(p.get("commandLine") or "", udf_dir)
    }
    if matched:
        records = [p for p in processes if _descends_from(p["pid"], matched, by_pid)]
        return records, "user-data-dir"
    if processes and all(_descends_from(p["pid"], {host_pid}, by_pid) for p in processes):
        return processes, "parent-pid"
    return [], "ambiguous"


def _stop_run_webview2_processes(udf_dir: Path, host_pid: int | None) -> None:
    """Terminate WebView2 child processes still attached to this run's user-data folder."""
    try:
        processes = list(webview2_process_table().values())
    except (OSError, RuntimeError):
        return
    records, attribution = attribute_processes(processes, str(udf_dir), host_pid or -1)
    if attribution not in ("user-data-dir", "parent-pid"):
        return
    for record in records:
        pid = record.get("pid")
        if isinstance(pid, int) and pid != host_pid:
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass


def run_webview2_once(
    case: str, build: str, repeat: int, out_dir: Path, runs_dir: Path, timeout: float
) -> dict[str, Any]:
    """Run one WebView2 measurement in a fresh process."""
    dist = out_dir / f"dist-{build}"
    fixtures = out_dir / "fixtures"
    run_id = f"{case}-{build}-r{repeat}"
    stub_path = runs_dir / f"{run_id}.webview2.stub.mjs"
    result_path = runs_dir / f"{run_id}.webview2-result.json"
    log_path = runs_dir / f"{run_id}.webview2.log"
    result_path.unlink(missing_ok=True)
    stub_path.write_text(render_stub(case), encoding="utf-8")
    indicator, expected_loaded, require_worker, expected_worker_pages = expected_for(case)
    binary = build_webview2_harness(out_dir)
    before = set(webview2_process_table())
    # Absolute, because WebView2 reports the absolute path in its command lines.
    udf_dir = Path(os.path.abspath(out_dir / "udf" / run_id))
    if udf_dir.exists():
        shutil.rmtree(udf_dir)
    udf_dir.mkdir(parents=True, exist_ok=True)
    server = StaticServer(dist, fixtures, WORKER_SHIM, host="127.0.0.1")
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
            # Fixed argv for the local harness exe; no shell and no untrusted input.
            proc = subprocess.Popen(  # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit
                cmd, stdout=log, stderr=subprocess.STDOUT
            )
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
        host_peak = (host_rec or {}).get("peakWorkingSet")
        measure = {
            "metric": "PeakWorkingSet64 (peak working set)",
            "runtimeVersion": js.pop("runtimeVersion", None),
            "userDataDir": str(udf_dir),
            "attribution": attribution,
            "webview2": records,
            "host": {"pid": proc.pid, "peakWorkingSet": host_peak},
        }
        return build_run_result("webview2", case, build, repeat, js, measure, server)
    finally:
        try:
            stop_process(proc)
        finally:
            try:
                _stop_run_webview2_processes(udf_dir, proc.pid if proc is not None else None)
            finally:
                server.close()
