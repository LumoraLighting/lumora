"""No installed decoder, camera, service or output device required."""
import json
import os
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch, Mock

from plugins.pixelmap import video
from plugins.pixelmap.pixelmap import Session
from test_pixelmap import RIG


class Decoder:
    def __init__(self):
        self.stdout = self
        self.frames = [bytes((255, 0, 0, 255))]
        self.stopped = threading.Event()
        self.blocked = threading.Event()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.kill()

    def kill(self):
        self.stopped.set()

    def read(self, size):
        if self.frames:
            return self.frames.pop()
        self.blocked.set()
        self.stopped.wait(3)
        return b""

    def poll(self):
        return 0 if self.stopped.is_set() else None


class InstallationTests(unittest.TestCase):
    @unittest.skipIf(os.name == "nt", "Mac runtime names")
    def test_runtime_search_order(self):
        with tempfile.TemporaryDirectory(prefix="Lumora video ") as folder:
            system, app, custom = (Path(folder) / name for name in ("system", "app", "custom"))
            for base in (system, app, custom):
                base.mkdir()
                for name in ("ffmpeg", "ffprobe"):
                    tool = base / name
                    tool.write_text("#!/bin/sh\nexit 0\n")
                    tool.chmod(0o755)
            with patch.dict(os.environ, {"PATH": str(system), "LUMORA_VIDEO_BIN": str(app)}, clear=True):
                def pair(base):
                    return str(base / "ffmpeg"), str(base / "ffprobe")

                self.assertEqual(video.programs(), pair(app))
                with patch.dict(os.environ, {"LUMORA_FFMPEG": str(custom / "ffmpeg")}):
                    self.assertEqual(video.programs(), pair(custom))
                (app / "ffprobe").unlink()
                self.assertEqual(video.programs(), pair(system))

    def test_missing_ffmpeg(self):
        with patch.object(video.shutil, "which", return_value=None):
            with self.assertRaisesRegex(ValueError, "Install ffmpeg.*LUMORA_FFMPEG"):
                video.programs()


class FileTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        path = Path(temp.name) / "- a ' $(exit) ; ø.mp4"
        path.touch()
        self.request = dict(path=str(path), width=1, height=1, seconds=3.5,
                            loop=True, crop=[1, 2, 20, 20], id="a")
        self.decoder = Decoder()
        for key, value in (("programs", ("ffmpeg", "ffprobe")),
                           ("subprocess.run", Mock(stdout=json.dumps({"streams":[{"width":3840,"height":2160}]}))),
                           ("subprocess.Popen", self.decoder)):
            mock = patch("plugins.pixelmap.video." + key, return_value=value)
            setattr(self, key.split(".")[-1], mock.start())
            self.addCleanup(mock.stop)

    def test_file_only_and_size(self):
        args = video.command(self.request, 1024)
        self.assertEqual(args[args.index("-i")+1], self.request["path"])
        self.assertIn("3.5", args)
        self.assertIn("-stream_loop", args)
        self.assertIn("fps=30,crop=20:20:1:2:exact=1,scale=1:1", args)
        for override in (dict(path="https://invalid"), dict(width=1025),
                         dict(crop=[1, 2, 3840, 2160]), dict(seconds=-1)):
            with self.assertRaises(ValueError):
                video.command({**self.request, **override}, 1024)
        self.run.return_value.stdout = json.dumps({"streams":[{"width":3841,"height":2160}]})
        with self.assertRaises(ValueError):
            video.command(self.request, 1024)

    def test_probe_uses_first_stream_ignoring_programs_and_rotation(self):
        stream = {"height":1080, "width":1920}
        for report in ({"programs":[{"streams":[stream]}], "streams":[stream]},
                       {"streams":[dict(stream, side_data_list=[{"rotation":90}])]}):
            self.run.return_value.stdout = json.dumps(report).encode()
            args = video.command(dict(self.request,crop=None),1024)
            self.assertIn("fps=30,crop=1920:1080:0:0:exact=1,scale=1:1",args)
            probe = self.run.call_args.args[0]
            self.assertEqual(probe[probe.index("-of")+1],"json")
        for invalid in (b"{}",b'{"streams":[]}',b'{"streams":[{"width":true,"height":10}]}'):
            self.run.return_value.stdout = invalid
            with self.assertRaisesRegex(ValueError,"dimensions"):
                video.command(self.request,1024)

    def test_unc_variants_rejected_before_file_access(self):
        with patch.object(Path,"is_file") as check:
            for path in (r"/\server\share\a.mp4",r"\/server/share/a.mp4",
                         r"\\server\share\a.mp4","//server/share/a.mp4"):
                with self.assertRaisesRegex(ValueError,"local video"):
                    video.command(dict(self.request,path=path),1024)
            check.assert_not_called()
        self.run.assert_not_called()

    def test_slow_decoder_emits_exact_rgba_then_close_kills(self):
        waiting, proceed = threading.Event(),threading.Event()
        read = self.decoder.read
        def delayed(size):
            waiting.set()
            proceed.wait(2)
            return read(size)
        self.decoder.read = delayed
        self.decoder.frames = [bytes([12,34,56,78])]
        source = video.FileVideo(self.request,1024)
        self.addCleanup(source.close)
        self.addCleanup(proceed.set)
        self.assertTrue(waiting.wait(1))
        with patch.object(video.time,"monotonic",return_value=source.started+4):
            self.assertIsNone(source.poll())
        proceed.set()
        self.assertTrue(self.decoder.blocked.wait(1))
        self.assertEqual(source.poll(),(1,1,bytes([12,34,56,78])))
        source.close()
        self.assertTrue(self.decoder.stopped.wait(.5))
        source.thread.join(1)
        self.assertFalse(source.thread.is_alive())

    def test_pause_resume_and_stall_after_first_frame(self):
        source = video.FileVideo(self.request,1024)
        self.addCleanup(source.close)
        self.assertTrue(self.decoder.blocked.wait(1))
        arrived = source.latest[0]
        source.pause(True)
        with patch.object(video.time,"monotonic",return_value=arrived+8) as now:
            self.assertEqual(source.poll(),(1,1,bytes([255,0,0,255])))
            self.assertFalse(self.decoder.stopped.is_set())
            source.pause(False)
            now.return_value = arrived+9.2
            self.assertIsNotNone(source.poll())
            now.return_value = arrived+9.3
            with self.assertRaisesRegex(ValueError,"stalled"):
                source.poll()
        self.assertTrue(self.decoder.stopped.wait(.5))
        source.thread.join(1)
        self.assertFalse(source.thread.is_alive())

    def test_broken_and_stalled(self):
        self.decoder.frames = [b"x"]
        source = video.FileVideo(self.request, 1024)
        source.thread.join(1)
        with self.assertRaises(ValueError):
            source.poll()
        self.decoder.stopped.clear()
        source = video.FileVideo(self.request, 1024)
        source.started -= 10
        with self.assertRaisesRegex(ValueError, "timed out"):
            source.poll()
        source.close()
        source.thread.join(1)
        self.assertFalse(source.thread.is_alive())

    def test_explicit_play_pause_and_loss_releases(self):
        session = Session()
        self.addCleanup(session.close)
        settings = {"mapping": {"strips": [{"targets": [{"id": "rgb"}]}],
                                "layers": [{"kind": "stream"}], "stream_input": "file"}}
        _, _, state = session.step(settings, RIG, 0)
        self.Popen.assert_not_called()
        self.request["token"] = state["source"]["token"]
        settings["_session_video"] = self.request
        session.step(settings, RIG, .01)
        for _ in range(100):
            if session.movie.latest:
                break
            time.sleep(.005)
        self.assertFalse(self.Popen.call_args.kwargs["shell"])
        _, _, state = session.step(settings, RIG, .1)
        self.assertTrue(state["source"]["ready"])
        settings["_session_arm"] = state["arm"]
        self.request["paused"] = True
        _, values, _ = session.step(settings, RIG, .2)
        self.assertTrue(values)
        session.accepted(values)
        self.assertTrue(session.movie.paused)
        self.request["paused"] = False
        session.step(settings, RIG, .3)
        self.decoder.kill()
        session.movie.thread.join(1)
        packet, values, state = session.step(settings, RIG, .4)
        self.assertTrue(packet)
        self.assertFalse(values)
        self.assertFalse(state["armed"])
        session.step(settings, RIG, .5)
        self.Popen.assert_called_once()


