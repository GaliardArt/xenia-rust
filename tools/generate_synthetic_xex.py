#!/usr/bin/env python3
"""Generate a minimal, legally distributable XEX2 diagnostic fixture.

Reproduces the unencrypted/uncompressed XEX fixture accepted by the Rust
loader regression tests. It is NOT a signed commercial title.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct

def u16_le(buf, offset, value):
    struct.pack_into("<H", buf, offset, value)

def u16_be(buf, offset, value):
    struct.pack_into(">H", buf, offset, value)

def u32_le(buf, offset, value):
    struct.pack_into("<I", buf, offset, value)

def u32_be(buf, offset, value):
    struct.pack_into(">I", buf, offset, value)

def generate():
    # The Canary 0x82000000 XEX heap uses 64 KiB pages. Keep the PE payload
    # fully backed by the single descriptor rather than claiming 8 KiB.
    image = bytearray(0x10000)
    # Canary checks the complete DOS magic dword (0x00905A4D),
    # rather than only the MZ signature accepted by the Rust parser.
    image[0:4] = bytes((0x4D, 0x5A, 0x90, 0x00))
    u32_le(image, 0x3C, 0x80)
    image[0x80:0x84] = b"PE\x00\x00"
    file_header = 0x84
    optional = file_header + 20
    section = optional + 224
    u16_le(image, file_header, 0x01F2)      # PPC
    u16_le(image, file_header + 2, 1)
    u16_le(image, file_header + 16, 224)
    u16_le(image, file_header + 18, 0x0100)
    u16_le(image, optional, 0x010B)        # PE32
    u32_le(image, optional + 16, 0x1000)
    u32_le(image, optional + 28, 0x82000000)
    u16_le(image, optional + 68, 14)
    image[section:section + 5] = b".text"
    u32_le(image, section + 8, 0x100)
    u32_le(image, section + 12, 0x1000)
    u32_le(image, section + 16, 0x100)
    u32_le(image, section + 20, 0x200)
    u32_le(image, section + 36, 0x60000020)
    # li r3, 42 ; nop ; blr. The return lets the Canary guest
    # entrypoint complete instead of spinning forever on the host CPU.
    for i, instruction in enumerate([0x3860002A, 0x60000000, 0x4E800020]):
        u32_be(image, 0x1000 + 4 * i, instruction)
    security_offset = 0x40
    security_size = 0x184 + 0x18
    format_offset = security_offset + security_size
    header_size = format_offset + 8
    result = bytearray(header_size) + image
    result[0:4] = b"XEX2"
    # Canary's Emulator::CompleteLaunch requires XEX_MODULE_TITLE (bit 0).
    u32_be(result, 4, 0x00000001)
    u32_be(result, 8, header_size)
    u32_be(result, 16, security_offset)
    u32_be(result, 20, 2)
    u32_be(result, 24, 0x000003FF)
    u32_be(result, 28, format_offset)
    # Canary UserModule reads this XEX optional header for the guest thread.
    # The PE OptionalHeader.AddressOfEntryPoint alone is not sufficient.
    u32_be(result, 32, 0x00010100)  # XEX_HEADER_ENTRY_POINT
    u32_be(result, 36, 0x82001000)
    u32_be(result, security_offset, security_size)
    u32_be(result, security_offset + 4, 0x10000)
    u32_be(result, security_offset + 0x108, security_size)
    # XEX at 0x82000000 uses Canary's 64 KiB heap. The 4 KiB image
    # flag (0x10000000) is invalid for this diagnostic image.
    u32_be(result, security_offset + 0x10C, 0x00000400)  # USERMODE_TITLE
    u32_be(result, security_offset + 0x110, 0x82000000)
    u32_be(result, security_offset + 0x180, 1)
    # Canary xex2_page_descriptor on x86/x64 uses the LOW four bits for
    # info (XEX_SECTION_CODE=1) and upper 28 bits for page_count.
    # The old encoding (1 << 28) | 2 decoded as page_count=0x01000000
    # and info=2. 0x01000000 * 0x10000 overflows uint32_t to zero
    # when XexModule::LoadContinue requests page protection.
    # One 64 KiB code page safely covers this 8 KiB minimal PE image.
    u32_be(result, security_offset + 0x184, (1 << 4) | 1)
    u32_be(result, format_offset, 8)
    u16_be(result, format_offset + 4, 0)
    u16_be(result, format_offset + 6, 0)
    return bytes(result)

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--manifest", type=Path, required=True)
    args = parser.parse_args()
    payload = generate()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(payload)
    args.manifest.parent.mkdir(parents=True, exist_ok=True)
    args.manifest.write_text(json.dumps({
        "fixture": "synthetic-ppc-li42-nop-return-v1",
        "size": len(payload),
        "sha256": hashlib.sha256(payload).hexdigest(),
        "source": "generated solely from open diagnostic instructions",
        "entry_point": "0x82001000",
        "expected_first_two_instructions": ["0x3860002A", "0x60000000"],
        "commercial_content": False,
    }, indent=2) + "\n", encoding="utf-8")
    print(f"Synthetic XEX: {args.output} ({len(payload)} bytes)")

if __name__ == "__main__":
    main()
