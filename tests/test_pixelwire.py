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

    def test_encoder_picks_the_smaller_frame(self):
        full = dict.fromkeys(self.keys,7)
        kind = lambda frame: w.HEADER.unpack_from(frame)[1]
        self.assertEqual(kind(self.frame(1,full,{})),w.FULL)
        one = {**full,self.keys[3]:8}
        frame = self.frame(2,one,full)
        self.assertEqual(kind(frame),w.DELTA)
        # Only what changed.
        self.assertEqual(len(frame),w.HEADER.size+w.ROW.size)

    def test_delta_rows_are_ordered_however_the_values_are(self):
        backwards = {key:1 for key in sorted(self.keys,reverse=True)[1:]}
        self.receiver.apply(self.frame(1,backwards,{}))
        self.assertEqual(self.receiver.held,backwards)

    def test_invalid_epoch_and_sequence(self):
        new = {self.keys[0]:1}
        for epoch,sequence in ((b"short",1),("a"*16,1),(self.epoch,0),(self.epoch,2**64),(self.epoch,True)):
            with self.subTest(epoch=epoch,sequence=sequence), self.assertRaises(ValueError):
                w.encode(self.dictionary,epoch,sequence,new,{})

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

    KEY = ("lamp","red")

    def sender(self, indexed=True):
        from unittest.mock import Mock
        from plugins.pixelmap.pixelmap import Engine
        sender = Engine.__new__(Engine)
        sender.indexed = indexed
        sender.dictionary = None
        sender.batch_id = 0
        sender.say_line = Mock(return_value="Done")
        return sender

    def sent(self, sender):
        """Kind, header and body of every record since the last look."""
        import json
        records = []
        for call in sender.say_line.call_args_list:
            head, body = call.args[0].split(b"\n",1)
            record = json.loads(head)
            if "Set" in record:
                records.append(("Set",record["Set"],body))
            else:
                (kind,meta), = record["SetBatch"].items()
                records.append((kind,meta,body))
        sender.say_line.reset_mock()
        return records

    def kinds(self, sender, new, held):
        from plugins.pixelmap.pixelmap import packet
        sender.send_pixels(packet(new,held),new,held)
        return [kind for kind,_,_ in self.sent(sender)]

    def test_an_engine_without_pixelwire_gets_json(self):
        import json, os, socket, threading
        from unittest.mock import patch
        from plugins.pixelmap.pixelmap import Engine,packet
        door = socket.create_server(("127.0.0.1",0))
        door.settimeout(5)
        got = []

        def old_engine():
            stream,_ = door.accept()
            with stream, stream.makefile("rb") as lines:
                for line in lines:
                    got.append(json.loads(line))
                    answer = ({"Ok":{"version":43}} if len(got)==1
                              else {"Ok":"Done"} if "Set" in got[-1] else {"Err":"unknown"})
                    stream.sendall((json.dumps(answer)+"\n").encode())

        thread = threading.Thread(target=old_engine,daemon=True)
        thread.start()
        address = json.dumps({"port":door.getsockname()[1],"key":"k"})
        with patch.dict(os.environ,{"LUMORA_ENGINE":address}):
            engine = Engine()
        new = {self.KEY:1}
        try:
            engine.send_pixels(packet(new,{}),new,{})
        finally:
            engine.close()
            thread.join(5)
            door.close()
        self.assertEqual(list(got[-1]),["Set"])

    def test_json_when_a_map_cannot_be_used(self):
        from unittest.mock import patch
        from plugins.pixelmap import pixelmap as p
        new = {self.KEY:1}
        # Values already held as JSON are released as JSON.
        self.assertEqual(self.kinds(self.sender(),{self.KEY:2},new),["Set"])
        self.assertEqual(self.kinds(self.sender(),{("x"*257,"red"):1},{}),["Set"])
        raw = len(b'[["lamp","red"]]')
        for limit,kinds in ((raw,["PixelMap","PixelFrame"]),(raw-1,["Set"])):
            with patch.object(p,"MAX_BATCH_BYTES",limit):
                self.assertEqual(self.kinds(self.sender(),new,{}),kinds)
        two = {self.KEY:1,("lamp","blue"):1}
        with patch.object(w,"MAX_KEYS",1):
            self.assertEqual(self.kinds(self.sender(),new,{}),["PixelMap","PixelFrame"])
            self.assertEqual(self.kinds(self.sender(),two,{}),["Set"])

    def test_rearming_starts_a_new_epoch_and_sequence(self):
        from plugins.pixelmap.pixelmap import packet
        sender = self.sender()
        new = {self.KEY:1}
        epochs = []
        for _ in range(2):
            sender.send_pixels(packet(new,{}),new,{})
            (_,meta,_),(_,_,frame) = self.sent(sender)
            self.assertEqual(w.HEADER.unpack_from(frame)[4],1)
            self.assertEqual(list(w.HEADER.unpack_from(frame)[2]),meta["epoch"])
            epochs.append(meta["epoch"])
            self.assertEqual(self.kinds(sender,{},new),["PixelFrame"])
        self.assertNotEqual(*epochs)

    def test_main_sends_against_what_the_engine_holds(self):
        from unittest.mock import patch
        from plugins.pixelmap import pixelmap as p
        first, second = {self.KEY:1,("lamp","blue"):2}, {self.KEY:1}
        frames = [first,second]

        def step(session, settings, rig, now):
            wanted = frames.pop(0)
            return p.packet(wanted,session.held), wanted, {}

        with patch.object(p,"Engine") as engine, patch.object(p.Session,"step",step):
            send = engine.return_value.send_pixels
            send.side_effect = [None,KeyboardInterrupt]
            p.main()
        self.assertEqual(send.call_args.args[1:],(second,first))

    def test_installed_as_a_script(self):
        import subprocess, sys
        from pathlib import Path
        code = ("import pixelmap as p\n"
                "e=p.Engine.__new__(p.Engine)\n"
                "e.indexed,e.dictionary,e.say_line=True,None,lambda line:'Done'\n"
                "new={('lamp','red'):1}\n"
                "e.send_pixels(p.packet(new,{}),new,{})\n"
                "assert e.dictionary\n")
        folder = Path(__file__).resolve().parents[1]/"plugins"/"pixelmap"
        subprocess.run([sys.executable,"-B","-c",code],cwd=folder,check=True,timeout=30)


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
