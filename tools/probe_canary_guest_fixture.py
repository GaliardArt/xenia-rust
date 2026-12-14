#!/usr/bin/env python3
"""Probe a synthetic XEX on the *actual* Canary app, without guessing success.

The C++ emulator may reject this unsigned, synthetic fixture. Captures and
classifies the process result, but NEVER fabricates a guest-state trace.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--executable", type=Path, required=True)
    p.add_argument("--fixture", type=Path, required=True)
    p.add_argument("--report", type=Path, required=True)
    p.add_argument("--timeout", type=int, default=12)
    p.add_argument("--mode", choices=("app", "cpu-test", "xex-loader"), default="app")
    args = p.parse_args()
    fixture = args.fixture.resolve()
    executable = args.executable.resolve()
    payload = fixture.read_bytes()
    env = os.environ.copy()
    env["APPIMAGE_EXTRACT_AND_RUN"] = "1"
    log_path = args.report.resolve().with_suffix(".canary.log")
    if log_path.exists():
        log_path.unlink()  # No stale evidence from a previous test.
    if args.mode == "xex-loader":
        cmd = [
            str(executable),
            "--xex_probe_path=" + str(fixture),
            "--log_level=2",
            "--log_file=" + str(log_path),
        ]
    elif args.mode == "cpu-test":
        cmd = [
            str(executable),
            "--test_name=instr_synthetic_canary",
            "--log_level=2",
            "--log_file=" + str(log_path),
        ]
    else:
        cmd = [
            str(executable),
            "--target=" + str(fixture),
            "--gpu=null",
            "--discord=false",
            "--apu=nop",
            "--hid=nop",
            "--log_level=2",
            "--log_file=" + str(log_path),
        ]
    out = {
        "kind": "canary_synthetic_guest_fixture_probe",
        "fixture_id": "synthetic-ppc-li42-nop-return-v1",
        "sha256": hashlib.sha256(payload).hexdigest(),
        "actual_canary_executable_invoked": True,
        "canary_guest_state_trace_captured": False,
        "fixture_was_accepted": None,
        "probe_mode": args.mode,
        "direct_xex_loader_exercised": args.mode == "app",
        "command_options": [a.split("=")[0] for a in cmd[1:]],
    }
    try:
        result = subprocess.run(
            cmd, capture_output=True, timeout=args.timeout, env=env,
            text=True, errors="replace", check=False,
        )
        out["exit_code"] = result.returncode
        out["status"] = "exited_zero" if result.returncode == 0 else "exited_nonzero"
        out["stdout_tail"] = result.stdout[-10000:]
        out["stderr_tail"] = result.stderr[-10000:]
    except subprocess.TimeoutExpired as exc:
        out["status"] = "timed_out"
        def partial_text(value):
            if isinstance(value, bytes):
                return value[-10000:].decode(errors="replace")
            return (value or "")[-10000:]
        out["stdout_tail"] = partial_text(exc.stdout)
        out["stderr_tail"] = partial_text(exc.stderr)
    except OSError as exc:
        out["status"] = "launch_error"
        out["error"] = str(exc)
    if args.mode in ("cpu-test", "xex-loader"):
        # The genuine Canary harness prints its checkpoint to stdout. Preserve the
        # raw subprocess bytes as evidence; do not synthesize an event.
        # The harness may also write ordinary diagnostics into the log file.
        with log_path.open("a", encoding="utf-8") as raw:
            raw.write("\n" + out.get("stdout_tail", "") +
                      "\n" + out.get("stderr_tail", ""))
    if log_path.is_file():
        # Prevent an infinite guest loop from exhausting CI artifact space.
        with log_path.open("rb") as fp:
            fp.seek(0, os.SEEK_END)
            size = fp.tell()
            fp.seek(0)
            head = fp.read(30000)
            fp.seek(max(len(head), size - 90000))
            tail = fp.read()
        log = (head + b"\\n...original log truncated...\\n" + tail).decode(
            "utf-8", errors="replace"
        )
        if size > 120000:
            log_path.write_text(log, encoding="utf-8")
        out["log_path"] = log_path.name
        out["log_size"] = size
        out["log_excerpt"] = log[-20000:]
        out["log_markers"] = [
            line[-500:] for line in log.splitlines()
            if any(word in line.lower() for word in
                   ("xex", "launch", "load", "failed", "error", "thread", "module"))
        ][-60:]
    args.report.write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")
    print("Canary synthetic fixture probe: " + out["status"])
    print("Canary guest log markers: " + json.dumps(out.get("log_markers", []))[-4500:])
    print("Canary stdout tail: " + out.get("stdout_tail", "")[-3500:])
    print("Canary stderr tail: " + out.get("stderr_tail", "")[-3500:])
    print("Canary log excerpt: " + out.get("log_excerpt", "")[-6000:])
    # This is an evidence-gathering job. A timeout does not prove acceptance,
    # and a zero exit does not prove executed guest PPC instructions.
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
