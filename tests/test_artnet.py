import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.artnet import encode_artdmx, universe_to_port_address


class ArtNet(unittest.TestCase):
    def test_header_literal(self):
        data = bytes(range(256)) * 2
        p = encode_artdmx(data, 0x1234, sequence=7, physical=3)
        self.assertEqual(len(p), 530)
        self.assertEqual(p[0:8], bytes.fromhex("4172742d4e657400"))
        self.assertEqual(p[8:10], bytes.fromhex("0050"))    # opcode 0x5000 little-endian
        self.assertEqual(p[10:12], bytes.fromhex("000e"))   # version 14 big-endian
        self.assertEqual(p[12], 7)
        self.assertEqual(p[13], 3)
        self.assertEqual(p[14:16], bytes.fromhex("3412"))   # port address little-endian
        self.assertEqual(p[16:18], bytes.fromhex("0200"))   # length 512 big-endian
        self.assertEqual(p[18:], data)

    def test_zero_frame_literal(self):
        p = encode_artdmx(bytes(512), 0)
        self.assertEqual(p, bytes.fromhex("4172742d4e657400" "0050" "000e" "00" "00" "0000" "0200") + bytes(512))

    def test_max_values(self):
        p = encode_artdmx(b"\xff" * 512, 0x7FFF, 255, 255)
        self.assertEqual(p[12:18], bytes.fromhex("ffffff7f0200"))

    def test_bytearray_accepted(self):
        self.assertEqual(len(encode_artdmx(bytearray(512), 1)), 530)

    def test_rejects(self):
        ok = bytes(512)
        for args in [(bytes(511), 0), (bytes(513), 0), (ok, -1), (ok, 0x8000),
                     (ok, 0, 256), (ok, 0, -1), (ok, 0, 0, 256), (ok, 0, 0, -1)]:
            with self.assertRaises(ValueError):
                encode_artdmx(*args)
        for args in [("x" * 512, 0), (ok, 1.0), (ok, True), (ok, 0, "1"), (ok, 0, 0, None)]:
            with self.assertRaises(TypeError):
                encode_artdmx(*args)

    def test_input_unchanged(self):
        d = bytearray(range(256)) * 2
        before = bytes(d)
        encode_artdmx(d, 5)
        self.assertEqual(bytes(d), before)
        with self.assertRaises(ValueError):
            encode_artdmx(d, 0x8000)
        self.assertEqual(bytes(d), before)

    def test_universe_conversion(self):
        self.assertEqual(universe_to_port_address(1), 0)
        self.assertEqual(universe_to_port_address(2), 1)
        self.assertEqual(universe_to_port_address(32768), 0x7FFF)
        self.assertEqual(universe_to_port_address(0, offset=0), 0)
        self.assertEqual(universe_to_port_address(5, offset=0), 5)
        with self.assertRaises(ValueError):
            universe_to_port_address(0)
        with self.assertRaises(ValueError):
            universe_to_port_address(32769)
        with self.assertRaises(TypeError):
            universe_to_port_address("1")


if __name__ == "__main__":
    unittest.main()
