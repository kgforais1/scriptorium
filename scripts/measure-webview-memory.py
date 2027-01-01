#!/usr/bin/env python3
"""Measure oversized page decode memory in system webviews (Phase 3).

Commands:
  python3 scripts/measure-webview-memory.py prepare
      Build the capped and baseline frontends and generate fixtures under tmp/phase3-measure/.
  python3 scripts/measure-webview-memory.py wkwebview [--repeats 3]
      Run the fresh-process WKWebView matrix on macOS.
  python3 scripts/measure-webview-memory.py webkitgtk [--repeats 1]
      Run the WebKitGTK matrix in the Ubuntu/Xvfb Docker container.
  python3 scripts/measure-webview-memory.py webview2 [--repeats 3]
      Run the fresh-process WebView2 matrix on Windows.

Options shared by the run commands: --cases (comma separated, default all),
--builds (comma separated capped,baseline), --out (default tmp/phase3-measure),
--timeout (seconds per run). Generated fixtures and run artifacts stay under the
gitignored --out directory.
"""

from __future__ import annotations

import argparse
import contextlib
import ctypes
import io
import json
import math
import os
import shutil
import socket
import stat
import subprocess
import tarfile
import time
from pathlib import Path
from typing import Any

from webview_memory import (
    DEFAULT_OUT,
    ROOT,
    WORKER_SHIM,
    StaticServer,
    case_names,
    expected_for,
    generate_fixtures,
    render_stub,
    validate_result,
)
from webview_memory_run import build_run_result, stop_process
from webview_memory_webview2 import run_webview2_once

SCRIPTS = Path(__file__).resolve().parent
WK_SWIFT = SCRIPTS / "webview_memory_wk_harness.swift"
GTK_HARNESS = SCRIPTS / "webview_memory_webkitgtk_harness.py"
GTK_DOCKERFILE = SCRIPTS / "webview_memory_webkitgtk.Dockerfile"
GTK_IMAGE = "scriptorium-webview-memory-webkitgtk"

RUSAGE_NAMES = [
    "user_time",
    "system_time",
    "pkg_idle_wkups",
    "interrupt_wkups",
    "pageins",
    "wired_size",
    "resident_size",
    "phys_footprint",
    "proc_start_abstime",
    "proc_exit_abstime",
    "child_user_time",
    "child_system_time",
    "child_pkg_idle_wkups",
    "child_interrupt_wkups",
    "child_pageins",
    "child_elapsed_abstime",
    "diskio_bytesread",
    "diskio_byteswritten",
    "cpu_time_qos_default",
    "cpu_time_qos_maintenance",
    "cpu_time_qos_background",
    "cpu_time_qos_utility",
    "cpu_time_qos_legacy",
    "cpu_time_qos_user_initiated",
    "cpu_time_qos_user_interactive",
    "billed_system_time",
    "serviced_system_time",
    "logical_writes",
    "lifetime_max_phys_footprint",
    "instructions",
    "cycles",
    "billed_energy",
    "serviced_energy",
    "interval_max_phys_footprint",
    "runnable_time",
    "flags",
    "user_ptime",
    "system_ptime",
    "pinstructions",
    "pcycles",
    "energy_nj",
    "penergy_nj",
    "secure_time_in_system",
    "secure_ptime_in_system",
    "neural_footprint",
    "lifetime_max_neural_footprint",
    "interval_max_neural_footprint",
    "conclave_footprint",
    "page_wait_time_mach",
    "page_cache_hits",
]


class RusageInfo(ctypes.Structure):
    """macOS rusage_info_v6 layout used by proc_pid_rusage."""

    _fields_ = (
        [("ri_uuid", ctypes.c_ubyte * 16)]
        + [("ri_" + name, ctypes.c_uint64) for name in RUSAGE_NAMES]
        + [("reserved", ctypes.c_uint64 * 6)]
    )


def _load_libproc() -> Any:
    try:
        library = ctypes.CDLL("/usr/lib/libproc.dylib")
        library.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
        library.proc_pid_rusage.restype = ctypes.c_int
        return library
    except OSError:
        return None


LIBPROC = _load_libproc()


