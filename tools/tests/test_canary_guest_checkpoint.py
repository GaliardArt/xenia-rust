import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
def load(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

extractor = load("extract_canary_guest_checkpoint")
instrument = load("instrument_canary_guest")

def rust_trace():
    return {
        "schema": "xenia.kernel.trace.v1",
        "fixture": extractor.FIXTURE,
        "revision": "a" * 40,
        "events": [
            {"domain": "loader", "event": "load_xex",
             "state": {"entry_point": 0x82001000, "imports": 0}},
            {"domain": "cpu", "event": "quantum",
             "state": {"thread": 1, "executed": 2,
                       "pc": 0x82001008, "gpr3": 42}}
        ]
    }

class GuestEvidenceTests(unittest.TestCase):
    def test_extraction_captures_real_logged_values(self):
        log = "XENIA_GUEST_RETURN entry_pc=82001000 gpr3=000000000000002A thread=4"
        canary, rust = extractor.extract(log, rust_trace(), "b" * 40)
        self.assertEqual(canary["events"], rust["events"])
        self.assertEqual(canary["capture"]["guest_thread"], 4)

    def test_missing_marker_is_not_success(self):
        with self.assertRaisesRegex(ValueError, "no real Canary"):
            extractor.extract("successful host process exit", rust_trace(), "b" * 40)

    def test_unrelated_entry_cannot_pass(self):
        with self.assertRaisesRegex(ValueError, "no real Canary"):
            extractor.extract("XENIA_GUEST_RETURN entry_pc=82002000 gpr3=000000000000002A thread=4",
                              rust_trace(), "b" * 40)

    def test_incorrect_value_is_a_real_difference(self):
        log = "XENIA_GUEST_RETURN entry_pc=82001000 gpr3=0000000000000000 thread=4"
        canary, rust = extractor.extract(log, rust_trace(), "b" * 40)
        self.assertNotEqual(canary["events"], rust["events"])

    def test_ambiguous_return_rejected(self):
        log = ("XENIA_GUEST_RETURN entry_pc=82001000 gpr3=000000000000002A thread=4\n" * 2)
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            extractor.extract(log, rust_trace(), "b" * 40)

    def test_instrumentation_anchor_required(self):
        self.assertIn("function->Call", instrument.ANCHOR)

if __name__ == "__main__":
    unittest.main()
