"""Ensure the Canary CPU test executes EXACT PPC bytes from the shared XEX."""
import importlib.util
import json
from pathlib import Path
import struct
import tempfile
import unittest

TOOLS = Path(__file__).resolve().parents[1]

def load(name):
    spec = importlib.util.spec_from_file_location(name, TOOLS / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

gen = load("generate_synthetic_xex")
prep = load("prepare_canary_cpu_fixture")

class HeadlessCanaryCpuFixtureTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.fixture = self.root / "fixture.xex"
        self.manifest = self.root / "manifest.json"
        self.checkout = self.root / "canary"
        (self.checkout / "src/xenia/cpu/ppc/testing").mkdir(parents=True)
        payload = gen.generate()
        import hashlib
        self.fixture.write_bytes(payload)
        self.manifest.write_text(json.dumps({
            "fixture": prep.XEX_ID,
            "sha256": hashlib.sha256(payload).hexdigest(),
        }), encoding="utf-8")

    def test_cpu_bytes_copied_from_xex(self):
        prep.prepare(self.fixture, self.checkout, self.manifest)
        xex = self.fixture.read_bytes()
        off = struct.unpack_from(">I", xex, 8)[0] + 0x1000
        target = self.checkout / "src/xenia/cpu/ppc/testing/bin/instr_synthetic_canary.bin"
        self.assertEqual(target.read_bytes(), xex[off:off+12])
        self.assertEqual(struct.unpack(">III", target.read_bytes()), prep.OPS)
        asm = (self.checkout / "src/xenia/cpu/ppc/testing/instr_synthetic_canary.s")
        self.assertIn("REGISTER_OUT r3 0x000000000000002A", asm.read_text())

    def test_reject_modified_xex(self):
        self.fixture.write_bytes(self.fixture.read_bytes() + b"x")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            prep.prepare(self.fixture, self.checkout, self.manifest)

    def test_reject_modified_ppc_bytes_with_matching_digest(self):
        data = bytearray(self.fixture.read_bytes())
        start = struct.unpack_from(">I", data, 8)[0]
        data[start + 0x1000] = 0x60  # Modify the actual PPC opcode.
        self.fixture.write_bytes(data)
        import hashlib
        self.manifest.write_text(json.dumps({
            "fixture": prep.XEX_ID,
            "sha256": hashlib.sha256(data).hexdigest(),
        }), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "instruction stream"):
            prep.prepare(self.fixture, self.checkout, self.manifest)

    def test_reject_wrong_entry_header(self):
        data = bytearray(self.fixture.read_bytes())
        struct.pack_into(">I", data, 36, 0x80000000)
        self.fixture.write_bytes(data)
        import hashlib
        self.manifest.write_text(json.dumps({
            "fixture": prep.XEX_ID,
            "sha256": hashlib.sha256(data).hexdigest(),
        }), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "entrypoint"):
            prep.prepare(self.fixture, self.checkout, self.manifest)

if __name__ == "__main__":
    unittest.main()
