#!/usr/bin/env python3
"""Build a narrowly scoped, real-execution guest checkpoint trace.

The Canary evidence must come from a build of the instrumented C++ checkout.
Compare the stable synthetic fixture's entry PC and post-li42 GPR3 only. The
Canary function-return PC and Rust two-instruction quantum PC are NOT the same
checkpoint, so neither is silently treated as equal.
"""
import argparse
import json
from pathlib import Path
import re
import sys

MARKER = re.compile(r"XENIA_GUEST_RETURN entry_pc=([0-9a-fA-F]{8}) gpr3=([0-9a-fA-F]{16}) thread=(\d+)")
FIXTURE = "synthetic-ppc-li42-nop-return-v1"

def extract(log, rust, revision):
    if rust.get("schema") != "xenia.kernel.trace.v1" or rust.get("fixture") != FIXTURE:
        raise ValueError("unexpected Rust trace schema or fixture")
    events = rust.get("events")
    if not isinstance(events, list) or len(events) < 2:
        raise ValueError("missing Rust loader/CPU events")
    loader, cpu = events[:2]
    if (loader.get("domain"), cpu.get("domain")) != ("loader", "cpu"):
        raise ValueError("unexpected Rust events")
    entry = loader["state"]["entry_point"]
    if cpu["state"]["executed"] != 2 or cpu["state"]["pc"] != entry + 8:
        raise ValueError("Rust trace is not the two-instruction checkpoint")
    # The only supported diagnostic fixture has precisely one known PPC body.
    if cpu["state"]["gpr3"] != 42:
        raise ValueError("unexpected diagnostic fixture GPR3")
    matches = [(int(a, 16), int(b, 16), int(t)) for a, b, t in MARKER.findall(log)]
    matching = [(a, b, t) for a, b, t in matches if a == entry]
    if not matching:
        raise ValueError("no real Canary guest-function return for expected entry PC")
    # Reject ambiguous captures rather than picking an arbitrary launch/thread.
    if len(matching) != 1:
        raise ValueError("ambiguous Canary guest-function return checkpoints")
    canary_entry, canary_gpr3, thread = matching[0]
    return {
        "schema": "xenia.kernel.trace.v1",
        "fixture": FIXTURE,
        "revision": revision,
        "events": [{"domain": "cpu", "event": "synthetic_body_gpr3",
                    "state": {"entry_pc": canary_entry, "gpr3": canary_gpr3}}],
        "capture": {"kind": "instrumented_canary_ppc_cpu_harness_return", "guest_thread": thread},
    }, {
        "schema": "xenia.kernel.trace.v1",
        "fixture": FIXTURE,
        "revision": rust["revision"],
        "events": [{"domain": "cpu", "event": "synthetic_body_gpr3",
                    "state": {"entry_pc": entry, "gpr3": cpu["state"]["gpr3"]}}],
        "capture": {"kind": "rust_two_instruction_quantum"},
    }

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--canary-log", type=Path, required=True)
    p.add_argument("--probe-report", type=Path)
    p.add_argument("--rust-trace", type=Path, required=True)
    p.add_argument("--canary-revision", required=True)
    p.add_argument("--canary-out", type=Path, required=True)
    p.add_argument("--rust-out", type=Path, required=True)
    args = p.parse_args()
    try:
        if args.probe_report is not None:
            report = json.loads(args.probe_report.read_text(encoding="utf-8"))
            if (report.get("probe_mode") != "cpu-test"
                    or report.get("status") != "exited_zero"
                    or report.get("exit_code") != 0
                    or not report.get("actual_canary_executable_invoked")):
                raise ValueError("Canary CPU harness did not complete successfully")
        canary, rust = extract(args.canary_log.read_text(encoding="utf-8", errors="replace"),
                               json.loads(args.rust_trace.read_text(encoding="utf-8")),
                               args.canary_revision)
        args.canary_out.write_text(json.dumps(canary, indent=2)+"\n", encoding="utf-8")
        args.rust_out.write_text(json.dumps(rust, indent=2)+"\n", encoding="utf-8")
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"Canary guest checkpoint unavailable: {exc}", file=sys.stderr)
        return 2
    print("Captured one real Canary guest checkpoint and one Rust checkpoint")
    return 0

if __name__ == "__main__":
    sys.exit(main())