class LiveTests(unittest.TestCase):
    @patch.object(video, "programs", return_value=("ffmpeg","ffprobe"))
    @patch.object(video.subprocess, "run")
    def test_device_lists(self, run, programs):
        run.return_value.stderr = b"[avfoundation] [0] Front\nAVFoundation audio devices:\n[0] Mic"
        self.assertEqual(video.cameras("darwin"),[("Front",["-f","avfoundation","-i","0:none"])])
        run.return_value.stderr = b'[dshow] "USB" (video)\n[dshow] "Mic" (audio)'
        self.assertEqual(video.cameras("win32"),[("USB",["-f","dshow","-i","video=USB"])])
        with patch.object(Path,"glob",return_value=[Path("/dev/video2")]), patch.object(Path,"is_char_device",return_value=True):
            self.assertEqual(video.cameras("linux")[0][1][-1],"/dev/video2")

    def test_network_policy(self):
        for addr in ("rtsp://host/one","udp://127.0.0.1:5000","srt://host:9999"):
            self.assertEqual(video.network(addr)[-1],addr)
        for addr in ("file:///movie","rtsp://me:secret@host/a","udp://host:1?pass=secret",
                     "srt://host","rtsp://host:99999","rtsp://host/%40secret"):
            with self.assertRaises(ValueError) as caught:
                video.network(addr)
            self.assertNotIn("secret",str(caught.exception))

    @patch.object(video,"programs",return_value=("ffmpeg","ffprobe"))
    def test_only_latest_frame_survives(self, programs):
        decoder = Decoder()
        decoder.frames = [bytes([v])*4 for v in range(100)]
        request = dict(input="network",address="udp://localhost:5000",width=1,height=1)
        with patch.object(video.subprocess,"Popen",return_value=decoder) as start:
            source = video.FileVideo(request,127)
            try:
                for _ in range(100):
                    if not decoder.frames:
                        break
                    time.sleep(.002)
                self.assertEqual(source.poll(),(1,1,bytes(4)))
                self.assertIs(start.call_args.kwargs["stderr"],video.subprocess.DEVNULL)
            finally:
                source.close()
                source.thread.join(1)