def rusage_info(pid: int) -> dict[str, int] | None:
    """Return exact physical-footprint counters for a macOS process."""
    if LIBPROC is None:
        return None
    buffer = RusageInfo()
    if LIBPROC.proc_pid_rusage(pid, 6, ctypes.byref(buffer)) != 0:
        return None
    return {
        "physFootprint": int(buffer.ri_phys_footprint),
        "lifetimeMax": int(buffer.ri_lifetime_max_phys_footprint),
        "intervalMax": int(buffer.ri_interval_max_phys_footprint),
        "residentSize": int(buffer.ri_resident_size),
    }


def process_table() -> dict[int, str]:
    """Return pid -> command path for all visible processes."""
    out = subprocess.run(
        ["ps", "-axo", "pid=,comm="], capture_output=True, text=True, check=True
    ).stdout
    table: dict[int, str] = {}
    for line in out.splitlines():
        parts = line.strip().split(None, 1)
        if len(parts) == 2 and parts[0].isdigit():
            table[int(parts[0])] = parts[1]
    return table


def new_webkit_processes(
    before: dict[int, str],
) -> tuple[dict[int, str], dict[int, str], dict[int, str]]:
    """Return WebContent, GPU, and Networking processes spawned since before."""
    after = process_table()
    new = {pid: comm for pid, comm in after.items() if pid not in before}
    web = {pid: comm for pid, comm in new.items() if "com.apple.WebKit.WebContent" in comm}
    gpu = {pid: comm for pid, comm in new.items() if "com.apple.WebKit.GPU" in comm}
    net = {pid: comm for pid, comm in new.items() if "com.apple.WebKit.Networking" in comm}
    return web, gpu, net


def parse_size_number(text: str, unit: str) -> int:
    """Convert vmmap's human size to bytes."""
    multiplier = {"": 1, "B": 1, "K": 1024, "M": 1024**2, "G": 1024**3}.get(unit, 1)
    return int(float(text) * multiplier)


def vmmap_peak(pid: int) -> int | None:
    """Return vmmap's rounded Physical footprint (peak) in bytes, if readable."""
    result = subprocess.run(["vmmap", "-summary", str(pid)], capture_output=True, text=True)
    import re

    match = re.search(
        r"Physical footprint \(peak\):\s+([\d.]+)([BKMG]?)", result.stdout + result.stderr
    )
    return parse_size_number(match.group(1), match.group(2)) if match else None


def selected_cases(value: str) -> list[str]:
    """Resolve --cases (comma separated case names or 'all')."""
    if value == "all":
        return case_names()
    names = [item.strip() for item in value.split(",") if item.strip()]
    if not names:
        raise SystemExit("--cases must list at least one case")
    unknown = [name for name in names if name not in case_names()]
    if unknown:
        raise SystemExit(f"unknown case(s): {', '.join(unknown)}")
    if len(set(names)) != len(names):
        raise SystemExit("--cases must not contain duplicates")
    return names


def selected_builds(value: str) -> list[str]:
    """Resolve --builds (comma separated capped/baseline)."""
    names = [item.strip() for item in value.split(",") if item.strip()]
    if any(name not in ("capped", "baseline") for name in names) or not names:
        raise SystemExit(f"--builds must list capped and/or baseline, got {value!r}")
    if len(set(names)) != len(names):
        raise SystemExit("--builds must not contain duplicates")
    return names


