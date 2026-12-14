"""Contract tests for the executable-trace comparator (no fabricated Canary runs)."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "compare_runtime_traces.py"
SPEC = importlib.util.spec_from_file_location("compare_runtime_traces", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)

def trace(events, fixture="synthetic-xex"):
    return {"schema": MODULE.SCHEMA, "fixture": fixture, "events": events}

def event(pc=4096):
    return {"domain": "cpu", "event": "trap", "state": {"pc": pc, "gpr": [1, 2]}}

class CompareTracesTest(unittest.TestCase):
    def test_exact_trace_matches(self):
        self.assertEqual(MODULE.compare(trace([event()]), trace([event()])), [])

    def test_state_difference_is_blocking(self):
        diffs = MODULE.compare(trace([event()]), trace([event(4100)]))
        self.assertEqual(len(diffs), 1)
        self.assertEqual(diffs[0]["path"], "$.events[0].state.pc")
        self.assertEqual(diffs[0]["classification"], "blocking")

    def test_exact_waiver_classifies_only_one_difference(self):
        path = "$.events[0].state.pc"
        diffs = MODULE.compare(trace([event()]), trace([event(4100)]),
                               {path: "known guest-PC adjustment, issue #123"})
        self.assertEqual(diffs[0]["classification"], "intentional")

    def test_stale_waiver_fails(self):
        with self.assertRaisesRegex(ValueError, "Stale waiver"):
            MODULE.compare(trace([event()]), trace([event()]),
                           {"$.events[0].state.pc": "should no longer be waived"})

    def test_event_order_and_missing_events_are_detected(self):
        diffs = MODULE.compare(trace([event(), event(4100)]), trace([event(4100)]))
        self.assertTrue(any(d["path"] == "$.events.length" for d in diffs))
        self.assertTrue(any(d["classification"] == "blocking" for d in diffs))

    def test_cli_requires_same_fixture(self):
        with tempfile.TemporaryDirectory() as d:
            a, b, out = (Path(d) / name for name in ("canary.json", "rust.json", "report.json"))
            a.write_text(json.dumps(trace([event()], "fixture-A")))
            b.write_text(json.dumps(trace([event()], "fixture-B")))
            self.assertEqual(MODULE.main([
                "--canary", str(a), "--rust", str(b), "--report", str(out)
            ]), 2)
            self.assertFalse(out.exists())

if __name__ == "__main__":
    unittest.main()
