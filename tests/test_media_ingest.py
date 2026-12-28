"""Synthetic loopback media transport; no real media, external service or DMX."""
import base64
import os
from pathlib import Path
import subprocess
import sys
import socket
import time
import unittest
from plugins.pixelmap import media_ingest as media
from plugins.pixelmap.pixelmap import Session, make_plan

TOKEN = "a" * 32
PUBLISHER = "b" * 32
GREEN = (1, 1, bytes([0,255,0,255]))
RED = (1, 1, bytes([255,0,0,255]))
RIG = [{"id":"rgb", "number":1, "kind":"RGB", "attributes":["red","green","blue"]}]
MAPPING = {"strips":[{"targets":[{"id":"rgb"}]}], "layers":[{"kind":"stream"}], "stream_input":"tcp"}


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def await_poll(fn):
    for _ in range(50):
        result = fn()
        if result:
            return result
        time.sleep(.005)
    raise AssertionError("Timed out waiting for synthetic loopback frame")


class DecoderTests(unittest.TestCase):
    def test_fragmented_header_payload_and_coalesced_records(self):
        decoder = media.Decoder(TOKEN)
        high = (256,256,bytes(range(256))*1024)
        wire = media.encode_frame(TOKEN,PUBLISHER,4,high)
        self.assertEqual(decoder.feed(wire[:7]), [])
        self.assertEqual(decoder.feed(wire[7:media.HEADER.size]), [])
        self.assertTrue(decoder.authenticated)
        self.assertEqual(decoder.feed(wire[media.HEADER.size:-3]), [])
        frames = decoder.feed(wire[-3:]+media.encode_frame(TOKEN,PUBLISHER,5,RED))
        self.assertEqual([f["seq"] for f in frames], [4,5])
        self.assertEqual(frames[0]["raster"], high)
        self.assertEqual(frames[1]["raster"], RED)
        self.assertFalse(decoder.buffer)

    def test_reject_wrong_token_dimensions_sequence_and_owner(self):
        decoder = media.Decoder(TOKEN)
        with self.assertRaises(ValueError):
            decoder.feed(media.encode_frame("c"*32,PUBLISHER,0,GREEN))
        self.assertFalse(decoder.authenticated)
        for w,h in ((0,1),(257,1),(1,257)):
            decoder = media.Decoder(TOKEN)
            with self.assertRaises(ValueError):
                decoder.feed(media.HEADER.pack(media.MAGIC, bytes.fromhex(TOKEN), bytes.fromhex(PUBLISHER),0,w,h))
            self.assertTrue(decoder.authenticated)
        for publisher,seq in ((PUBLISHER,0),("c"*32,1),(PUBLISHER,2**53)):
            decoder = media.Decoder(TOKEN)
            decoder.feed(media.encode_frame(TOKEN,PUBLISHER,0,GREEN))
            raw = media.HEADER.pack(media.MAGIC, bytes.fromhex(TOKEN), bytes.fromhex(publisher),seq,1,1)+GREEN[2]
            with self.assertRaises(ValueError):
                decoder.feed(raw)
        with self.assertRaises(ValueError):
            media.encode_frame(TOKEN,PUBLISHER,0,(256,256,b"wrong"))
        with self.assertRaises(ValueError):
            media.Decoder(TOKEN).feed(b"x"*(media.MAX_RECORD+media.MAX_READ+1))
        with self.assertRaises(ValueError):
            media.Decoder(TOKEN).feed(b"".join(media.encode_frame(TOKEN,PUBLISHER,i,GREEN) for i in range(9)))


class SenderTests(unittest.TestCase):
    def test_reference_sender_reads_raw_frames_and_emits_valid_protocol(self):
        script = Path(__file__).resolve().parents[1] / "tools" / "pixelmap-send-rgba.py"
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0));listener.listen(1);listener.settimeout(2)
            port = listener.getsockname()[1]
            result = subprocess.run([sys.executable,str(script),"--port",str(port),"--width","2",
                                     "--height","1","--fps","30","--frames","2"],input=GREEN[2]*2+RED[2]*2,
                                    env={**os.environ,"LUMORA_MEDIA_TOKEN":TOKEN},capture_output=True,timeout=5)
            self.assertEqual(result.returncode,0,result.stderr.decode())
            self.assertNotIn(TOKEN.encode(),result.stdout+result.stderr)
            client,_ = listener.accept()
            with client:
                client.settimeout(2);raw=bytearray()
                while True:
                    data=client.recv(4096)
                    if not data:break
                    raw.extend(data)
            frames=media.Decoder(TOKEN).feed(raw)
            self.assertEqual([f["seq"] for f in frames],[0,1])
            self.assertEqual([f["raster"] for f in frames],[(2,1,GREEN[2]*2),(2,1,RED[2]*2)])


