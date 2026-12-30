import struct
import unittest
from plugins.pixelmap import osc_tracking as osc
from plugins.pixelmap.pixelmap import FrameLease

RAW = dict(token="x",protocol="osc",interface="127.0.0.1",sender="127.0.0.1",
           group="",port=9000,pattern="/tracker/{id}/xyz")


def message(marker):
    def field(s):
        return s+bytes(4-len(s)%4)
    return field(f"/tracker/{marker}/xyz".encode())+field(b",fff")+struct.pack(">fff",1,2,3)


class Tracking(unittest.TestCase):
    def test_patterns_and_broken(self):
        for pattern in ("no","/bad{id}","/{id}/{id}","/*/{id}"):
            with self.assertRaises(ValueError):
                osc.request(dict(RAW,pattern=pattern))
        frames = osc.Frames(osc.request(RAW),"x",["lamp"])
        packet = message("lamp")
        sender = ("127.0.0.1",4000)
        self.assertIsNone(frames.feed(packet,("127.0.0.2",4000),0))
        for bad in (packet[:-1],packet+b"x",b"bad",message("other"),packet[:-4]+struct.pack(">f",float("nan"))):
            self.assertIsNone(frames.feed(bad,sender,0))
        self.assertEqual(frames.feed(packet,sender,0)["places"],[["lamp",1,2,3]])

    def test_whole_frame_and_expiry(self):
        frames = osc.Frames(osc.request(RAW),"x",["1","2"])
        sender = ("127.0.0.1",4000)
        self.assertIsNone(frames.feed(message("1"),sender,0))
        self.assertIsNone(frames.feed(message("2"),sender,1))
        lease = FrameLease(lambda:"x","places",lambda rows:rows)
        lease.step(frames.feed(message("1"),sender,1.1),1.1)
        self.assertEqual(len(lease.frame),2)
        self.assertTrue(lease.step({},3))
        self.assertIsNone(lease.frame)