def positive_timeout(value: str) -> float:
    """Parse --timeout and require a positive finite number of seconds."""
    try:
        timeout = float(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("timeout must be a number") from exc
    if not math.isfinite(timeout) or timeout <= 0:
        raise argparse.ArgumentTypeError("timeout must be positive")
    return timeout


def positive_repeats(value: str) -> int:
    """Parse --repeats and require a positive integer."""
    try:
        repeats = int(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("repeats must be an integer") from exc
    if repeats < 1:
        raise argparse.ArgumentTypeError("repeats must be positive")
    return repeats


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
def output_lock(out_dir: Path) -> Any:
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


def run_build(cwd: Path) -> None:
    """Build the production frontend in cwd using the repo's installed node_modules."""
    node = shutil.which("node")
    if node is None:
        raise SystemExit("node is required to build the frontend")
    subprocess.run([node, "scripts/build-skin-css.mjs"], cwd=cwd, check=True)
    vite = ROOT / "node_modules" / "vite" / "bin" / "vite.js"
    subprocess.run([node, str(vite), "build"], cwd=cwd, check=True)


def extract_ref(ref: str, target: Path) -> None:
    """Extract a git ref into target (replacing any old tree)."""
    if target.exists():
        shutil.rmtree(target)
    target.mkdir(parents=True)
    archive = subprocess.run(
        ["git", "archive", ref], cwd=ROOT, capture_output=True, check=True
    ).stdout
    with tarfile.open(fileobj=io.BytesIO(archive)) as bundle:
        bundle.extractall(target)


def _is_windows() -> bool:
    """Return whether the host is Windows."""
    return os.name == "nt"


def _is_windows_reparse_dir(path: Path) -> bool:
    """Return whether path is a Windows directory link or junction."""
    try:
        info = os.lstat(path)
    except OSError:
        return False
    attributes = getattr(info, "st_file_attributes", 0)
    reparse = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)
    return bool(attributes & reparse)


def link_node_modules(src: Path) -> None:
    """Expose the repo's installed node_modules in an extracted tree."""
    target = ROOT / "node_modules"
    link = src / "node_modules"
    if link.is_symlink() or link.is_file():
        link.unlink()
    elif link.exists():
        if _is_windows() and _is_windows_reparse_dir(link):
            link.rmdir()
        else:
            shutil.rmtree(link)
    if _is_windows():
        command = f'cmd /c mklink /J "{link}" "{target}"'
        subprocess.run(command, check=True, capture_output=True, text=True)
    else:
        link.symlink_to(target, target_is_directory=True)


def prepare(args: argparse.Namespace) -> None:
    """Generate fixtures and build both frontends under out_dir."""
    out_dir = Path(args.out)
    generate_fixtures(out_dir)
    run_build(ROOT)
    shutil.copytree(ROOT / "dist", out_dir / "dist-capped", dirs_exist_ok=True)
    baseline_src = out_dir / "baseline-src"
    extract_ref(args.baseline_ref, baseline_src)
    link_node_modules(baseline_src)
    run_build(baseline_src)
    shutil.copytree(baseline_src / "dist", out_dir / "dist-baseline", dirs_exist_ok=True)
    print(f"prepared fixtures and frontends in {out_dir}")


def compile_wk_harness(out_dir: Path) -> Path:
    """Compile the Swift WKWebView harness into out_dir if stale or missing."""
    binary = out_dir / "wk-harness-bin"
    if not binary.exists() or binary.stat().st_mtime < WK_SWIFT.stat().st_mtime:
        swiftc = shutil.which("swiftc")
        if swiftc is None:
            raise SystemExit("swiftc is required (install Xcode command line tools)")
        subprocess.run(
            [
                swiftc,
                "-O",
                "-framework",
                "AppKit",
                "-framework",
                "WebKit",
                str(WK_SWIFT),
                "-o",
                str(binary),
            ],
            check=True,
        )
    return binary.resolve()


def run_wk_once(
    case: str, build: str, repeat: int, out_dir: Path, timeout: float
) -> dict[str, Any]:
    """Run one WKWebView measurement in a fresh process."""
    dist = out_dir / f"dist-{build}"
    fixtures = out_dir / "fixtures"
    server = StaticServer(dist, fixtures, WORKER_SHIM, host="127.0.0.1")
    run_id = f"{case}-{build}-r{repeat}"
    runs_dir = out_dir / "runs"
    runs_dir.mkdir(parents=True, exist_ok=True)
    stub_path = runs_dir / f"{run_id}.stub.mjs"
    result_path = runs_dir / f"{run_id}.result.json"
    log_path = runs_dir / f"{run_id}.log"
    result_path.unlink(missing_ok=True)
    stub_path.write_text(render_stub(case), encoding="utf-8")
    indicator, expected_loaded, require_worker, expected_worker_pages = expected_for(case)
    binary = compile_wk_harness(out_dir)
    before = process_table()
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
            "1000",
            str(expected_worker_pages),
        ]
        with log_path.open("wb") as log:
            proc = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT)
            deadline = time.time() + timeout + 15
            observed_web: dict[int, str] = {}
            next_sample = 0.0
            while time.time() < deadline and not result_path.exists() and proc.poll() is None:
                if time.time() >= next_sample:
                    observed_web.update(new_webkit_processes(before)[0])
                    next_sample = time.time() + 0.1
                time.sleep(0.05)
            if not result_path.exists():
                raise RuntimeError(f"no result for {run_id}; see {log_path}")
            observed_web.update(new_webkit_processes(before)[0])
            js = json.loads(result_path.read_text(encoding="utf-8"))
            time.sleep(0.2)
            web, gpu, net = new_webkit_processes(before)
            observed_web.update(web)
            web_measures = []
            for pid, comm in web.items():
                if pid == proc.pid:
                    continue
                item: dict[str, Any] = {"pid": pid, "comm": comm, "vmmapPeak": vmmap_peak(pid)}
                info = rusage_info(pid)
                if info:
                    item.update(info)
                web_measures.append(item)
            measure = {
                "webContent": web_measures,
                "webContentObserved": sorted(observed_web),
                "gpu": [{"pid": p, "vmmapPeak": vmmap_peak(p)} for p in gpu],
                "networking": [{"pid": p, "vmmapPeak": vmmap_peak(p)} for p in net],
                "app": {"pid": proc.pid, "rusage": rusage_info(proc.pid)},
            }
            return build_run_result("wkwebview", case, build, repeat, js, measure, server)
    finally:
        stop_process(proc)
        server.close()


