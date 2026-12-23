import os, sys, unittest
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from lumora.sacn import encode_data_packet, multicast_address

CID = bytes(range(1, 17))
DATA = bytes(i % 256 for i in range(512))


class Sacn(unittest.TestCase):
    def setUp(self):
        self.p = encode_data_packet(0x0102, DATA, CID, "Lumora", 150, 7, 0x40)

    def test_fields(self):
        p = self.p
        self.assertEqual(len(p), 638)
        self.assertEqual(p[0:2], b"\x00\x10")
        self.assertEqual(p[2:4], b"\x00\x00")
        self.assertEqual(p[4:16], b"ASC-E1.17\x00\x00\x00")
        self.assertEqual(p[16:18], b"\x72\x6e")
        self.assertEqual(p[18:22], b"\x00\x00\x00\x04")
        self.assertEqual(p[22:38], CID)
        self.assertEqual(p[38:40], b"\x72\x58")
        self.assertEqual(p[40:44], b"\x00\x00\x00\x02")
        self.assertEqual(p[44:107], b"Lumora" + bytes(57))
        self.assertEqual(p[107:108], b"\x00")
        self.assertEqual(p[108], 150)
        self.assertEqual(p[109:111], b"\x00\x00")
        self.assertEqual(p[111], 7)
        self.assertEqual(p[112], 0x40)
        self.assertEqual(p[113:115], b"\x01\x02")
        self.assertEqual(p[115:117], b"\x72\x0b")
        self.assertEqual(p[117], 0x02)
        self.assertEqual(p[118], 0xA1)
        self.assertEqual(p[119:123], b"\x00\x00\x00\x01")
        self.assertEqual(p[123:125], b"\x02\x01")
        self.assertEqual(p[125], 0)
        self.assertEqual(p[126:], DATA)

    def test_multicast(self):
        self.assertEqual(multicast_address(1), "239.255.0.1")
        self.assertEqual(multicast_address(0x0102), "239.255.1.2")
        self.assertEqual(multicast_address(63999), "239.255.249.255")

    def test_name_limits(self):
        encode_data_packet(1, DATA, CID, "a" * 63)
        for n in ("a" * 64, "é" * 32, 5):
            with self.assertRaises(ValueError):
                encode_data_packet(1, DATA, CID, n)

    def test_rejects(self):
        bad = [dict(universe=0), dict(universe=64000), dict(universe=True),
               dict(priority=201), dict(priority=-1), dict(sequence=256),
               dict(sequence=-1), dict(cid=CID[:15]), dict(cid="x" * 16),
               dict(data=DATA[:511]), dict(data=DATA + b"\0")]
        for kw in bad:
            a = dict(universe=1, data=DATA, cid=CID, source_name="x")
            a.update(kw)
            with self.subTest(kw=kw), self.assertRaises(ValueError):
                encode_data_packet(**a)
        with self.assertRaises(ValueError):
            multicast_address(0)

    def test_inputs_unchanged_and_deterministic(self):
        d = bytearray(DATA)
        a = encode_data_packet(1, d, CID, "x")
        with self.assertRaises(ValueError):
            encode_data_packet(0, d, CID, "x")
        self.assertEqual(d, DATA)
        self.assertEqual(a, encode_data_packet(1, d, CID, "x"))


if __name__ == "__main__":
    unittest.main()
