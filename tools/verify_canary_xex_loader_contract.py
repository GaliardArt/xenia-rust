#!/usr/bin/env python3
"""XEX loader compatibility gate against the *actual* Canary C++ source.

Static contract validation only. This NEVER claims the Canary XEX loader
executed the file, loaded a module or booted a guest title.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import struct
import sys

ENTRY_KEY = 0x00010100
FORMAT_KEY = 0x000003FF
IMAGE_BASE = 0x82000000
ENTRY_POINT = 0x82001000
FIXTURE = "synthetic-ppc-li42-nop-return-v1"

def need(condition, reason):
    if not condition:
        raise ValueError(reason)

def u32be(data, offset):
    need(offset >= 0 and offset + 4 <= len(data),
         "XEX offset exceeds fixture bounds")
    return struct.unpack_from(">I", data, offset)[0]

def source_contracts(reference):
    header = (reference / "src/xenia/kernel/util/xex2_info.h").read_text(encoding="utf-8")
    loader = (reference / "src/xenia/cpu/xex_module.cc").read_text(encoding="utf-8")
    module = (reference / "src/xenia/kernel/user_module.cc").read_text(encoding="utf-8")
    # Read actual C++ enumerators, not copies of hardcoded canonical values.
    result = {}
    for key in ("XEX_HEADER_ENTRY_POINT", "XEX_HEADER_FILE_FORMAT_INFO"):
        match = re.search(r"\b" + key + r"\s*=\s*(0x[0-9a-fA-F]+)", header)
        need(match is not None, "Canary XEX enum missing: " + key)
        result[key] = int(match.group(1), 16)
    need(result["XEX_HEADER_ENTRY_POINT"] == ENTRY_KEY,
         "Canary entrypoint optional-header key changed")
    need(result["XEX_HEADER_FILE_FORMAT_INFO"] == FORMAT_KEY,
         "Canary file-format optional-header key changed")
    for field in ("header_size", "security_offset", "header_count", "module_flags"):
        need(re.search(r"\b" + field + r"\s*;", header) is not None,
             "Canary fixed header field missing: " + field)
    need("XexModule::ReadImageUncompressed" in loader
         and "XEX_COMPRESSION_NONE" in loader
         and "XEX_ENCRYPTION_NONE" in loader,
         "Canary plain XEX image path changed")
    need("XexModule::ReadPEHeaders" in loader and
         "XIMAGE_FILE_MACHINE_POWERPCBE" in loader and
         "XIMAGE_SUBSYSTEM_XBOX" in loader,
         "Canary Xbox PPC PE validation path changed")
    need("GetOptHeader(XEX_HEADER_ENTRY_POINT, &entry_point_)" in module,
         "Canary user-module entrypoint lookup changed")
    return result

def inspect_fixture(raw, manifest, contracts, rust_trace):
    need(raw[:4] == b"XEX2", "XEX magic mismatch")
    need(hashlib.sha256(raw).hexdigest() == manifest.get("sha256"),
         "XEX SHA-256 mismatch")
    need(manifest.get("fixture") == FIXTURE, "Fixture ID mismatch")
    header_size = u32be(raw, 8)
    security_offset = u32be(raw, 16)
    count = u32be(raw, 20)
    need(count > 0 and count < 64, "Unsafe optional-header count")
    need(24 + count * 8 <= header_size <= len(raw),
         "Optional table outside XEX header")
    need(24 + count * 8 <= security_offset < header_size,
         "Security data overlaps optional headers")
    keys = {}
    for i in range(count):
        key, value = u32be(raw, 24 + 8*i), u32be(raw, 28 + 8*i)
        need(key not in keys, "Ambiguous duplicate optional header")
        keys[key] = value
    need(keys.get(contracts["XEX_HEADER_ENTRY_POINT"]) == ENTRY_POINT,
         "Canary entrypoint optional header differs")
    format_offset = keys.get(contracts["XEX_HEADER_FILE_FORMAT_INFO"])
    need(format_offset is not None and security_offset < format_offset < header_size,
         "Canary file format descriptor outside header")
    need(format_offset + 8 <= header_size, "Canary format descriptor truncated")
    need(u32be(raw, format_offset) == 8, "Unexpected file-format record length")
    need(raw[format_offset + 4:format_offset + 8] == b"\0\0\0\0",
         "Canary requires unencrypted, uncompressed fixture")
    need(u32be(raw, security_offset + 4) == 0x10000, "Unexpected XEX image size")
    need((u32be(raw, security_offset + 0x10C) & 0x10000000) == 0,
         "Canary XEX heap is 64 KiB but image declares 4 KiB pages")
    need(u32be(raw, security_offset + 0x110) == IMAGE_BASE,
         "Unexpected XEX security load address")
    need(security_offset + 0x184 + 24 <= header_size,
         "XEX security page descriptor exceeds header")
    need(u32be(raw, security_offset + 0x180) == 1,
         "Unexpected diagnostic page descriptor count")
    descriptor = u32be(raw, security_offset + 0x184)
    section_type, page_count = descriptor & 0xF, descriptor >> 4
    need(section_type == 1, "Canary requires an executable code-page descriptor")
    need(page_count == 1, "Synthetic PE must occupy exactly one 64 KiB XEX code page")
    need(page_count * 0x10000 <= 0xFFFFFFFF,
         "XEX page protection size overflows uint32")
    need(page_count * 0x10000 >= u32be(raw, security_offset + 4),
         "XEX page descriptor does not cover the image")
    pe = raw[header_size:]
    need(len(pe) == 0x10000 and pe[:4] == b"MZ\x90\x00",
         "Embedded PE/XEX payload mismatch")
    need(pe[0x80:0x84] == b"PE\0\0", "Embedded PE NT signature mismatch")
    need(struct.unpack_from("<H", pe, 0x84)[0] == 0x1F2,
         "PE is not the expected Xbox PPC image")
    need(struct.unpack_from("<I", pe, 0x84 + 20 + 28)[0] == IMAGE_BASE,
         "PE base does not match XEX security address")
    need(struct.unpack_from("<I", pe, 0x84 + 20 + 16)[0] == 0x1000,
         "PE entrypoint RVA mismatch")
    need(struct.unpack_from(">III", pe, 0x1000) ==
         (0x3860002A, 0x60000000, 0x4E800020),
         "PPC instruction bytes mismatch")
    need(rust_trace.get("schema") == "xenia.kernel.trace.v1"
         and rust_trace.get("fixture") == FIXTURE,
         "Rust trace schema or fixture mismatch")
    events = rust_trace.get("events")
    need(isinstance(events, list) and len(events) == 2,
         "Rust trace must have loader and PPC quantum events")
    loader, cpu = events
    need(loader.get("domain") == "loader" and
         loader.get("state", {}).get("entry_point") == ENTRY_POINT and
         loader["state"].get("imports") == 0, "Rust loader trace inconsistent")
    need(cpu.get("domain") == "cpu" and
         cpu.get("state", {}).get("gpr3") == 42 and
         cpu["state"].get("pc") == ENTRY_POINT + 8 and
         cpu["state"].get("executed") == 2,
         "Rust PPC trace inconsistent with the XEX")
    return {
        "profile": "unencrypted_uncompressed_xex2_synthetic",
        "xex_security_load_base": IMAGE_BASE,
        "xex_entry_point": ENTRY_POINT,
        "optional_header_count": count,
        "image_bytes": len(pe),
        "code_words": 3,
        "canary_cpp_loader_executed": False,
        "rust_xex_loader_executed": True,
        "outcome": "static_canary_contracts_matched",
        "remaining": "Canary runtime XEX parser/load/boot evidence required",
    }

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--reference", type=Path, required=True)
    p.add_argument("--fixture", type=Path, required=True)
    p.add_argument("--manifest", type=Path, required=True)
    p.add_argument("--rust-trace", type=Path, required=True)
    p.add_argument("--report", type=Path, required=True)
    args = p.parse_args()
    try:
        contracts = source_contracts(args.reference)
        result = inspect_fixture(
            args.fixture.read_bytes(),
            json.loads(args.manifest.read_text(encoding="utf-8")),
            contracts,
            json.loads(args.rust_trace.read_text(encoding="utf-8")),
        )
        result["canary_contracts"] = contracts
        args.report.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        print("Canary XEX loader static contracts matched; guest boot NOT claimed")
    except (ValueError, OSError, KeyError, TypeError, struct.error) as exc:
        print("XEX loader contract blocked: " + str(exc), file=sys.stderr)
        return 2
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
