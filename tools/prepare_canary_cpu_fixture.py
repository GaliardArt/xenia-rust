#!/usr/bin/env python3
"""Prepare the existing Canary PPC test harness from the SAME diagnostic XEX.

No C++ source is copied into rust-rewrite. The binary data is copied from
the XEX PE code section, never synthesized independently for the C++ test.
This tests Canary's real PPC CPU backend, NOT its XEX loader.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct

SUITE = "instr_synthetic_canary"
ENTRY = 0x82001000
OPS = (0x3860002A, 0x60000000, 0x4E800020)
XEX_ID = "synthetic-ppc-li42-nop-return-v1"

def prepare(fixture: Path, checkout: Path, manifest: Path) -> None:
    xex = fixture.read_bytes()
    data = json.loads(manifest.read_text(encoding="utf-8"))
    if data.get("fixture") != XEX_ID:
        raise ValueError("Unexpected fixture ID")
    if hashlib.sha256(xex).hexdigest() != data.get("sha256"):
        raise ValueError("XEX fixture SHA-256 does not match its manifest")
    if xex[:4] != b"XEX2" or len(xex) < 0x200:
        raise ValueError("Not a valid diagnostic XEX wrapper")
    header_size = struct.unpack_from(">I", xex, 8)[0]
    count = struct.unpack_from(">I", xex, 20)[0]
    if count < 2 or count > 64:
        raise ValueError("Missing valid XEX optional headers")
    headers = {
        struct.unpack_from(">I", xex, 24 + 8*i)[0]:
        struct.unpack_from(">I", xex, 28 + 8*i)[0]
        for i in range(count)
    }
    if headers.get(0x10100) != ENTRY:
        raise ValueError("XEX entrypoint differs from the diagnostic CPU test")
    pe = xex[header_size:]
    if len(pe) < 0x100C or pe[:4] != b"MZ\x90\x00":
        raise ValueError("Unexpected diagnostic PE image")
    instructions = pe[0x1000:0x100C]
    if struct.unpack(">III", instructions) != OPS:
        raise ValueError("XEX PPC instruction stream changed")
    test_dir = checkout / "src/xenia/cpu/ppc/testing"
    bin_dir = test_dir / "bin"
    if not test_dir.is_dir():
        raise ValueError("Canary CPU test harness missing")
    bin_dir.mkdir(parents=True, exist_ok=True)
    (bin_dir / (SUITE + ".bin")).write_bytes(instructions)
    (bin_dir / (SUITE + ".map")).write_text(
        "0000000000000000 t test_li42_nop_return\n", encoding="utf-8"
    )
    (test_dir / (SUITE + ".s")).write_text(
        "test_li42_nop_return:\n"
        "  #_ REGISTER_IN r3 0x0000000000000000\n"
        "  li r3, 42\n"
        "  nop\n"
        "  blr\n"
        "  #_ REGISTER_OUT r3 0x000000000000002A\n",
        encoding="utf-8",
    )
    print(f"Canary PPC test derived from XEX: entry={ENTRY:08X}, "
          f"instruction_sha256={hashlib.sha256(instructions).hexdigest()}")

if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--fixture", type=Path, required=True)
    p.add_argument("--manifest", type=Path, required=True)
    p.add_argument("--checkout", type=Path, required=True)
    a = p.parse_args()
    prepare(a.fixture, a.checkout, a.manifest)
