"""Regression tests for the exact synthetic title supplied to both emulators."""
import hashlib
import importlib.util
from pathlib import Path
import struct
import unittest

PATH = Path(__file__).resolve().parents[1] / "generate_synthetic_xex.py"
SPEC = importlib.util.spec_from_file_location("generate_synthetic_xex", PATH)
GENERATOR = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(GENERATOR)

class SyntheticXexFixtureTest(unittest.TestCase):
    def test_deterministic_fixture(self):
        self.assertEqual(GENERATOR.generate(), GENERATOR.generate())
        self.assertEqual(hashlib.sha256(GENERATOR.generate()).hexdigest(),
                         hashlib.sha256(GENERATOR.generate()).hexdigest())

    def test_canary_requires_complete_mz_magic(self):
        image = GENERATOR.generate()
        payload_start = struct.unpack_from(">I", image, 8)[0]
        self.assertEqual(image[payload_start:payload_start + 4],
                         bytes((0x4D, 0x5A, 0x90, 0x00)))

    def test_module_is_executable_title(self):
        image = GENERATOR.generate()
        self.assertEqual(image[:4], b"XEX2")
        self.assertEqual(struct.unpack_from(">I", image, 4)[0] & 1, 1)

    def test_canary_entry_point_optional_header(self):
        image = GENERATOR.generate()
        count = struct.unpack_from(">I", image, 20)[0]
        self.assertEqual(count, 2)
        options = {
            struct.unpack_from(">I", image, 24 + 8 * i)[0]:
            struct.unpack_from(">I", image, 28 + 8 * i)[0]
            for i in range(count)
        }
        self.assertEqual(options[0x00010100], 0x82001000)
        self.assertIn(0x000003FF, options)

    def test_ppc_program_has_bounded_return_tail(self):
        image = GENERATOR.generate()
        payload_start = struct.unpack_from(">I", image, 8)[0]
        instructions = struct.unpack_from(">III", image, payload_start + 0x1000)
        self.assertEqual(instructions,
                         (0x3860002A, 0x60000000, 0x4E800020))

    def test_guest_page_size_flags_match_canary_xex_heap(self):
        image = GENERATOR.generate()
        security = struct.unpack_from(">I", image, 16)[0]
        flags = struct.unpack_from(">I", image, security + 0x10C)[0]
        self.assertEqual(flags & 0x1000_0000, 0)
        self.assertEqual(flags & 0x0000_0400, 0x0000_0400)

    def test_page_descriptor_matches_canary_x64_layout(self):
        image = GENERATOR.generate()
        security = struct.unpack_from(">I", image, 16)[0]
        descriptor = struct.unpack_from(">I", image, security + 0x184)[0]
        # Canary swaps the descriptor to a host uint32 and reads bitfields:
        # low 4 bits = section type, high 28 bits = page count.
        self.assertEqual(descriptor & 0xF, 1)  # XEX_SECTION_CODE
        self.assertEqual(descriptor >> 4, 1)  # One 64 KiB page.
        self.assertEqual((descriptor >> 4) * 0x10000, 0x10000)
        self.assertNotEqual((descriptor >> 4) * 0x10000 & 0xFFFFFFFF, 0)

    def test_expected_image_bounds_and_security_records(self):
        image = GENERATOR.generate()
        start = struct.unpack_from(">I", image, 8)[0]
        security = struct.unpack_from(">I", image, 16)[0]
        self.assertEqual(len(image) - start, 0x10000)
        self.assertEqual(struct.unpack_from(">I", image, security + 4)[0],
                         0x10000)
        self.assertEqual(struct.unpack_from(">I", image, security + 0x110)[0],
                         0x82000000)

if __name__ == "__main__":
    unittest.main()
