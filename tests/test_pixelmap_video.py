"""No installed decoder, camera, service or output device required."""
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

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.kill()

    def kill(self):
        self.stopped.set()

    def read(self, size):
        if self.frames:
            return self.frames.pop()
        self.stopped.wait(3)
        return b""

    def poll(self):
        return 0 if self.stopped.is_set() else None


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
                           ("subprocess.run", Mock(stdout=b"3840,2160")),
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
        self.run.return_value.stdout = b"3841,2160"
        with self.assertRaises(ValueError):
            video.command(self.request, 1024)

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
