"""Guard integrity and evidence boundaries for synthetic XEX boot reports."""
import hashlib
import importlib.util
from pathlib import Path
import struct
import unittest

BASE = Path(__file__).resolve().parents[1]

def import_script(name):
    spec = importlib.util.spec_from_file_location(name, BASE / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

generator = import_script("generate_synthetic_xex")
verify = import_script("verify_synthetic_title_boot")

def fixtures():
    raw = generator.generate()
    manifest = {
        "fixture": verify.ID,
        "sha256": hashlib.sha256(raw).hexdigest(),
        "commercial_content": False,
    }
    trace = {
        "schema": "xenia.kernel.trace.v1",
        "fixture": verify.ID,
        "revision": "1" * 40,
        "events": [
            {"domain": "loader", "state": {"entry_point": 0x82001000, "imports": 0}},
            {"domain": "cpu", "state": {"executed": 2, "pc": 0x82001008,
                                         "gpr3": 42}},
        ],
    }
    return raw, manifest, trace

class SyntheticBootEvidenceTests(unittest.TestCase):
    def test_valid_source_bound_evidence(self):
        report = verify.validate(*fixtures())
        self.assertEqual(report["checks"]["ppc_quantum_execution"], "passed")
        self.assertEqual(report["commercial_title_boot"], "not_tested")

    def test_different_binary_is_rejected(self):
        raw, manifest, trace = fixtures()
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            verify.validate(raw + b"\0", manifest, trace)

    def test_missing_execution_checkpoint_is_rejected(self):
        raw, manifest, trace = fixtures()
        trace["events"][1]["state"]["executed"] = 0
        with self.assertRaisesRegex(ValueError, "PPC instruction"):
            verify.validate(raw, manifest, trace)

    def test_unsupported_guest_image_is_rejected(self):
        raw, manifest, trace = fixtures()
        data = bytearray(raw)
        header_size = struct.unpack_from(">I", raw, 8)[0]
        data[header_size + 0x1000] ^= 0x01
        manifest["sha256"] = hashlib.sha256(data).hexdigest()
        with self.assertRaisesRegex(ValueError, "unexpected PPC"):
            verify.validate(bytes(data), manifest, trace)

    def test_nonsynthetic_title_cannot_claim_boot(self):
        raw, manifest, trace = fixtures()
        manifest["commercial_content"] = True
        with self.assertRaisesRegex(ValueError, "non-synthetic"):
            verify.validate(raw, manifest, trace)

if __name__ == "__main__":
    unittest.main()