class NativeSessionTests(unittest.TestCase):
    def setUp(self):
        self.receiver = media.Receiver()
        self.session = Session(media_receiver=self.receiver)
        self.settings = {"mapping":MAPPING}
        self.addCleanup(self.session.close)
        _, _, self.status = self.session.step(self.settings,RIG,0.)
        self.port = free_port()

    def step(self, seconds):
        message, wanted, status = self.session.step(self.settings,RIG,seconds)
        self.status = status
        self.session.accepted(wanted)
        return message, wanted, status

    def start(self, seconds=.01):
        self.settings["_session_media_receiver"] = {"token":self.status["source"]["token"],"port":self.port}
        _,_,status=self.step(seconds)
        self.assertEqual(status["source"]["port"], self.port)
        self.assertEqual(self.receiver.socket.getsockname(), ("127.0.0.1",self.port))
        return status["source"]["token"]

    def connect(self):
        sock=socket.create_connection(("127.0.0.1",self.port),timeout=1)
        self.addCleanup(sock.close)
        return sock

    def wait_ready(self, seconds):
        def check():
            _, _, status = self.step(seconds)
            return status if status["source"]["ready"] else None
        return await_poll(check)

    def test_native_full_frame_arm_browser_ignored_disconnect_and_recovery(self):
        self.assertIsNone(self.receiver.socket)
        token=self.start()
        # Browser publisher cannot bypass the chosen native transport.
        self.settings["_session_frame"]={"token":token,"publisher":PUBLISHER,"seq":0,
            "raster":{"width":1,"height":1,"rgba":base64.b64encode(RED[2]).decode()}}
        self.settings["_session_arm"]=self.status["arm"]
        _,wanted,status=self.step(.02)
        self.assertFalse(wanted);self.assertFalse(status["source"]["ready"])
        sock=self.connect()
        raw=media.encode_frame(token,PUBLISHER,0,(256,256,GREEN[2]*(256*256)))
        sock.sendall(raw[:8192]);self.step(.03);self.assertFalse(self.status["source"]["ready"])
        sock.sendall(raw[8192:]);status=self.wait_ready(.04)
        self.assertEqual(status["source"]["size"],[256,256]);self.assertFalse(status["armed"])
        self.settings["_session_arm"]=status["arm"]
        _,wanted,status=self.step(.05)
        self.assertEqual(wanted,{("rgb","red"):0,("rgb","green"):65535,("rgb","blue"):0})
        self.assertTrue(status["armed"])
        sock.sendall(media.encode_frame(token,PUBLISHER,1,RED))
        await_poll(lambda: self.step(.06)[1].get(("rgb","red"))==65535)
        sock.close()
        released=await_poll(lambda: (lambda result: result if not result[2]["source"]["ready"] else None)(self.step(.07)))
        self.assertEqual(len(released[0]["Set"]["gone"]),3)
        self.assertFalse(released[2]["armed"]);self.assertIsNone(self.receiver.socket)
        self.assertNotEqual(token,released[2]["source"]["token"])
        # A stale receiver command and arm cannot restart anything.
        self.step(.08);self.assertIsNone(self.receiver.socket)
        token2=self.start(.09);self.assertNotEqual(token,token2)
        sock2=self.connect();sock2.sendall(media.encode_frame(token2,PUBLISHER,0,GREEN))
        self.assertFalse(self.wait_ready(.1)["armed"])

    def test_expiry_duplicate_and_explicit_stop_close_receiver(self):
        token=self.start();sock=self.connect();sock.sendall(media.encode_frame(token,PUBLISHER,0,GREEN))
        self.wait_ready(.1);self.settings["_session_arm"]=self.status["arm"];self.step(.2)
        message,wanted,status=self.step(1.36)
        self.assertIsNone(self.receiver.socket);self.assertFalse(wanted);self.assertEqual(len(message["Set"]["gone"]),3)
        self.assertIn("expired",status["source"]["error"])
        token=self.start(1.4);sock2=self.connect();sock2.sendall(media.encode_frame(token,PUBLISHER,0,RED));self.wait_ready(1.5)
        self.settings["_session_arm"]=self.status["arm"];self.step(1.6)
        sock2.sendall(media.encode_frame(token,PUBLISHER,0,RED))
        result=await_poll(lambda:(lambda r:r if not r[2]["source"]["ready"] else None)(self.step(1.7)))
        self.assertEqual(len(result[0]["Set"]["gone"]),3);self.assertIsNone(self.receiver.socket)
        token=self.start(1.8);sock3=self.connect();sock3.sendall(media.encode_frame(token,PUBLISHER,0,GREEN));self.wait_ready(1.9)
        self.settings["_session_arm"]=self.status["arm"];self.step(2.)
        self.settings["_session_media_receiver"]=None
        message,wanted,status=self.step(2.1)
        self.assertFalse(wanted);self.assertEqual(len(message["Set"]["gone"]),3);self.assertIsNone(self.receiver.socket)

    def test_unauthenticated_client_does_not_authorize_or_stop_listener(self):
        token=self.start();bad=self.connect();bad.sendall(media.encode_frame("c"*32,PUBLISHER,0,GREEN))
        for _ in range(5):
            self.step(.1);time.sleep(.005)
        self.assertFalse(self.status["source"]["ready"]);self.assertEqual(self.status["source"]["port"],self.port)
        good=self.connect();good.sendall(media.encode_frame(token,PUBLISHER,0,RED));self.wait_ready(.2)
        self.assertFalse(self.status["armed"])
        self.settings["mapping"]={**MAPPING,"stream_input":"browser"}
        self.step(.3);self.assertIsNone(self.receiver.socket);self.assertEqual(self.status["source"]["input"],"browser")
        self.assertFalse(self.status["source"]["ready"])

    def test_invalid_mapping_or_port(self):
        with self.assertRaises(ValueError):
            make_plan({**MAPPING,"stream_input":"unknown"},RIG)
        with self.assertRaises(ValueError):
            make_plan({**MAPPING,"layers":[{"kind":"solid","a":[0,0,0,0]}]},RIG)
        self.settings["_session_media_receiver"]={"token":self.status["source"]["token"],"port":80}
        _,_,status=self.step(.1);self.assertIsNotNone(status["source"]["error"]);self.assertIsNone(self.receiver.socket)
