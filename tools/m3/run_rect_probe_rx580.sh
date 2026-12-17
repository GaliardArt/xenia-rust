#!/usr/bin/env bash
set -Eeuo pipefail

ROOT="$(git -C "$(dirname "${BASH_SOURCE[0]}")/../.." rev-parse --show-toplevel)"
BRANCH="$(git -C "$ROOT" branch --show-current)"
EXPECTED_BRANCH="rust-rewrite"
EXPECTED_XEX_SHA256="f0acbdf54f511c3d30af1947eaf02bfed2bc2820e763b2ca0b06a085bd86bd4a"
DEFAULT_XEX="/home/galiard/m3-fixture/upstream-xsdk/build/samples/m3_rect_probe/m3_rect_probe.xex"
ARTIFACT_RUN_ID="50109345259"
ARTIFACT_NAME="m3-xsdk-rectangle-list-guest-probe-linux"
XEX="${1:-$DEFAULT_XEX}"
LOG="$ROOT/target/m3-rect-rx580.log"
VULKAN_INFO="$ROOT/target/m3-rect-rx580-vulkaninfo.log"

fail() {
    printf 'BLOCKED: %s\n' "$*" >&2
    exit 1
}

[[ "$BRANCH" == "$EXPECTED_BRANCH" ]] || fail "execute from branch $EXPECTED_BRANCH (current: $BRANCH)"
command -v cargo >/dev/null || fail "cargo is unavailable"
command -v vulkaninfo >/dev/null || fail "vulkaninfo missing; install Fedora packages: sudo dnf install vulkan-tools mesa-vulkan-drivers"
[[ -n "${DISPLAY:-}" ]] || fail "DISPLAY is unset; run from the KDE desktop session with XWayland available"

mkdir -p "$ROOT/target"

# With no explicit argument, prefer the known-good CI artifact automatically
# when the historical local fixture path is absent or contains another build.
if [[ -z "${1:-}" ]]; then
    LOCAL_SHA=""
    if [[ -s "$XEX" ]]; then
        LOCAL_SHA="$(sha256sum "$XEX" | awk '{print $1}')"
    fi
    if [[ "$LOCAL_SHA" != "$EXPECTED_XEX_SHA256" ]]; then
        command -v gh >/dev/null || fail "the default XEX is missing or has SHA-256 $LOCAL_SHA; install/authenticate GitHub CLI (gh), or download artifact $ARTIFACT_NAME from run $ARTIFACT_RUN_ID and pass its XEX path"
        ARTIFACT_DIR="$(mktemp -d "$ROOT/target/m3-rect-artifact.XXXXXX")"
        printf 'Default XEX does not match the approved fixture; downloading CI artifact %s...\n' "$ARTIFACT_NAME"
        gh run download "$ARTIFACT_RUN_ID" --repo GaliardArt/xenia-rust --name "$ARTIFACT_NAME" --dir "$ARTIFACT_DIR" || fail "could not download CI artifact; authenticate with: gh auth login"
        XEX="$ARTIFACT_DIR/upstream-xsdk/build/samples/m3_rect_probe/m3_rect_probe.xex"
    fi
fi

[[ -s "$XEX" ]] || fail "XEX not found: $XEX. Download artifact $ARTIFACT_NAME from run $ARTIFACT_RUN_ID or pass its path as argument."
ACTUAL_XEX_SHA256="$(sha256sum "$XEX" | awk '{print $1}')"
[[ "$ACTUAL_XEX_SHA256" == "$EXPECTED_XEX_SHA256" ]] || fail "XEX SHA-256 mismatch: expected $EXPECTED_XEX_SHA256, got $ACTUAL_XEX_SHA256. Refusing to run an unverified fixture."

printf '== Vulkan devices visible to the local session ==\n'
if ! vulkaninfo --summary >"$VULKAN_INFO" 2>&1; then
    cat "$VULKAN_INFO" >&2
    fail "Vulkan enumeration failed; inspect $VULKAN_INFO"
fi
if ! grep -qi 'RX 580' "$VULKAN_INFO"; then
    cat "$VULKAN_INFO"
    fail "RX 580 is not visible to the Vulkan loader. Do not accept a llvmpipe run as the hardware test."
fi
grep -i -C 2 'RX 580' "$VULKAN_INFO" || true

