#!/usr/bin/env python3
"""Compare actual Canary XexModule loader output with the Rust XEX fixture.

Real C++ loader checkpoint. This is *not* a Canary title boot, kernel
execution, or verification of imports/patching; synthetic fixture has none.
"""
import argparse
import json
from pathlib import Path
import re
import sys

MARKER = re.compile(
    r"XENIA_XEX_LOADED base=([0-9a-fA-F]{8}) "
    r"entry_pc=([0-9a-fA-F]{8}) op0=([0-9a-fA-F]{8}) "
    r"op1=([0-9a-fA-F]{8}) op2=([0-9a-fA-F]{8})"
)

def extract(canary_log, probe, rust, revision):
    if "BaseHeap::Protect failed due to zero size" in canary_log:
        raise ValueError("Canary tried to protect a zero-sized XEX page region")
    if (probe.get("probe_mode") != "xex-loader"
            or probe.get("status") != "exited_zero"
            or probe.get("exit_code") != 0
            or not probe.get("actual_canary_executable_invoked")):
        raise ValueError("Canary production XEX loader did not complete")
    matches = MARKER.findall(canary_log)
    if len(matches) != 1:
        raise ValueError("Expected exactly one real Canary XEX loader checkpoint")
    base, entry, *ops = [int(x, 16) for x in matches[0]]
    if rust.get("schema") != "xenia.kernel.trace.v1":
        raise ValueError("Wrong Rust trace schema")
    if rust.get("fixture") != "synthetic-ppc-li42-nop-return-v1":
        raise ValueError("Wrong Rust fixture")
    events = rust.get("events")
    if not isinstance(events, list) or len(events) != 2:
        raise ValueError("Expected two Rust runtime events")
    loader, cpu = events
    if loader.get("domain") != "loader" or cpu.get("domain") != "cpu":
        raise ValueError("Expected loader/CPU event order")
    rust_entry = loader.get("state", {}).get("entry_point")
    if not isinstance(rust_entry, int) or rust_entry != 0x82001000:
        raise ValueError("Rust entrypoint unexpected")
    if loader["state"].get("imports") != 0:
        raise ValueError("Fixture has unhandled imports")
    if (cpu.get("state", {}).get("gpr3") != 42 or
            cpu.get("state", {}).get("pc") != rust_entry + 8):
        raise ValueError("Rust guest PPC execution unexpected")
    canary = {
        "schema": rust["schema"], "fixture": rust["fixture"],
        "revision": revision,
        "events": [{"domain": "loader", "event": "xex_image_loaded",
                    "state": {"base": base, "entry": entry, "opcodes": ops}}],
    }
    expected = {
        "schema": rust["schema"], "fixture": rust["fixture"],
        "revision": rust.get("revision", "unknown"),
        "events": [{"domain": "loader", "event": "xex_image_loaded",
                    "state": {"base": 0x82000000,
                              "entry": rust_entry,
                              "opcodes": [0x3860002A, 0x60000000, 0x4E800020]}}],
    }
    return canary, expected

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--canary-log", type=Path, required=True)
    p.add_argument("--probe-report", type=Path, required=True)
    p.add_argument("--rust-trace", type=Path, required=True)
    p.add_argument("--canary-revision", required=True)
    p.add_argument("--canary-out", type=Path, required=True)
    p.add_argument("--rust-out", type=Path, required=True)
    args = p.parse_args()
    try:
        a, b = extract(
            args.canary_log.read_text(encoding="utf-8", errors="replace"),
            json.loads(args.probe_report.read_text(encoding="utf-8")),
            json.loads(args.rust_trace.read_text(encoding="utf-8")),
            args.canary_revision,
        )
        args.canary_out.write_text(json.dumps(a, indent=2) + "\n", encoding="utf-8")
        args.rust_out.write_text(json.dumps(b, indent=2) + "\n", encoding="utf-8")
        print("Recorded actual Canary XexModule image loading checkpoint")
    except (ValueError, OSError, KeyError, TypeError) as exc:
        print(f"Canary XEX runtime loader evidence absent: {exc}", file=sys.stderr)
        return 2
    return 0

if __name__ == "__main__":
    sys.exit(main())
