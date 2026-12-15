#!/usr/bin/env python3
"""Classify an authentic XEX probe's pending PM4 render target fail-closed.

Never infer completed rasterization, EDRAM validity, RPTR or fence from a
nonzero surface pitch. The probe must supply independent effects later.
"""
import argparse
from dataclasses import dataclass
import hashlib
from pathlib import Path
import re

DRAW = re.compile(r"^probe-title: gpu pending draw type=(\d+) index_count=(\d+) ", re.M)
REGISTERS = re.compile(
    r"^probe-title: gpu first-draw state raw=0x([0-9a-fA-F]+) "
    r"mode=0x([0-9a-fA-F]+) surface=0x([0-9a-fA-F]+) "
    r"color=0x([0-9a-fA-F]+) ", re.M
)


@dataclass(frozen=True)
class Verdict:
    status: str
    reason: str
    surface_pitch: int | None = None


def classify(log: str) -> Verdict:
    draw, state = DRAW.search(log), REGISTERS.search(log)
    if draw is None or state is None:
        return Verdict("BLOCKED", "no authenticated pending draw and register snapshot")
    primitive, count = map(int, draw.groups())
    raw, mode, surface, color = (int(x, 16) for x in state.groups())
    if primitive != 4 or count != 3:
        return Verdict("BLOCKED", "draw is not a triangle list of three vertices")
    if mode != 4:
        return Verdict("BLOCKED", "not Xenos color/depth raster mode")
    pitch = surface & 0x3fff
    if pitch == 0:
        return Verdict("BLOCKED", "RB_SURFACE_INFO.surface_pitch is zero", pitch)
    return Verdict(
        "CANDIDATE",
        "guest pitch exists; EDRAM provenance, raster and readback NOT PROVEN",
        pitch,
    )


def verify_xex(path: Path) -> str:
    data = path.read_bytes()
    if len(data) < 64 or data[:4] != b"XEX2":
        raise ValueError("not an XEX2 container")
    return hashlib.sha256(data).hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--xex", type=Path, required=True)
    parser.add_argument("--log", type=Path, required=True)
    args = parser.parse_args()
    sha = verify_xex(args.xex)
    result = classify(args.log.read_text(encoding="utf8", errors="replace"))
    print(f"M3 XEX SHA256={sha}")
    print(f"M3 trace status={result.status} pitch={result.surface_pitch} reason={result.reason}")
    return 0 if result.status == "CANDIDATE" else 3


if __name__ == "__main__":
    raise SystemExit(main())
