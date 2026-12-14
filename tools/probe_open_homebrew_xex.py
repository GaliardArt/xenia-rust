#!/usr/bin/env python3
"""Inspect a legally distributed Xbox 360 homebrew release without claiming boot.

Provenance is pinned to upstream release archive SHA-256; binary is downloaded
on GitHub Actions only and NOT committed or redistributed in rust-rewrite.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
from zipfile import ZipFile, BadZipFile

RELEASE = "xenosworks/homebrew-app-store v0.1.0.0"
EXPECTED = "43eaec792e733b5cacb85e299af93ac9bac00891e5abd816da65e9db0f929d33"
NAME = "homebrew_app_store.xex"

def extract_release(data):
    if hashlib.sha256(data).hexdigest() != EXPECTED:
        raise ValueError("Upstream release ZIP SHA-256 differs from pinned provenance")
    with ZipFile(io.BytesIO(data)) as archive:
        choices = [file for file in archive.infolist()
                   if Path(file.filename.replace("\\", "/")).name.lower() == NAME]
        if len(choices) != 1:
            raise ValueError("Expected exactly one upstream homebrew .xex")
        member = choices[0]
        if member.file_size < 64 or member.file_size > 32 * 1024 * 1024:
            raise ValueError("Unexpected XEX size in public homebrew release")
        raw = archive.read(member)
    if raw[:4] != b"XEX2":
        raise ValueError("Public homebrew release is not an XEX2 executable")
    return raw

def audit(archive, cli, output, title):
    raw = extract_release(archive.read_bytes())
    title.write_bytes(raw)
    cmd = [str(cli), "inspect-xex", str(title)]
    result = subprocess.run(cmd, capture_output=True, text=True, timeout=45)
    profile = "inspected_xex_container" if result.returncode == 0 else "inspection_failed"
    text = (result.stdout + "\n" + result.stderr)
    if result.returncode == 0 and "image load profile:  not available" in text:
        profile = "unsupported_loader_profile"
    # The diagnostic runtime attempts process bootstrap and at most one
    # instruction; a blocked runtime is evidence, not a passing game boot.
    guest = subprocess.run(
        [str(cli), "probe-title", str(title)],
        capture_output=True,
        text=True,
        timeout=60,
    )
    guest_log = (guest.stdout + "\n" + guest.stderr)[-10000:]
    continuation = None
    for line in guest.stdout.splitlines():
        if line.startswith("probe-title: bounded continuation; "):
            continuation = line.partition("; ")[2]
            break
    report = {
        "schema": "xenia.homebrew_compatibility_probe.v1",
        "release": RELEASE,
        "zip_sha256": EXPECTED,
        "xex_sha256": hashlib.sha256(raw).hexdigest(),
        "xex_size": len(raw),
        "inspection_exit_code": result.returncode,
        "process_initialized": "probe-title: process initialized;" in guest.stdout,
        "first_guest_instruction_completed": (
            "probe-title: first guest instruction completed;" in guest.stdout
            and guest.returncode == 0
        ),
        "runtime_probe_exit_code": guest.returncode,
        "bounded_guest_continuation": continuation,
        "runtime_probe_log": guest_log,
        "inspection": profile,
        "boot_executed": False,
        "boot_result": "not_tested_no_full_title_runner",
        "inspection_log": text[-10000:],
        "source": "https://github.com/xenosworks/homebrew-app-store/releases/tag/v0.1.0.0",
    }
    output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({k: v for k, v in report.items() if k not in ("inspection_log", "runtime_probe_log")}, indent=2))
    if result.returncode != 0:
        raise ValueError("Homebrew XEX parser failed (not a game boot failure)")
    return report

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--archive", type=Path, required=True)
    p.add_argument("--executable", type=Path, required=True)
    p.add_argument("--xex-out", type=Path, required=True)
    p.add_argument("--report", type=Path, required=True)
    args = p.parse_args()
    try:
        audit(args.archive, args.executable, args.report, args.xex_out)
    except (ValueError, OSError, BadZipFile, subprocess.TimeoutExpired) as error:
        print("Public-homebrew compatibility probe failed: " + str(error), file=sys.stderr)
        return 2
    return 0

if __name__ == "__main__":
    sys.exit(main())
