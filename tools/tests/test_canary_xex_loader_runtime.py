"""Validation tests for actual Canary XEX loader runtime checkpoint."""
import importlib.util
from pathlib import Path
import unittest

PATH = Path(__file__).resolve().parents[1] / "extract_canary_xex_loader_checkpoint.py"
spec = importlib.util.spec_from_file_location("extract_canary_xex_loader_checkpoint", PATH)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

GOOD_LOG = (
    "XENIA_XEX_LOADED base=82000000 entry_pc=82001000 "
    "op0=3860002A op1=60000000 op2=4E800020\n"
)

def probe(**overrides):
    result = {"probe_mode": "xex-loader", "status": "exited_zero",
              "exit_code": 0, "actual_canary_executable_invoked": True}
    result.update(overrides)
    return result

def rust():
    return {
        "schema": "xenia.kernel.trace.v1",
        "fixture": "synthetic-ppc-li42-nop-return-v1",
        "revision": "a" * 40,
        "events": [
            {"domain": "loader", "state": {"entry_point": 0x82001000, "imports": 0}},
            {"domain": "cpu", "state": {"pc": 0x82001008, "gpr3": 42}},
        ],
    }

class CanaryXexLoaderTraceTests(unittest.TestCase):
    def test_real_checkpoint_matches_expected_rust_image(self):
        a, b = mod.extract(GOOD_LOG, probe(), rust(), "b" * 40)
        self.assertEqual(a["events"], b["events"])

    def test_absent_checkpoint_fails(self):
        with self.assertRaisesRegex(ValueError, "exactly one"):
            mod.extract("Canary process opened", probe(), rust(), "b" * 40)

    def test_duplicated_checkpoint_fails(self):
        with self.assertRaisesRegex(ValueError, "exactly one"):
            mod.extract(GOOD_LOG * 2, probe(), rust(), "b" * 40)

    def test_canary_zero_size_protection_error_is_blocking(self):
        log = ("!> BaseHeap::Protect failed due to zero size\n" + GOOD_LOG)
        with self.assertRaisesRegex(ValueError, "zero-sized"):
            mod.extract(log, probe(), rust(), "b" * 40)

    def test_process_crash_cannot_be_misclassified(self):
        with self.assertRaisesRegex(ValueError, "did not complete"):
            mod.extract(GOOD_LOG, probe(status="exited_nonzero", exit_code=4),
                        rust(), "b" * 40)

    def test_real_different_canary_opcode_is_not_silently_rewritten(self):
        bad = GOOD_LOG.replace("3860002A", "3860002B")
        a, b = mod.extract(bad, probe(), rust(), "b" * 40)
        self.assertNotEqual(a["events"], b["events"])

    def test_rust_loader_inconsistency_fails(self):
        events = rust()
        events["events"][0]["state"]["imports"] = 1
        with self.assertRaisesRegex(ValueError, "unhandled imports"):
            mod.extract(GOOD_LOG, probe(), events, "b" * 40)

if __name__ == "__main__":
    unittest.main()
