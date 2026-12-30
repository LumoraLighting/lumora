"""Synthetic PSN v2 packets, parser/reassembly and explicit source lifecycle."""
import struct
import socket
import sys
import unittest
from unittest.mock import patch

from plugins.pixelmap import psn
from plugins.pixelmap.pixelmap import Session, make_plan

SENDER = ("127.0.0.1", 41234)
TOKEN = "a" * 32


def chunk(kind, value, nested=False):
    return struct.pack("<HH", kind, len(value) | (0x8000 if nested else 0)) + value


def tracker(marker, pos, validity=1.0, extra=b""):
    data = b"" if pos is None else chunk(0, struct.pack("<fff", *pos))
    if validity is not None:
        data += chunk(3, struct.pack("<f", validity))
    return chunk(marker, data + extra, True)


def data(frame, timestamp, count, *trackers, major=2):
    header = chunk(0, struct.pack("<QBBBB", timestamp, major, 2, frame, count))
    return chunk(0x6755, header + chunk(1, b"".join(trackers), True), True)


class TestPSN(unittest.TestCase):
    def test_parser_positions_validity_and_unknown_chunks(self):
        # Literal header matches the published little-endian v2 data scheme.
        raw = data(7, 100, 1, tracker(201, (1, 2, 3), extra=chunk(55, b"other")),
                   tracker(202, (4, 5, 6), 0), tracker(203, (7, 8, 9), None))
        self.assertEqual(raw[:2], b"\x55\x67")
        self.assertEqual(psn.read_data(raw), (100, 7, 1,
                    {201: (1., 2., 3.), 202: None, 203: (7., 8., 9.)}))
        for invalid in (float("nan"), float("inf"), -1, 2):
            self.assertIsNone(psn.read_data(data(8, 101, 1, tracker(1, (0,0,0), invalid)))[3][1])
        self.assertIsNone(psn.read_data(data(8, 101, 1, tracker(1, (float("nan"),0,0))))[3][1])
        self.assertIsNone(psn.read_data(chunk(0x6756, b"", True)))
        for malformed in (raw[:-1], raw+b"x", b"\x55\x67\x00", data(1,1,1,major=1),
                          data(1,1,0), data(1,1,65), data(1,1,1,tracker(1,(0,0,0)),tracker(1,(1,1,1)))):
            with self.assertRaises(ValueError):
                psn.read_data(malformed)

    def test_frame_parts_out_of_order_duplicate_wrap_and_sender_pin(self):
        reader = psn.PSNFrames(TOKEN, SENDER[0], ("201", "202"), "b"*32)
        late = data(255, 101, 2, tracker(202,(4,5,6)))
        early = data(255, 100, 2, tracker(201,(1,2,3)))
        self.assertIsNone(reader.feed(late, ("127.0.0.2", 41234), 0))
        self.assertIsNone(reader.feed(late, SENDER, 0))
        self.assertIsNone(reader.feed(late, SENDER, .01))
        self.assertIsNone(reader.feed(early, ("127.0.0.1", 12), .02))
        first = reader.feed(early, SENDER, .03)
        self.assertEqual(first["seq"], 0)
        self.assertEqual(first["places"], [["201",1,2,3],["202",4,5,6]])
        self.assertIsNone(reader.feed(early, SENDER, .04))
        self.assertIsNone(reader.feed(data(0, 98, 1, tracker(201,(1,2,3))), SENDER,.05))
        wrapped = reader.feed(data(0, 110, 1, tracker(201,(2,3,4)),tracker(202,(5,6,7))), SENDER,.06)
        self.assertEqual(wrapped["seq"], 1)
        self.assertEqual(wrapped["places"][0], ["201",2,3,4])
        # Remote sender restart/reset does not revive or replace the source.
        self.assertIsNone(reader.feed(data(1, 1, 1, tracker(201,(0,0,0))), SENDER,.07))

    def test_partial_frames_never_mix_and_invalid_selected_marker(self):
        reader = psn.PSNFrames(TOKEN, SENDER[0], ("201","202"))
        self.assertIsNone(reader.feed(data(5,100,2,tracker(201,(1,0,0))),SENDER,0))
        self.assertIsNone(reader.feed(data(6,110,2,tracker(202,(2,0,0))),SENDER,.04))
        self.assertIsNone(reader.feed(data(5,101,2,tracker(202,(1,0,0))),SENDER,.05))
        # Late second part after the assembly window cannot form a full frame.
        self.assertIsNone(reader.feed(data(6,111,2,tracker(201,(2,0,0))),SENDER,.3))
        invalid = reader.feed(data(7,120,1,tracker(201,(3,0,0)),tracker(202,(4,0,0),0)),SENDER,.31)
        self.assertEqual(invalid["places"], [["201",3,0,0]])
        # No missing-coordinate data carried over from prior frame.
        missing = reader.feed(data(8,130,1,tracker(202,None)),SENDER,.32)
        self.assertEqual(missing["places"], [])
        self.assertIsNone(reader.feed(data(9,140,2,tracker(201,(0,0,0))),SENDER,.33))
        self.assertIsNone(reader.feed(data(9,141,2,tracker(201,(1,0,0))),SENDER,.34))

    def test_session_requires_explicit_psn_and_releases_on_hidden_marker(self):
        class FakeReceiver:
            def __init__(self):
                self.address = None
                self.decoder = None
                self.packets = []
                self.time = 0
            def configure_psn(self, spec, token, ids):
                key = (spec, token, ids)
                if self.address != key:
                    self.address = key
                    self.decoder = psn.PSNFrames(token, spec.sender, ids)
            def poll(self):
                results = [self.decoder.feed(raw, SENDER, self.time) for raw in self.packets]
                self.packets = []
                return [frame for frame in results if frame is not None]
            def close(self):
                self.address = self.decoder = None
                self.packets = []

        receiver = FakeReceiver()
        session = Session(receiver=receiver)
        rig = [{"number":1,"id":"pixel","attributes":["red","green","blue"]}]
        mapping = {"strips":[{"targets":[{"id":"pixel"}],"follow":{"center":[0,0,0],"span":2}}],
                   "layers":[{"kind":"gradient","axis":"x","a":[1,0,0,0],"b":[0,0,1,0]}],
                   "tracking":{"pixel":"201"},
                   "tracking_transform":{"axes":[-3,1,2],"offset":[.5,0,0]}}
        settings = {"mapping":mapping}
        _,_,status = session.step(settings,rig,0)
        self.assertIsNone(receiver.address)
        source = status["tracking"]
        request = {"token":source["token"],"protocol":"psn","port":56565,
                   "interface":"127.0.0.1","sender":"127.0.0.1","group":""}
        settings["_session_tracking"] = request
        _,_,status = session.step(settings,rig,.1)
        self.assertEqual(status["tracking"]["protocol"],"psn")
        receiver.packets = [data(1,100,1,tracker(201,(0,0,1.5)))]
        _,_,status = session.step(settings,rig,.2)
        self.assertTrue(status["tracking"]["ready"])
        self.assertFalse(status["armed"])
        settings["_session_arm"] = status["arm"]
        _,wanted,status = session.step(settings,rig,.3)
        self.assertTrue(status["armed"])
        self.assertEqual(wanted["pixel","red"],65535)
        session.accepted(wanted)
        receiver.packets = [data(2,110,1,tracker(201,(0,0,-.5)))]
        _,wanted,status = session.step(settings,rig,.4)
        self.assertEqual(wanted["pixel","blue"],65535)
        session.accepted(wanted)
        receiver.packets = [data(3,120,1,tracker(201,(0,0,-.5),0))]
        change,wanted,status = session.step(settings,rig,.5)
        self.assertFalse(status["armed"])
        self.assertIsNone(receiver.address)
        self.assertEqual(wanted,{})
        self.assertEqual(len(change["Set"]["gone"]),3)
        self.assertNotEqual(status["tracking"]["token"],source["token"])
        _,_,status = session.step(settings,rig,.6)
        self.assertIsNone(receiver.address)

    def test_multicast_membership_uses_explicit_interface(self):
        spec = psn.PSNConfig(56565,"10.20.30.40","10.20.30.41","236.10.10.10")
        with patch("plugins.pixelmap.psn.socket.socket") as make_socket:
            sock = make_socket.return_value
            receiver = psn.PSNReceiver(spec,TOKEN,("201",))
            sock.bind.assert_called_once_with(("" if sys.platform=="win32" else spec.group,spec.port))
            sock.setsockopt.assert_any_call(socket.IPPROTO_IP,socket.IP_ADD_MEMBERSHIP,
                                           socket.inet_aton(spec.group)+socket.inet_aton(spec.interface))
            receiver.close()
            sock.close.assert_called_once()

    def test_strict_settings_markers_and_transform(self):
        config = {"token":TOKEN,"protocol":"psn","port":56565,
                  "interface":"127.0.0.1","sender":"127.0.0.1","group":"236.10.10.10"}
        self.assertEqual(psn.request(config).group,"236.10.10.10")
        for key,value in (("interface","0.0.0.0"),("sender","236.1.1.1"),("group","10.0.0.1"),("port",0)):
            with self.assertRaises(ValueError):
                psn.request({**config,key:value})
        for marker in ("01","-1","65536","marker-201",""):
            with self.assertRaises(ValueError):
                psn.marker_number(marker)
        self.assertEqual(psn.marker_number("0"),0)
        self.assertEqual(psn.marker_number("65535"),65535)
        rig = [{"number":1,"id":"pixel","attributes":["red","green","blue"]}]
        mapping = {"strips":[{"targets":[{"id":"pixel"}],"follow":{"center":[0,0,0],"span":2}}],
                   "layers":[{"kind":"solid","a":[1,0,0,0]}],"tracking":{"pixel":"201"}}
        for transform in ({"axes":[1,1,2]},{"axes":[0,2,3]},{"offset":[0,0,float("inf")]}):
            with self.assertRaises(ValueError):
                make_plan({**mapping,"tracking_transform":transform},rig)


if __name__ == "__main__":
    unittest.main()


class Output(unittest.TestCase):
    def test_off_dry_loopback_and_no_echo(self):
        sender = psn.Sender()
        self.addCleanup(sender.close)
        desk = {"lamp":(1.,2.,3.)}
        with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as receiver:
            receiver.bind(("127.0.0.1",0))
            receiver.settimeout(.3)
            raw = dict(token=TOKEN,enabled=True,interface="127.0.0.1",destination="127.0.0.1",
                       port=receiver.getsockname()[1],markers={"lamp":"7"})
            self.assertFalse(sender.step(None,TOKEN,desk,{},True))
            self.assertFalse(sender.step(raw,TOKEN,desk,{},False))
            self.assertFalse(sender.step(raw,TOKEN,desk,{"lamp":"7"},True))
            self.assertIsNone(sender.socket)
            self.assertTrue(sender.step(raw,TOKEN,desk,{},True))
            packet,peer = receiver.recvfrom(1500)
            self.assertEqual(peer[0],"127.0.0.1")
            self.assertEqual(psn.read_data(packet)[3],{7:(1.,2.,3.)})
            self.assertFalse(sender.step(raw,TOKEN,None,{},True))
            self.assertIsNone(sender.socket)
