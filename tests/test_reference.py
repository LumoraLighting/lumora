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
