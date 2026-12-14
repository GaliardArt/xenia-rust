#!/usr/bin/env python3
"""Exercise a *real* Canary binary and record process-level evidence.

A process-launch probe is NOT a substitute for guest-level syscall, trap,
loader or scheduler traces. Status is explicit in the resulting report.
"""
import argparse
import json
import os
import pathlib
import subprocess
import sys

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--executable", type=pathlib.Path, required=True)
    p.add_argument("--report", type=pathlib.Path, required=True)
    p.add_argument("--artifact-run-id", type=int, required=True)
    p.add_argument("--artifact-head-sha", required=True)
    p.add_argument("--target-source-revision", required=True)
    p.add_argument("--artifact-code-tree", required=True)
    p.add_argument("--reference-code-tree", required=True)
    p.add_argument("--timeout", type=int, default=30)
    args = p.parse_args()
    if not args.executable.is_file():
        p.error("Canary executable not found: " + str(args.executable))
    env = os.environ.copy()
    env["APPIMAGE_EXTRACT_AND_RUN"] = "1"
    report = dict(
        kind="canary_binary_process_smoke",
        genuine_canary_process_attempted=True,
        guest_fixture_executed=False,
        kernel_runtime_trace_captured=False,
        artifact_run_id=args.artifact_run_id,
        artifact_revision=args.artifact_head_sha,
        target_reference_revision=args.target_source_revision,
        reference_revision_matches_artifact=(
            args.artifact_head_sha == args.target_source_revision
        ),
        # The artifact was built before the Rust/C++ branch split. Git SHAs
        # differ, but equality of the original C++ src tree proves identical
        # reference implementation sources for the guest runtime.
        canary_cpp_source_tree_matches=(
            args.artifact_code_tree == args.reference_code_tree
        ),
        artifact_code_tree=args.artifact_code_tree,
        reference_code_tree=args.reference_code_tree,
        command=[args.executable.name, "--help"],
    )
    try:
        proc = subprocess.run(
            [str(args.executable.resolve()), "--help"],
            capture_output=True, text=True, errors="replace",
            timeout=args.timeout, env=env, check=False,
        )
        report["exit_code"] = proc.returncode
        report["stdout"] = proc.stdout[-12000:]
        report["stderr"] = proc.stderr[-12000:]
        report["status"] = "passed" if proc.returncode == 0 else "failed"
    except subprocess.TimeoutExpired as exc:
        report["status"] = "timed_out"
        report["error"] = str(exc)
    except OSError as exc:
        report["status"] = "launch_error"
        report["error"] = str(exc)
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"Canary executable probe: {report['status']} (guest trace: NO)")
    if not report["canary_cpp_source_tree_matches"]:
        print("Canary artifact and reference C++ code trees differ!", file=sys.stderr)
        return 1
    if report["status"] != "passed":
        print("Canary probe details: " + json.dumps(report, ensure_ascii=False)[-6000:])
    return 0 if report["status"] == "passed" else 1

if __name__ == "__main__":
    sys.exit(main())
