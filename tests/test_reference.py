"""Offline baseline for future output adapters. No network traffic."""
import unittest

def frame(patch):
    out = bytearray(512)
    used = set()
    for channel, value in patch:
        if channel in used or not 1 <= channel <= 512 or not 0 <= value <= 65535:
            raise ValueError
        used.add(channel)
        out[channel-1] = (value*255+32767)//65535
    return bytes(out)

class Reference(unittest.TestCase):
    def test_endpoints(self):
        self.assertEqual(frame([(1,65535),(512,32768)]), b'\xff'+bytes(510)+b'\x80')
    def test_invalid_patch(self):
        for case in [[(0,0)],[(513,0)],[(1,0),(1,1)],[(1,65536)]]:
            with self.assertRaises(ValueError):
                frame(case)
    def test_order(self):
        patch=[(i,i*2000) for i in range(1,25)]
        self.assertEqual(frame(patch),frame(reversed(patch)))


def frame16(patch):
    """Test helper: (coarse_channel, value16) fills coarse=high byte, fine=low byte."""
    out = bytearray(512)
    used = set()
    for coarse, value in patch:
        fine = coarse + 1
        if not 1 <= coarse <= 511 or not 0 <= value <= 65535:
            raise ValueError
        if coarse in used or fine in used:
            raise ValueError
        used.update((coarse, fine))
        out[coarse-1], out[fine-1] = value >> 8, value & 255
    return bytes(out)


class CoarseFine(unittest.TestCase):
    def test_vectors(self):
        for value, coarse, fine in [(0, 0, 0), (1, 0, 1), (255, 0, 255), (256, 1, 0),
                                    (0x1234, 0x12, 0x34), (65535, 255, 255)]:
            with self.subTest(value=value):
                out = frame16([(10, value)])
                self.assertEqual((out[9], out[10]), (coarse, fine))
                self.assertEqual(sum(out), coarse + fine)

    def test_last_pair_and_bounds(self):
        self.assertEqual(frame16([(511, 0xABCD)])[510:], b'\xab\xcd')
        for case in [[(0, 0)], [(512, 0)], [(1, 65536)], [(1, -1)]]:
            with self.assertRaises(ValueError):
                frame16(case)

    def test_overlap_rejected(self):
        for case in [[(1, 0), (1, 1)], [(1, 0), (2, 0)], [(2, 0), (1, 0)]]:
            with self.assertRaises(ValueError):
                frame16(case)

    def test_24_fixtures_order_independent(self):
        # 24 fixtures, 2 channels each, one 16-bit attribute per fixture.
        patch = [(1 + 2*i, (i + 1) * 2730) for i in range(24)]
        out = frame16(patch)
        for i, (ch, value) in enumerate(patch):
            self.assertEqual(out[ch-1] << 8 | out[ch], value)
        self.assertEqual(out[48:], bytes(464))
        self.assertEqual(out, frame16(reversed(patch)))
        self.assertEqual(out, frame16(patch))
