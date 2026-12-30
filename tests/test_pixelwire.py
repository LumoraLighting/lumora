import random
import unittest

from plugins.pixelmap import pixelwire as w


class PixelWireTests(unittest.TestCase):
    def setUp(self):
        self.keys = [("fixture", f"red.{i}") for i in range(10)] + [("æ/ø", 'a"')]
        self.dictionary = w.Dictionary(reversed(self.keys))
        self.epoch = b"a" * 16
        self.receiver = w.Receiver(self.dictionary, self.epoch)

    def frame(self, seq, new, previous):
        return w.encode(self.dictionary, self.epoch, seq, new, previous)

    def test_dictionary_order_and_validation(self):
        self.assertEqual(self.dictionary.digest, w.Dictionary(self.keys).digest)
        self.assertNotEqual(self.dictionary.digest, w.Dictionary(self.keys[:-1]).digest)
        for keys in ([], self.keys + self.keys, [("x", "")], [("x", "a" * 257)],
                     [("x", 3)], [("a", "b", "c")], [("x", "y")] * (w.MAX_KEYS + 1)):
            with self.assertRaises(ValueError):
                w.Dictionary(keys)

    def test_full_sparse_partial_release_and_terminal_rearm(self):
        full = dict(zip(self.keys, range(len(self.keys))))
        full[self.keys[0]] = 65535
        frame = self.frame(1, full, {})
        self.assertEqual(w.HEADER.unpack_from(frame)[1], w.FULL)
        self.receiver.apply(frame)
        changed = dict(full)
        del changed[self.keys[1]]
        changed[self.keys[2]] = 0
        frame = self.frame(2, changed, full)
        self.assertEqual(w.HEADER.unpack_from(frame)[1], w.DELTA)
        self.receiver.apply(frame)
        self.assertEqual(self.receiver.held, changed)
        self.receiver.apply(self.frame(3, changed, changed))
        self.receiver.apply(self.frame(4, {}, changed))
        self.assertEqual(self.receiver.held, {})
        self.assertTrue(self.receiver.closed)
        with self.assertRaises(ValueError):
            self.receiver.apply(self.frame(5, full, {}))

    def test_malformed_frames_do_not_mutate_or_advance(self):
        full = dict.fromkeys(self.keys, 0)
        first = self.frame(1, full, {})
        self.receiver.apply(first)
        new = {**full, self.keys[0]: 1}
        good = self.frame(2, new, full)
        pack = lambda kind, count, gone: w.HEADER.pack(
            w.MAGIC, kind, self.epoch, self.dictionary.digest, 2, count, gone)
        bad = [first, good[:-1], good + b"x", self.frame(3, new, full),
               w.encode(self.dictionary, b"b"*16, 2, new, full),
               w.encode(w.Dictionary(self.keys[:-1]), self.epoch, 2,
                        dict.fromkeys(self.keys[:-1], 1), {}),
               pack(w.DELTA, 2, 0) + w.ROW.pack(0, 1)*2,
               pack(w.DELTA, 1, 1) + w.ROW.pack(0, 1) + w.WORD.pack(0),
               pack(w.DELTA, 1, 0) + w.ROW.pack(len(self.keys), 1),
               pack(w.DELTA, 2, 0) + w.ROW.pack(2, 1) + w.ROW.pack(1, 2),
               pack(w.FULL, 1, 0) + w.WORD.pack(1),
               pack(w.RELEASE, 0, 0) + b"x", pack(99, 0, 0),
               b"x" * (w.MAX_FRAME+1)]
        for frame in bad:
            with self.subTest(frame=frame[:w.HEADER.size]), self.assertRaises(ValueError):
                self.receiver.apply(frame)
            self.assertEqual(self.receiver.held, full)
            self.assertEqual(self.receiver.sequence, 1)
        self.receiver.apply(good)
        self.assertEqual(self.receiver.held, new)

    def test_invalid_encoder_input(self):
        for new in ({("bad", "key"): 1}, {self.keys[0]: -1}, {self.keys[0]: 65536},
                    {self.keys[0]: True}, {self.keys[0]: 1.5}):
            with self.assertRaises(ValueError):
                self.frame(1, new, {})

    def test_random_deltas_and_worker_loss(self):
        rng = random.Random(42)
        previous = {}
        for seq in range(1, 101):
            new = {key: rng.randrange(65536) for key in self.keys if rng.random() < .7}
            new[self.keys[0]] = 0
            self.receiver.apply(self.frame(seq, new, previous))
            self.assertEqual(self.receiver.held, new)
            previous = new
        # A failed worker cannot yield a partial update: coordinator disconnects
        # or explicitly sends terminal release. A new epoch is required.
        self.receiver.disconnect()
        self.assertEqual(self.receiver.held, {})
        self.assertTrue(self.receiver.closed)
        with self.assertRaises(ValueError):
            self.receiver.apply(self.frame(101, previous, {}))

    def test_maximum_full_frame_is_lossless(self):
        keys = [("strip", str(i)) for i in range(w.MAX_KEYS)]
        dictionary = w.Dictionary(keys)
        values = {key: i*4 for i, key in enumerate(keys)}
        frame = w.encode(dictionary, self.epoch, 1, values, {})
        self.assertEqual(len(frame), w.HEADER.size + 2*w.MAX_KEYS)
        receiver = w.Receiver(dictionary, self.epoch)
        receiver.apply(frame)
        self.assertEqual(receiver.held, values)