def _ordered_builds(repeat: int, builds: list[str]) -> list[str]:
    order = ("capped", "baseline") if repeat % 2 == 1 else ("baseline", "capped")
    return [item for item in order if item in builds]


def _matrix_jobs(cases: list[str], builds: list[str], repeats: int) -> list[tuple[str, int, str]]:
    return [
        (case, repeat, build)
        for case in cases
        for repeat in range(1, repeats + 1)
        for build in _ordered_builds(repeat, builds)
    ]


def _reset_aggregate(path: Path) -> Path:
    """Remove an earlier matrix's results so an interrupted run cannot look current."""
    path.unlink(missing_ok=True)
    return path


def _wk_peak_label(result: dict[str, Any]) -> str:
    peaks = result["measure"]["webContent"]
    if len(peaks) != 1:
        return f"  unavailable WebContent peak (processes={len(peaks)})"
    peak = peaks[0].get("lifetimeMax")
    if not isinstance(peak, int) or peak <= 0:
        return "  unavailable WebContent peak"
    return f"  peak={peak / 1024**2:.1f} MiB"


def _run_wk_jobs(
    jobs: list[tuple[str, int, str]], out_dir: Path, timeout: float, results: list[dict[str, Any]]
) -> int:
    invalid = 0
    for case, repeat, build in jobs:
        print(f"RUN {case} {build} r{repeat}", flush=True)
        try:
            result = run_wk_once(case, build, repeat, out_dir, timeout)
        except RuntimeError as exc:
            invalid += 1
            print(f"  INVALID: {exc}", flush=True)
            continue
        write_json(out_dir / "runs" / f"{result['runId']}.full.json", result)
        errors = result.get("validationErrors") or []
        if errors:
            invalid += 1
            print(f"  INVALID: {'; '.join(errors)}", flush=True)
            continue
        results.append(result)
        print(_wk_peak_label(result), flush=True)
    return invalid


def run_wkwebview(args: argparse.Namespace) -> None:
    """Run the WKWebView case matrix."""
    out_dir = Path(args.out)
    results: list[dict[str, Any]] = []
    jobs = _matrix_jobs(selected_cases(args.cases), selected_builds(args.builds), args.repeats)
    with output_lock(out_dir):
        aggregate = _reset_aggregate(out_dir / "runs-wkwebview-all.json")
        invalid = _run_wk_jobs(jobs, out_dir, args.timeout, results)
        if invalid:
            raise SystemExit(f"{invalid} invalid WKWebView run(s) rejected; aggregate not written")
        write_json(aggregate, results)
        print(f"wrote {len(results)} valid runs to {aggregate}")


