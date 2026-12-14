#!/usr/bin/env python3
"""Compare two normalized kernel runtime traces event-by-event.

The inputs MUST be captured from executable emulators running the same fixture.
This tool never synthesizes a Canary trace or treats source-only checks as runtime
parity.  Every ignored difference needs an exact path and a documented reason.
"""
import argparse
import json
import pathlib
import sys

SCHEMA = "xenia.kernel.trace.v1"

def read_trace(path):
    data = json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    if not isinstance(data, dict) or data.get("schema") != SCHEMA:
        raise ValueError(f"{path}: invalid or unsupported trace schema")
    if not isinstance(data.get("events"), list):
        raise ValueError(f"{path}: expected an events array")
    for index, event in enumerate(data["events"]):
        if not isinstance(event, dict) or not all(k in event for k in ("domain", "event", "state")):
            raise ValueError(f"{path}: malformed event {index}")
    return data

def flatten_diff(expected, actual, path="$"):
    if type(expected) is not type(actual):
        yield (path, expected, actual)
    elif isinstance(expected, dict):
        for key in sorted(expected.keys() | actual.keys()):
            at = f"{path}.{key}"
            if key not in expected:
                yield (at, "<missing>", actual[key])
            elif key not in actual:
                yield (at, expected[key], "<missing>")
            else:
                yield from flatten_diff(expected[key], actual[key], at)
    elif isinstance(expected, list):
        if len(expected) != len(actual):
            yield (f"{path}.length", len(expected), len(actual))
        for i in range(min(len(expected), len(actual))):
            yield from flatten_diff(expected[i], actual[i], f"{path}[{i}]")
    elif expected != actual:
        yield (path, expected, actual)

def compare(canary, rust, intentional=None):
    intentional = intentional or {}
    results = []
    for path, expected, actual in flatten_diff(canary["events"], rust["events"], "$.events"):
        rule = intentional.get(path)
        if rule is not None and (not isinstance(rule, str) or not rule.strip()):
            raise ValueError(f"Invalid waiver reason at {path}")
        results.append({
            "path": path,
            "expected_canary": expected,
            "actual_rust": actual,
            "classification": "intentional" if rule else "blocking",
            "reason": rule,
        })
    unknown = sorted(set(intentional) - {r["path"] for r in results})
    if unknown:
        raise ValueError("Stale waiver(s) that match no divergence: " + ", ".join(unknown))
    return results

def main(argv=None):
    p = argparse.ArgumentParser()
    p.add_argument("--canary", type=pathlib.Path, required=True)
    p.add_argument("--rust", type=pathlib.Path, required=True)
    p.add_argument("--waivers", type=pathlib.Path)
    p.add_argument("--report", type=pathlib.Path, required=True)
    args = p.parse_args(argv)
    try:
        canary, rust = read_trace(args.canary), read_trace(args.rust)
        if canary.get("fixture") != rust.get("fixture") or not canary.get("fixture"):
            raise ValueError("Both traces must identify the SAME non-empty fixture")
        waivers = json.loads(args.waivers.read_text()) if args.waivers else {}
        if not isinstance(waivers, dict):
            raise ValueError("Waivers must be an object of exact paths and reasons")
        differences = compare(canary, rust, waivers)
        blocking = sum(x["classification"] == "blocking" for x in differences)
        report = {
            "fixture": canary["fixture"],
            "canary_revision": canary.get("revision"),
            "rust_revision": rust.get("revision"),
            "canary_runtime_trace_supplied": True,
            "origin_verified": False,
            "events_compared": max(len(canary["events"]), len(rust["events"])),
            "blocking": blocking,
            "intentional": len(differences) - blocking,
            "differences": differences,
        }
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print(f"Runtime differential: {report['events_compared']} events, {blocking} blocking, {report['intentional']} intentional")
        return int(blocking > 0)
    except (ValueError, OSError, json.JSONDecodeError) as exc:
        print(f"Runtime differential could not be performed: {exc}", file=sys.stderr)
        return 2

if __name__ == "__main__":
    sys.exit(main())