printf '\n== Building xenia-rust CLI (release) ==\n'
cargo build --locked --release -p xenia-rust

printf '\n== Running M3 RECTANGLE_LIST probe on the desktop Vulkan device ==\n'
printf 'XEX: %s\nSHA-256: %s\nLog: %s\n' "$XEX" "$ACTUAL_XEX_SHA256" "$LOG"
if ! env -u VK_ICD_FILENAMES -u VK_DRIVER_FILES \
    "$ROOT/target/release/xenia-rust" probe-title "$XEX" \
      --diagnostic-gpu-vulkan \
      --diagnostic-gpu-present \
      --diagnostic-instruction-limit 10000000 \
      >"$LOG" 2>&1; then
    tail -n 160 "$LOG" >&2
    fail "probe-title returned a non-zero status; full log: $LOG"
fi

python3 - "$LOG" <<'PY'
import re
import sys
from pathlib import Path

log = Path(sys.argv[1]).read_text(errors="replace")

def require(pattern: str, description: str):
    match = re.search(pattern, log, re.IGNORECASE | re.MULTILINE)
    if not match:
        raise SystemExit(f"BLOCKED: missing evidence: {description}")
    return match

device = require(
    r'gpu Vulkan backend attached device="([^"]+)" vendor=0x([0-9a-f]+)',
    "Vulkan backend device identity",
)
device_name, vendor_id = device.group(1), int(device.group(2), 16)
if vendor_id != 0x1002 or "rx 580" not in device_name.lower():
    raise SystemExit(
        f"BLOCKED: expected AMD RX 580 (vendor 0x1002), selected "
        f"{device_name!r}, vendor=0x{vendor_id:04x}; this is not the RX 580 run"
    )
if "llvmpipe" in device_name.lower():
    raise SystemExit("BLOCKED: llvmpipe selected instead of the RX 580")

require(r"Linux Vulkan guest presentation enabled at 640x480", "Xlib/Vulkan WSI window initialization")
require(
    r'guest log line "PASS: M3_RECT_PROBE: the frame shows red, green and blue corners on black"',
    "guest-side RGB corner and black-background readback",
)
require(r'guest log line "checks: 1 passed, 0 failed"', "guest check summary")
require(r"gpu presentation accepted=1 failures=0 observed=1 last_error=None", "guest XE_SWAP accepted by Vulkan presenter")
require(r"gpu last presented guest frame .*frontbuffer=0x00440000 extent=1280x720", "presented guest frame identity and extent")

ring = require(
    r"gpu ring physical=0x[0-9a-f]+ bytes=32768 write_index=Some\((\d+)\)",
    "PM4 ring write index",
)
progress = require(
    r"gpu command read_index=(\d+) executed_packets=(\d+).*stalled=None",
    "PM4 parser final progress without stall",
)
requests = require(r"gpu XE_SWAP requests_observed=(\d+)", "XE_SWAP request count")
swap = require(
    r"gpu XE_SWAP consumed ring=0x[0-9a-f]+ rptr=(\d+) frontbuffer=0x([0-9a-f]+) extent=(\d+)x(\d+)",
    "consumed XE_SWAP payload",
)
write_index, read_index = int(ring.group(1)), int(progress.group(1))
if int(requests.group(1)) != 1:
    raise SystemExit(f"BLOCKED: expected one XE_SWAP, got {requests.group(1)}")
if read_index != write_index:
    raise SystemExit(f"BLOCKED: PM4 ring not drained: RPTR={read_index}, WPTR={write_index}")
if int(swap.group(1)) >= read_index:
    raise SystemExit("BLOCKED: XE_SWAP marker is not before the final RPTR")
if int(swap.group(2), 16) != 0x00440000 or (int(swap.group(3)), int(swap.group(4))) != (1280, 720):
    raise SystemExit("BLOCKED: XE_SWAP frontbuffer or extent differs from the expected fixture")

print(f"PASS: Vulkan selected {device_name} (AMD vendor 0x{vendor_id:04x})")
print("PASS: guest RECTANGLE_LIST readback verified RGB corners and preserved black")
print("PASS: one XE_SWAP accepted and guest frame presented at 1280x720")
print(f"PASS: PM4 parser drained ring RPTR=WPTR={write_index} without stalling")
print("M3_RECTANGLE_LIST_RX580_OK")
PY

printf '\nFull trace: %s\n' "$LOG"