def _webview2_peak_label(result: dict[str, Any]) -> str:
    """Return one-line peak summary for a valid WebView2 result."""
    processes = result["measure"]["webview2"]
    peaks = [
        process["peakWorkingSet"]
        for process in processes
        if process.get("type") == "renderer"
        and type(process.get("peakWorkingSet")) is int
        and process["peakWorkingSet"] > 0
    ]
    if not peaks:
        return "  unavailable WebView2 renderer peak"
    return f"  peak={max(peaks) / 1024**2:.1f} MiB"


def _run_webview2_jobs(
    jobs: list[tuple[str, int, str]], out_dir: Path, timeout: float, results: list[dict[str, Any]]
) -> int:
    invalid = 0
    for case, repeat, build in jobs:
        print(f"RUN {case} {build} r{repeat}", flush=True)
        record = out_dir / "runs" / f"{case}-{build}-r{repeat}.webview2-full.json"
        record.unlink(missing_ok=True)
        try:
            result = run_webview2_once(case, build, repeat, out_dir, timeout)
        except RuntimeError as exc:
            invalid += 1
            print(f"  INVALID: {exc}", flush=True)
            continue
        write_json(record, result)
        errors = result.get("validationErrors") or []
        if errors:
            invalid += 1
            print(f"  INVALID: {'; '.join(errors)}", flush=True)
            continue
        results.append(result)
        print(_webview2_peak_label(result), flush=True)
    return invalid


def _reset_webview2_runs(out_dir: Path) -> None:
    """Remove stale per-run WebView2 artifacts from an earlier matrix."""
    runs = out_dir / "runs"
    if not runs.is_dir():
        return
    for path in runs.glob("*.webview2*"):
        if path.is_file():
            path.unlink(missing_ok=True)


def run_webview2(args: argparse.Namespace) -> None:
    """Run the WebView2 case matrix."""
    out_dir = Path(args.out)
    results: list[dict[str, Any]] = []
    jobs = _matrix_jobs(selected_cases(args.cases), selected_builds(args.builds), args.repeats)
    with output_lock(out_dir):
        aggregate = _reset_aggregate(out_dir / "runs-webview2-all.json")
        _reset_webview2_runs(out_dir)
        invalid = _run_webview2_jobs(jobs, out_dir, args.timeout, results)
        if invalid:
            raise SystemExit(f"{invalid} invalid WebView2 run(s) rejected; aggregate not written")
        write_json(aggregate, results)
        print(f"wrote {len(results)} valid runs to {aggregate}")


def docker_image_ready() -> bool:
    """Return True if the WebKitGTK measurement image exists."""
    return (
        subprocess.run(
            ["docker", "image", "inspect", GTK_IMAGE],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        ).returncode
        == 0
    )


def ensure_docker_image() -> None:
    """Build the WebKitGTK container image if it is missing."""
    if shutil.which("docker") is None:
        raise SystemExit("docker is required for WebKitGTK measurements")
    if docker_image_ready():
        return
    subprocess.run(
        ["docker", "build", "-f", str(GTK_DOCKERFILE), "-t", GTK_IMAGE, str(SCRIPTS)],
        check=True,
    )


def inspect_webprocess(container: str) -> list[dict[str, str]]:
    """Read WebKitWebProcess memory fields from inside the container."""
    script = (
        "for p in /proc/[0-9]*; do pid=${p#/proc/}; "
        "name=$(sed -n 's/^Name:[[:space:]]*//p' \"$p/status\" 2>/dev/null); "
        'case "$name" in WebKitWeb*) echo ===PID=$pid; '
        "tr '\\0' ' ' < \"$p/cmdline\"; echo; "
        "grep -E '^(Name|VmPeak|VmHWM|VmRSS):' \"$p/status\";; esac; done"
    )
    out = subprocess.run(
        ["docker", "exec", container, "sh", "-c", script], capture_output=True, text=True
    ).stdout
    processes: list[dict[str, str]] = []
    current: dict[str, str] | None = None
    for line in out.splitlines():
        if line.startswith("===PID="):
            if current:
                processes.append(current)
            current = {"pid": line[len("===PID=") :], "cmdline": ""}
        elif current is not None and line.startswith(("Vm", "Name:")):
            key, _, value = line.partition(":")
            current[key.strip()] = value.strip()
        elif current is not None and not current["cmdline"]:
            current["cmdline"] = line.strip()
    if current:
        processes.append(current)
    return processes


