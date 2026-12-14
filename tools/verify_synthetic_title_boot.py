#!/usr/bin/env python3
"""Validate reproducible synthetic-title boot evidence, never commercial boot.

The CLI runtime trace MUST be from the same generated XEX fixture; this
check does not replace the isolated kernel integration tests or Canary parity.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys

ID = "synthetic-ppc-li42-nop-return-v1"

def require(ok, message):
    if not ok:
        raise ValueError(message)

def validate(xex, manifest, trace):
    require(manifest.get("fixture") == ID, "unknown synthetic fixture")
    require(manifest.get("commercial_content") is False, "non-synthetic title not permitted")
    require(hashlib.sha256(xex).hexdigest() == manifest.get("sha256"),
            "synthetic XEX content SHA-256 differs from recorded manifest")
    require(xex[:4] == b"XEX2", "missing synthetic XEX2 magic")
    header_size = struct.unpack_from(">I", xex, 8)[0]
    require(header_size + 0x100C <= len(xex), "XEX payload is truncated")
    require(struct.unpack_from(">III", xex, header_size + 0x1000) ==
            (0x3860002A, 0x60000000, 0x4E800020),
            "unexpected PPC code in XEX")
    require(trace.get("schema") == "xenia.kernel.trace.v1" and
            trace.get("fixture") == ID, "runtime trace schema or fixture differs")
    events = trace.get("events")
    require(isinstance(events, list) and len(events) == 2, "missing runtime events")
    loader, cpu = events
    require(loader.get("domain") == "loader" and
            cpu.get("domain") == "cpu", "unexpected event boundaries")
    state = loader.get("state", {})
    pc = state.get("entry_point")
    require(pc == 0x82001000 and state.get("imports") == 0,
            "loader did not reach the synthetic entrypoint")
    machine = cpu.get("state", {})
    require(machine.get("executed") == 2 and
            machine.get("pc") == pc + 8 and
            machine.get("gpr3") == 42,
            "PPC instruction checkpoint does not match fixture")
    require(trace.get("revision"), "runtime commit revision missing")
    return {
        "schema": "xenia.synthetic_title.integration.v1",
        "fixture": ID,
        "revision": trace["revision"],
        "image_sha256": manifest["sha256"],
        "checks": {
            "xex_container_integrity": "passed",
            "rust_loader_execution": "passed",
            "ppc_quantum_execution": "passed",
        },
        "integration_tests": "verified by separate cargo test steps in the workflow",
        "commercial_title_boot": "not_tested",
        "remaining": [
            "commercial-title boot with legally obtained executable",
            "full XEX imports/APC/syscall/exception sequence in a single guest title",
        ],
    }

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--fixture", type=Path, required=True)
    p.add_argument("--manifest", type=Path, required=True)
    p.add_argument("--trace", type=Path, required=True)
    p.add_argument("--report", type=Path, required=True)
    args = p.parse_args()
    try:
        report = validate(
            args.fixture.read_bytes(),
            json.loads(args.manifest.read_text(encoding="utf-8")),
            json.loads(args.trace.read_text(encoding="utf-8")),
        )
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print("Synthetic XEX loader and PPC execution evidenced; commercial boot not claimed")
    except (ValueError, OSError, KeyError, TypeError, struct.error) as exc:
        print("Synthetic title evidence rejected: " + str(exc), file=sys.stderr)
        return 2
    return 0

if __name__ == "__main__":
    sys.exit(main())
