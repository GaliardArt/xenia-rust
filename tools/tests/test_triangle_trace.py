import sys
from pathlib import Path
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from verify_xsdk_triangle_trace import classify, verify_xex


def trace(mode=4, pitch=128, primitive=4, count=3):
    # Unit fixtures ONLY, never evidence of guest rasterization.
    return (
        f"probe-title: gpu first-draw state raw=0x00030084 "
        f"mode=0x{mode:08X} surface=0x{pitch:08X} "
        "color=0x00000000 mask=0x0000000F program=0x00000000\n"
        f"probe-title: gpu pending draw type={primitive} index_count={count} "
        "index_size_bytes=2 source=AutoIndex major_mode_explicit=false viz_token=None\n"
    )


class GuestTargetClassification(unittest.TestCase):
    def test_positive_is_only_candidate(self):
        result = classify(trace())
        self.assertEqual(result.status, "CANDIDATE")
        self.assertEqual(result.surface_pitch, 128)
        self.assertIn("NOT PROVEN", result.reason)

    def test_missing_pitch_fails(self):
        self.assertEqual(classify(trace(pitch=0)).status, "BLOCKED")

    def test_copy_mode_fails(self):
        self.assertEqual(classify(trace(mode=6)).status, "BLOCKED")

    def test_point_fails(self):
        self.assertEqual(classify(trace(primitive=1, count=1)).status, "BLOCKED")

    def test_missing_guest_snapshot_fails(self):
        self.assertEqual(classify("").status, "BLOCKED")
        self.assertEqual(classify(trace().splitlines()[0]).status, "BLOCKED")

    def test_xex_header_required(self):
        with tempfile.TemporaryDirectory() as root:
            binary = Path(root) / "triangle.xex"
            binary.write_bytes(b"MZ" + bytes(100))
            with self.assertRaises(ValueError):
                verify_xex(binary)
            binary.write_bytes(b"XEX2" + bytes(100))
            self.assertEqual(len(verify_xex(binary)), 64)


if __name__ == "__main__":
    unittest.main()