def _gtk_shell_command(
    port: int,
    stub_name: str,
    result_name: str,
    timeout: float,
    indicator: str,
    expected_loaded: int,
    require_worker: bool,
    expected_worker_pages: int,
) -> str:
    return (
        "Xvfb :99 -screen 0 1280x900x24 -nolisten tcp -ac >/dev/null 2>&1 & "
        "sleep 0.5; exec env DISPLAY=:99 python3 /scripts/webview_memory_webkitgtk_harness.py "
        f"http://host.docker.internal:{port}/ /work/runs/{stub_name} "
        f"/work/runs/{result_name} {timeout} 1280 820 '{indicator}' "
        f"{expected_loaded} {'1' if require_worker else '0'} 1000 {expected_worker_pages}"
    )


def _wait_for_gtk_result(
    proc: subprocess.Popen[bytes], container: str, result_path: Path, timeout: float
) -> None:
    deadline = time.time() + timeout + 30
    seen_web = False
    next_check = time.time() + 2.0
    while time.time() < deadline:
        if result_path.exists() and result_path.stat().st_size > 0:
            return
        if proc.poll() is not None:
            break
        if time.time() >= next_check:
            next_check = time.time() + 2.0
            present = bool(inspect_webprocess(container))
            seen_web = seen_web or present
            if seen_web and not present:
                result_path.write_text(
                    json.dumps({"timeout": True, "webprocess_exited": True}),
                    encoding="utf-8",
                )
                return
        time.sleep(0.05)
    if not result_path.exists():
        raise RuntimeError(f"no WebKitGTK result for {result_path.name}")


def _gtk_bind_host() -> str:
    """Pick a host interface reachable by the Docker container, avoiding all-interfaces."""
    result = subprocess.run(
        [
            "docker",
            "network",
            "inspect",
            "bridge",
            "--format",
            "{{(index .IPAM.Config 0).Gateway}}",
        ],
        capture_output=True,
        text=True,
    )
    gateway = result.stdout.strip()
    if gateway:
        try:
            with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
                probe.bind((gateway, 0))
            return gateway
        except OSError:
            pass
    # Docker Desktop maps host.docker.internal to the host loopback.
    return "127.0.0.1"


