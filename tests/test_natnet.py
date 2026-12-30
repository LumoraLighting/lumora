import struct
import unittest
from unittest.mock import patch
from plugins.pixelmap import natnet
from plugins.pixelmap.pixelmap import FrameLease

RAW = dict(token="x",protocol="natnet",interface="127.0.0.1",sender="127.0.0.1",
           group="",port=1511,version="3.1")


def packet(number=1,valid=1):
    rows = struct.pack("<i8fH",7,1,2,3,0,0,0,1,.01,valid)
    end = struct.pack("<6Id3QHI",0,0,0,0,0,0,1.,1,2,3,0,0)
    body = struct.pack("<4I",number,0,0,1)+rows+end
    return struct.pack("<HH",7,len(body))+body


class NatNet(unittest.TestCase):
    def test_version_and_structure(self):
        with self.assertRaises(ValueError):
            natnet.request(dict(RAW,version="4.1"))
        data = packet()
        for i in range(len(data)):
            with self.assertRaises(ValueError):
                natnet.parse(data[:i],"3.1")
        self.assertEqual(natnet.parse(data,"3.1"),(1,{"7":[1.,2.,3.]}))

    @patch("plugins.pixelmap.psn.socket.socket")
    def test_sender_replay_and_loss(self,sock):
        receiver = natnet.Receiver(natnet.request(RAW),"x",["7"])
        peer = ("127.0.0.1",123)
        self.assertIsNone(receiver.feed(packet(),("127.0.0.2",123)))
        lease = FrameLease(lambda:"x","places",lambda value:value)
        lease.step(receiver.feed(packet(),peer),0)
        self.assertIsNone(receiver.feed(packet(),peer))
        self.assertIsNone(receiver.feed(packet(2,0),peer))
        self.assertTrue(lease.step({},2))
        receiver.close()
