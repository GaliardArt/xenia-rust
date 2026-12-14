"""Regression cases for Canary XEX source compatibility contracts."""
import hashlib
import importlib.util
import json
from pathlib import Path
import struct
import tempfile
import unittest

TOOLS = Path(__file__).resolve().parents[1]
def load(name):
    spec = importlib.util.spec_from_file_location(name, TOOLS / (name + ".py"))
    obj = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(obj)
    return obj

gate = load("verify_canary_xex_loader_contract")
gen = load("generate_synthetic_xex")

def trace():
    return {
        "schema": "xenia.kernel.trace.v1",
        "fixture": gate.FIXTURE,
        "events": [
            {"domain": "loader", "state": {"entry_point": gate.ENTRY_POINT, "imports": 0}},
            {"domain": "cpu", "state": {"gpr3": 42, "pc": gate.ENTRY_POINT + 8, "executed": 2}},
        ]
    }

def manifest(payload):
    return {"fixture": gate.FIXTURE, "sha256": hashlib.sha256(payload).hexdigest()}

class CanaryXexLoaderContractTests(unittest.TestCase):
    def test_accepts_known_fixture_with_matching_rust_runtime(self):
        raw = gen.generate()
        result = gate.inspect_fixture(raw, manifest(raw),
                                      {"XEX_HEADER_ENTRY_POINT": gate.ENTRY_KEY,
                                       "XEX_HEADER_FILE_FORMAT_INFO": gate.FORMAT_KEY},
                                      trace())
        self.assertEqual(result["outcome"], "static_canary_contracts_matched")
        self.assertFalse(result["canary_cpp_loader_executed"])

    def test_rejects_duplicate_optional_header_even_with_valid_digest(self):
        raw = bytearray(gen.generate())
        struct.pack_into(">I", raw, 32, gate.FORMAT_KEY)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            gate.inspect_fixture(raw, manifest(raw),
                                 {"XEX_HEADER_ENTRY_POINT": gate.ENTRY_KEY,
                                  "XEX_HEADER_FILE_FORMAT_INFO": gate.FORMAT_KEY}, trace())

    def test_rejects_entrypoint_mismatch_even_with_valid_digest(self):
        raw = bytearray(gen.generate())
        struct.pack_into(">I", raw, 36, 0x82001004)
        with self.assertRaisesRegex(ValueError, "entrypoint"):
            gate.inspect_fixture(raw, manifest(raw),
                                 {"XEX_HEADER_ENTRY_POINT": gate.ENTRY_KEY,
                                  "XEX_HEADER_FILE_FORMAT_INFO": gate.FORMAT_KEY}, trace())

    def test_rejects_modified_encryption_type(self):
        raw = bytearray(gen.generate())
        format_offset = struct.unpack_from(">I", raw, 28)[0]
        raw[format_offset + 5] = 1
        with self.assertRaisesRegex(ValueError, "unencrypted"):
            gate.inspect_fixture(raw, manifest(raw),
                                 {"XEX_HEADER_ENTRY_POINT": gate.ENTRY_KEY,
                                  "XEX_HEADER_FILE_FORMAT_INFO": gate.FORMAT_KEY}, trace())

    def test_rejects_rust_loader_trace_disagreement(self):
        raw = gen.generate()
        rust = trace()
        rust["events"][0]["state"]["entry_point"] += 4
        with self.assertRaisesRegex(ValueError, "Rust loader"):
            gate.inspect_fixture(raw, manifest(raw),
                                 {"XEX_HEADER_ENTRY_POINT": gate.ENTRY_KEY,
                                  "XEX_HEADER_FILE_FORMAT_INFO": gate.FORMAT_KEY}, rust)

    def test_cplusplus_contracts_must_really_exist(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            info = root / "src/xenia/kernel/util/xex2_info.h"
            loader = root / "src/xenia/cpu/xex_module.cc"
            module = root / "src/xenia/kernel/user_module.cc"
            for p in (info, loader, module):
                p.parent.mkdir(parents=True, exist_ok=True)
            info.write_text(
                "XEX_HEADER_ENTRY_POINT = 0x00010100,\n"
                "XEX_HEADER_FILE_FORMAT_INFO = 0x000003FF,\n"
                "header_size; security_offset; header_count; module_flags;\n",
                encoding="utf-8",
            )
            loader.write_text(
                "XexModule::ReadImageUncompressed XEX_COMPRESSION_NONE "
                "XEX_ENCRYPTION_NONE XexModule::ReadPEHeaders "
                "XIMAGE_FILE_MACHINE_POWERPCBE XIMAGE_SUBSYSTEM_XBOX",
                encoding="utf-8",
            )
            module.write_text(
                "GetOptHeader(XEX_HEADER_ENTRY_POINT, &entry_point_)",
                encoding="utf-8",
            )
            self.assertEqual(gate.source_contracts(root)["XEX_HEADER_ENTRY_POINT"],
                             gate.ENTRY_KEY)
            info.write_text(info.read_text().replace("0x00010100", "0x00010101"),
                            encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "entrypoint"):
                gate.source_contracts(root)

if __name__ == "__main__":
    unittest.main()