def run_gtk_once(
    case: str, build: str, repeat: int, out_dir: Path, timeout: float
) -> dict[str, Any]:
    """Run one WebKitGTK measurement in a fresh Docker container."""
    server = StaticServer(
        out_dir / f"dist-{build}", out_dir / "fixtures", WORKER_SHIM, host=_gtk_bind_host()
    )
    run_id = f"{case}-{build}-r{repeat}"
    runs_dir = out_dir / "runs"
    runs_dir.mkdir(parents=True, exist_ok=True)
    stub_path = runs_dir / f"{run_id}.gtk.stub.mjs"
    result_path = runs_dir / f"{run_id}.gtk-result.json"
    log_path = runs_dir / f"{run_id}.gtk.log"
    result_path.unlink(missing_ok=True)
    stub_path.write_text(render_stub(case), encoding="utf-8")
    indicator, expected_loaded, require_worker, expected_worker_pages = expected_for(case)
    container = f"webview-memory-{run_id}".replace("_", "-")[:60]
    command = _gtk_shell_command(
        server.port,
        stub_path.name,
        result_path.name,
        timeout,
        indicator,
        expected_loaded,
        require_worker,
        expected_worker_pages,
    )
    cmd = [
        "docker",
        "run",
        "--rm",
        "--name",
        container,
        "--add-host=host.docker.internal:host-gateway",
        "--user",
        f"{os.getuid()}:{os.getgid()}",
        "-e",
        "HOME=/tmp",
        "-e",
        "LIBGL_ALWAYS_SOFTWARE=1",
        "-e",
        "WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1",
        "-v",
        f"{out_dir.resolve()}:/work:rw",
        "-v",
        f"{SCRIPTS}:/scripts:ro",
        GTK_IMAGE,
        "sh",
        "-c",
        command,
    ]
    proc = None
    try:
        with log_path.open("wb") as log:
            proc = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT)
            _wait_for_gtk_result(proc, container, result_path, timeout)
        js = json.loads(result_path.read_text(encoding="utf-8"))
        time.sleep(0.2)
        processes = inspect_webprocess(container)
        result = {
            "runId": run_id,
            "case": case,
            "mode": "webkitgtk",
            "build": build,
            "repeat": repeat,
            "expected": {
                "indicator": indicator,
                "loaded": expected_loaded,
                "requireWorker": require_worker,
                "workerPages": expected_worker_pages,
            },
            "js": js,
            "measure": {"metric": "VmHWM (peak RSS)", "webKitWebProcess": processes},
            "server": {
                "fixtureRequests": [r for r in server.requests if r["kind"] == "fixture"],
                "mismatches": server.mismatches,
            },
        }
        result["validationErrors"] = validate_result(result)
        return result
    finally:
        if proc is not None and proc.poll() is None:
            subprocess.run(
                ["docker", "rm", "-f", container],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        server.close()


def _run_gtk_jobs(
    jobs: list[tuple[str, int, str]], out_dir: Path, timeout: float, results: list[dict[str, Any]]
) -> int:
    invalid = 0
    for case, repeat, build in jobs:
        print(f"RUN {case} {build} r{repeat}", flush=True)
        try:
            result = run_gtk_once(case, build, repeat, out_dir, timeout)
        except RuntimeError as exc:
            invalid += 1
            print(f"  INVALID: {exc}", flush=True)
            continue
        write_json(out_dir / "runs" / f"{result['runId']}.gtk-full.json", result)
        errors = result.get("validationErrors") or []
        if errors:
            invalid += 1
            print(f"  INVALID: {'; '.join(errors)}", flush=True)
            continue
        results.append(result)
        procs = result["measure"]["webKitWebProcess"]
        print(f"  processes={len(procs)} timeout={result['js'].get('timeout')}", flush=True)
    return invalid


def run_webkitgtk(args: argparse.Namespace) -> None:
    """Run the WebKitGTK case matrix in Docker."""
    ensure_docker_image()
    out_dir = Path(args.out)
    results: list[dict[str, Any]] = []
    jobs = _matrix_jobs(selected_cases(args.cases), selected_builds(args.builds), args.repeats)
    with output_lock(out_dir):
        aggregate = _reset_aggregate(out_dir / "runs-webkitgtk-all.json")
        invalid = _run_gtk_jobs(jobs, out_dir, args.timeout, results)
        if invalid:
            raise SystemExit(f"{invalid} invalid WebKitGTK run(s) rejected; aggregate not written")
        write_json(aggregate, results)
        print(f"wrote {len(results)} valid runs to {aggregate}")


def build_parser() -> argparse.ArgumentParser:
    """Build the CLI parser."""
    parser = argparse.ArgumentParser(
        description="Measure oversized page decode memory in system webviews (Phase 3)."
    )
    out_help = f"artifact directory (default {DEFAULT_OUT})"
    parser.add_argument("--out", default=str(DEFAULT_OUT), help=out_help)
    sub = parser.add_subparsers(dest="command", required=True)
    prep = sub.add_parser("prepare", help="generate fixtures and build both frontends")
    prep.add_argument("--baseline-ref", default="167e454")
    prep.add_argument("--out", default=argparse.SUPPRESS, help=out_help)
    for name, help_text in (
        ("wkwebview", "run WKWebView measurements on macOS"),
        ("webkitgtk", "run WebKitGTK measurements in Docker"),
        ("webview2", "run WebView2 measurements on Windows"),
    ):
        child = sub.add_parser(name, help=help_text)
        child.add_argument("--out", default=argparse.SUPPRESS, help=out_help)
        child.add_argument("--cases", default="all")
        child.add_argument("--builds", default="capped,baseline")
        child.add_argument(
            "--repeats",
            type=positive_repeats,
            default=3 if name in ("wkwebview", "webview2") else 1,
        )
        child.add_argument("--timeout", type=positive_timeout, default=120.0)
    return parser


def main(argv: list[str] | None = None) -> None:
    """Parse arguments and run one command."""
    parser = build_parser()
    args = parser.parse_args(argv)
    handlers = {
        "prepare": prepare,
        "wkwebview": run_wkwebview,
        "webkitgtk": run_webkitgtk,
        "webview2": run_webview2,
    }
    handlers[args.command](args)


if __name__ == "__main__":
    main()
