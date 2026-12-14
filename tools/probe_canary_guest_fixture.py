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
    args = p.parse_args()
    fixture = args.fixture.resolve()
    executable = args.executable.resolve()
    payload = fixture.read_bytes()
    env = os.environ.copy()
    env["APPIMAGE_EXTRACT_AND_RUN"] = "1"
    cmd = [
        str(executable),
        "--target=" + str(fixture),
        "--gpu=null",
        "--apu=null",
        "--hid=nop",
    ]
    out = {
        "kind": "canary_synthetic_guest_fixture_probe",
        "fixture_id": "synthetic-ppc-li42-nop-loop-v1",
        "sha256": hashlib.sha256(payload).hexdigest(),
        "actual_canary_executable_invoked": True,
        "canary_guest_state_trace_captured": False,
        "fixture_was_accepted": None,
        "command_options": ["--target", "--gpu=null", "--apu=null", "--hid=nop"],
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
        out["stdout_tail"] = (exc.stdout or b"")[-10000:].decode(errors="replace")
        out["stderr_tail"] = (exc.stderr or b"")[-10000:].decode(errors="replace")
    except OSError as exc:
        out["status"] = "launch_error"
        out["error"] = str(exc)
    args.report.write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")
    print("Canary synthetic fixture probe: " + out["status"])
    # This is an evidence-gathering job. A timeout does not prove acceptance,
    # and a zero exit does not prove executed guest PPC instructions.
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