if __name__ == "__main__":
    unittest.main()


class LivePixels(unittest.TestCase):
    def test_negotiation_fallback_and_ack(self):
        import json
        from unittest.mock import Mock
        from plugins.pixelmap.pixelmap import Engine,packet
        sender = Engine.__new__(Engine)
        sender.indexed = False
        sender.dictionary = None
        sender.say_line = Mock(return_value="Done")
        new = {("lamp","red"):123}
        sender.send_pixels(packet(new,{}),new,{})
        self.assertIn("Set",json.loads(sender.say_line.call_args.args[0]))
        sender.indexed = True
        sender.send_pixels(packet(new,{}),new,{})
        _,body = sender.say_line.call_args.args[0].split(b"\n",1)
        receiver = w.Receiver(w.Dictionary(new),sender.epoch)
        receiver.apply(body)
        self.assertEqual(receiver.held,new)
        sender.say_line.return_value = "bad"
        with self.assertRaises(ConnectionError):
            sender.send_pixels(packet({},new),{},new)
        self.assertEqual(sender.sequence,1)
        sender.say_line.return_value = "Done"
        sender.send_pixels(packet({},new),{},new)
        self.assertIsNone(sender.dictionary)


def dry_stream(folder):
    """Called from desk/tests/plugins.rs with a temporary dry desk."""
    import os
    import time
    from pathlib import Path
    from unittest.mock import patch
    from plugins.pixelmap import pixelmap as p

    def connect(name):
        os.environ["LUMORA_ENGINE"] = (Path(folder)/(name+".json")).read_text()
        return p.Engine()

    observer = connect("observer")
    fixture = "iforte-ltx-01"
    key = (fixture, "dimmer")
    wanted = {key: 65535}

    def dim():
        return observer.say({"Ask":"Values"})["Values"]["plain"].get(fixture, {}).get("dimmer", 0)

    before = dim()
    assert before != 65535
    client = connect("mainloop")
    records = []
    binary = client.binary

    def record(kind, data, **meta):
        binary(kind, data, **meta)
        records.append((kind, data[4] if kind == "PixelFrame" else None))

    def step(session, settings, rig, now):
        if not records:
            assert not session.held, "main bypassed negotiated binary transport"
            return p.packet(wanted, {}), wanted, {}
        assert dim() == 65535
        if session.held:
            return p.packet({}, wanted), {}, {}
        raise AssertionError("unexpected iteration")

    # Stop after the second ACK, before main closes the sender.
    def accepted(session, values):
        session.held = values
        if not values:
            assert dim() == before
            raise KeyboardInterrupt

    with patch.object(p, "Engine", return_value=client), patch.object(client, "binary", record), \
         patch.object(p.Session, "step", step), patch.object(p.Session, "accepted", accepted):
        p.main()
    assert records == [("PixelMap", None), ("PixelFrame", w.FULL), ("PixelFrame", w.RELEASE)]

    for failure in ("cut", "mixed", "lost"):
        sender = connect(failure)
        sender.send_pixels(p.packet(wanted, {}), wanted, {})
        assert dim() == 65535
        if failure == "lost":
            sender.close()
        else:
            sender.socket.settimeout(5)
            if failure == "cut":
                sender.socket.sendall(p.encode_record({"SetBatch":{"PixelFrame":{"bytes":70}}}) + b"LPX1")
            else:
                sender.socket.sendall(p.encode_record(p.packet({}, wanted)))
            assert sender.connection.readline() == b"", "invalid stream stayed open"
            sender.close()
        deadline = time.monotonic() + 2
        while dim() != before:
            assert time.monotonic() < deadline, "disconnected plugin retained values"
            time.sleep(.01)
    observer.close()
