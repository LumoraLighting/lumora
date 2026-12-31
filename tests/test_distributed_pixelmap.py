"""Loopback acceptance with separate TLS render-only processes; no DMX."""
import base64
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

from plugins.pixelmap import distributed as d, pixelmap as p, render_worker as w

ROOT = Path(__file__).resolve().parents[1]
LAYERS = [
    {"kind": "gradient", "a": [1, 0, 0, 0], "b": [0, 0, 1, .2]},
    {"kind": "checker", "a": [0, 1, 0, .1], "b": [1, 0, 0, .1],
     "opacity": .25, "blend": "add"},
    {"kind": "raster", "raster": {"width": 2, "height": 1,
                                 "rgba": base64.b64encode(bytes([255,0,0,128,0,255,255,255])).decode()},
     "opacity": .3},
    {"kind": "stream", "opacity": .4},
]


class DistributionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.cert = Path(cls.temp.name)/"cert.pem"
        cls.key = Path(cls.temp.name)/"key.pem"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=Lumora-dry-test", "-keyout", str(cls.key), "-out", str(cls.cert)],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        cls.pin = d.certificate_fingerprint(cls.cert)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def worker(self, renderer="cpu"):
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        token = os.urandom(32).hex()
        process = subprocess.Popen([sys.executable, str(ROOT/"plugins/pixelmap/render_worker.py"),
                                    "--bind", "127.0.0.1", "--port", str(port),
                                    "--cert", str(self.cert), "--key", str(self.key), "--renderer", renderer],
                                   env={**os.environ, "LUMORA_PIXEL_WORKER_TOKEN": token},
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        def cleanup():
            if process.poll() is None:
                process.kill()
            process.wait(timeout=5)
        self.addCleanup(cleanup)
        deadline = time.monotonic()+5
        while True:
            if process.poll() is not None or time.monotonic() > deadline:
                self.fail("worker did not start")
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=.1):
                    break
            except OSError:
                time.sleep(.025)
        return d.Endpoint("127.0.0.1", port, self.pin, token), process

    def coordinator(self, endpoints, layers, count, **kw):
        c = d.Coordinator(**kw)
        self.addCleanup(c.close)
        c.configure(endpoints, layers, count)
        return c

    def test_two_processes_2048_pixels_media_cache_exact_cpu_parity(self):
        a,_ = self.worker()
        b,_ = self.worker()
        count = 2048
        c = self.coordinator([a,b], LAYERS, count, frame_timeout=1)
        self.assertEqual([x["pixels"] for x in c.status()], [1024,1024])
        self.assertEqual(set(c.status()[0]), {"address","port","pixels","renderer"})
        positions = [((i/(count-1), (i%37)/36, .5), i%13!=0) for i in range(count)]
        linear = [i%2==0 for i in range(count)]
        frame = (256,256,bytes([200,90,110,220])*256*256)
        replacement = (2,1,bytes([0,255,0,255,255,0,0,255]))
        layers = p.parse_layers(LAYERS)
        for seconds,source in [(0,frame),(.375,frame),(.7,replacement),(1,None)]:
            want = p.compose_linear(layers,positions,linear,seconds,source)
            self.assertEqual(c.compose(positions,linear,seconds,source),tuple(want))
        self.assertEqual(c.sequence,4)

    def test_named_planes_and_loss_match_local_render(self):
        layers = [{"kind":"stream","source":"front"},
                  {"kind":"stream","source":"back","blend":"add","picture":{"turn":180}}]
        c = self.coordinator([self.worker()[0] for _ in range(2)], layers, 2, frame_timeout=2)
        points = [((x,.5,.5),True) for x in (0.,1.)]
        red = (1,1,bytes([255,0,0,255]))
        green = (1,1,bytes([0,255,0,255]))
        for frames in [(red,green),(red,None),(None,None)]:
            source = p.atlas(frames)
            want = p.compose_linear(p.parse_layers(layers),points,[False]*2,0,source)
            self.assertEqual(c.compose(points,[False]*2,0,source),tuple(want))

    def test_four_workers_4096_pixels_equal_local_cpu(self):
        endpoints = [self.worker()[0] for _ in range(4)]
        c = self.coordinator(endpoints, LAYERS, 4096, frame_timeout=2)
        self.assertEqual([x["pixels"] for x in c.status()], [1024]*4)
        positions = [((i/4095, .4, .5), True) for i in range(4096)]
        linear = [i%2 == 0 for i in range(4096)]
        source = (4,4,bytes([10,30,200,128])*16)
        self.assertEqual(c.compose(positions,linear,.3,source),
                         tuple(p.compose_linear(p.parse_layers(LAYERS),positions,linear,.3,source)))
        with self.assertRaises(ValueError):
            d.shards(4096,3)

    def test_batch_set_splits_full_values_and_release_without_partial_commit(self):
        wanted = {("fixture-"+str(i//4),"channel-"+str(i%4)):i%65536 for i in range(16384)}
        for logical in (p.packet(wanted,{}),p.packet({},wanted)):
            self.assertGreater(len(str(logical)),p.MAX_PACKET)
            records=p.batch_records(logical,1)
            self.assertEqual(records[0]["SetBatch"]["Begin"],
                             {"id":1,"values":len(logical["Set"]["values"]),"gone":len(logical["Set"]["gone"])})
            self.assertEqual(records[-1],{"SetBatch":{"Commit":{"id":1}}})
            chunks=[r["SetBatch"]["Chunk"] for r in records[1:-1]]
            self.assertGreaterEqual(len(chunks),4)
            self.assertEqual([c["sequence"] for c in chunks],list(range(len(chunks))))
            reconstructed={key:[row for chunk in chunks for row in chunk[key]] for key in ("values","gone")}
            self.assertEqual(reconstructed,logical["Set"])
            class FakeEngine:
                batch_id=0
                sent=[]
                def say_line(self,line): self.sent.append(json.loads(line))
            fake=FakeEngine();fake.sent=[]
            p.Engine.set_atomic(fake,logical)
            self.assertEqual(fake.sent,records)
            class FailingEngine(FakeEngine):
                def say_line(self,line):
                    record=json.loads(line)
                    if "Chunk" in record.get("SetBatch",{}): raise ConnectionError("synthetic transport loss")
                    self.sent.append(record)
            broken=FailingEngine();broken.sent=[]
            with self.assertRaises(ConnectionError):p.Engine.set_atomic(broken,logical)
            self.assertEqual(broken.sent,records[:1])

    def test_worker_loss_releases_and_requires_new_pairing_and_arm(self):
        workers = [self.worker() for _ in range(4)]
        process = workers[-1][1]
        rig = [{"number":1,"id":"s","kind":"LED","attributes":
                [f"{c}.{i}" for i in range(1,4097) for c in ("red_led","green_led","blue_led","white_led")]}]
        mapping = {"renderer":"distributed","strips":[{"targets":[{"id":"s","first":1,"count":4096}]}],
                   "layers":[{"kind":"gradient","a":[1,0,0,0],"b":[0,0,1,.1]}]}
        session = p.Session()
        self.addCleanup(session.stop_distribution)
        settings = {"mapping":mapping}
        _,wanted,status = session.step(settings,rig,0)
        self.assertFalse(wanted)
        self.assertTrue(status["renderer"]["pending"])
        settings["_session_workers"] = {"token":status["distributed"]["token"],
                                       "workers":[vars(endpoint) for endpoint,_ in workers]}
        _,wanted,status = session.step(settings,rig,.1)
        self.assertTrue(status["distributed"]["ready"],status)
        self.assertFalse(wanted)
        settings["_session_arm"] = status["arm"]
        _,wanted,status = session.step(settings,rig,.2)
        self.assertTrue(status["armed"],status)
        self.assertEqual(wanted,p.render(p.make_plan(mapping,rig),.2)[0])
        self.assertEqual(len(wanted),16384)
        session.accepted(wanted)
        session.indexed=True
        change,again,_ = session.step(settings,rig,.25)
        self.assertIsNone(change)
        self.assertEqual(again,wanted)
        session.indexed=False
        old_arm,old_token=status["arm"],status["distributed"]["token"]
        process.kill();process.wait(timeout=5)
        change,wanted,status = session.step(settings,rig,.3)
        self.assertFalse(wanted)
        self.assertFalse(status["armed"])
        self.assertFalse(status["distributed"]["ready"])
        self.assertNotEqual(status["arm"],old_arm)
        self.assertNotEqual(status["distributed"]["token"],old_token)
        self.assertEqual(len(change["Set"]["gone"]),16384)
        session.accepted(wanted)
        _,wanted,status = session.step(settings,rig,.4)
        self.assertFalse(wanted)
        self.assertTrue(status["renderer"]["pending"])
        self.assertEqual(status["distributed"]["workers"],[])

    def test_sixteen_workers_render_whole_frames_and_one_lost_fails_the_frame(self):
        started = [self.worker() for _ in range(16)]
        raw = {"token":"t","workers":[vars(endpoint) for endpoint,_ in started]}
        endpoints = d.request(raw,"t",4096)
        self.assertEqual(len(endpoints),16)
        with self.assertRaisesRegex(ValueError,"2–16 workers"):
            d.request({"token":"t","workers":raw["workers"]+raw["workers"][:1]},"t",4096)
        c = self.coordinator(endpoints, LAYERS, 4096, frame_timeout=2)
        self.assertEqual([x["pixels"] for x in c.status()], [256]*16)
        positions = [((i/4095, .4, .5), True) for i in range(4096)]
        linear = [i%2 == 0 for i in range(4096)]
        source = (4,4,bytes([10,30,200,128])*16)
        self.assertEqual(c.compose(positions,linear,.3,source),
                         tuple(p.compose_linear(p.parse_layers(LAYERS),positions,linear,.3,source)))
        started[-1][1].kill();started[-1][1].wait(timeout=5)
        with self.assertRaises((OSError,ValueError)):
            c.compose(positions,linear,.4,source)

    def test_sixteen_shards_cover_every_pixel_exactly_once(self):
        shards = d.shards(4096,16)
        self.assertEqual([i for start,end in shards for i in range(start,end)], list(range(4096)))
        for count, workers in [(4097,16),(4096,17)]:
            with self.assertRaises(ValueError):
                d.shards(count,workers)

    def test_pin_and_pairing_rejected(self):
        a,_=self.worker()
        b,_=self.worker()
        for bad in (d.Endpoint(a.address,a.port,"0"*64,a.token),
                    d.Endpoint(a.address,a.port,a.fingerprint,"0"*64)):
            c=d.Coordinator()
            self.addCleanup(c.close)
            with self.assertRaises((ValueError,OSError,TimeoutError)):
                c.configure([bad,b],LAYERS,8)
            self.assertEqual(c.status(),[])

    def test_invalid_assignments_and_worker_frames(self):
        ep={"address":"127.0.0.1","port":9470,"fingerprint":"a"*64,"token":"b"*64}
        self.assertIsNone(d.request({"token":"old","workers":[ep,ep]},"new",4))
        for workers in ([ep],[ep,ep],[ep,{**ep,"address":"224.0.0.1"}]):
            with self.assertRaises(ValueError):
                d.request({"token":"new","workers":workers},"new",4)
        job="a"*32
        meta={"op":"frame","job":job,"sequence":0,"seconds":.5,"count":1,"source":"none"}
        body=d.POINT.pack(.1,.2,.3,1,0)
        self.assertEqual(w.frame_input(meta,body,job,1,-1,None)[0],[((.1,.2,.3),True)])
        for bad,raw,previous in [(meta,body,0),({**meta,"source":"same"},body,-1),
                                 (meta,body[:-1],-1),(meta,d.POINT.pack(.1,.2,.3,2,0),-1)]:
            with self.assertRaises(ValueError):w.frame_input(bad,raw,job,1,previous,None)

    def test_partial_and_late_shards_reject_whole_result(self):
        class Fake:
            def __init__(self,endpoint,start,end):
                self.endpoint,self.start,self.count=endpoint,start,end-start
                self.renderer="cpu";self.closed=False
            def connect(self,*args):return self.renderer
            def compose(self,*args):
                if self.start and self.endpoint=="late":time.sleep(.12)
                if self.start and self.endpoint=="partial":return []
                return [(0.,0.,0.,0.)]*self.count
            def close(self):self.closed=True
        for fail in ("late","partial"):
            c=d.Coordinator(client_factory=Fake,frame_timeout=.03)
            c.configure(["ok",fail],LAYERS,4)
            self.addCleanup(c.close)
            clients=c.clients[:]
            with self.assertRaises((TimeoutError,ValueError)):
                c.compose([((0,0,0),True)]*4,[False]*4,0,None)
            self.assertTrue(all(x.closed for x in clients))
            self.assertEqual(c.status(),[])

    @unittest.skipUnless(os.environ.get("LUMORA_TEST_GPU") == "1","optional GPU worker")
    def test_mixed_gpu_cpu_worker_parity(self):
        a,_=self.worker("gpu")
        b,_=self.worker()
        count=32
        c=self.coordinator([a,b],LAYERS,count,setup_timeout=10,frame_timeout=3)
        self.assertEqual([s["renderer"] for s in c.status()],["gpu","cpu"])
        positions=[((i/(count-1),.5,.5),True) for i in range(count)]
        linear=[i%2==0 for i in range(count)]
        source=(4,4,bytes([100,200,30,128])*16)
        actual=c.compose(positions,linear,0,source)
        want=p.compose_linear(p.parse_layers(LAYERS),positions,linear,0,source)
        for row,expected in zip(actual,want):
            for x,y in zip(row,expected):self.assertAlmostEqual(x,y,delta=2/65535)


class FileMappingTests(unittest.TestCase):
    MAPPING = {"strips":[{"targets":[{"id":"s"}]}],"layers":[LAYERS[0]]}

    def test_only_a_whole_reference_to_a_good_file_is_read(self):
        import hashlib
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, LUMORA_PIXEL_MEDIA=folder):
            def put(data):
                digest = hashlib.sha256(data).hexdigest()
                (Path(folder)/f"pixelmap-{digest}.json").write_bytes(data)
                return {"pixel_file":digest}
            good = put(json.dumps(self.MAPPING).encode())
            self.assertEqual(p.resolve_mapping({"mapping":good})["mapping"],self.MAPPING)
            more = {"mapping":dict(good,strips=[])}
            self.assertEqual(p.resolve_mapping(more),more)
            # Put there by hand: the right name is not enough.
            bad = [json.dumps(dict(self.MAPPING,extra=1)).encode(),
                   b'{"strips":[],"layers":[],"loss":NaN}', b"[" * 100000]
            for data in bad:
                self.assertIsNone(p.resolve_mapping({"mapping":put(data)})["mapping"],data[:40])
            with patch.object(p,"read_mapping",side_effect=OSError("unreadable")):
                self.assertIsNone(p.resolve_mapping({"mapping":good})["mapping"])
            _,_,status = p.Session().step(p.resolve_mapping({"mapping":put(bad[0])}),[],0)
            self.assertIn("LUMORA_PIXEL_MEDIA",status["error"])
            with self.assertRaisesRegex(ValueError,"reference"):
                p.media_file("../draft")
            with patch.dict(os.environ, LUMORA_PIXEL_MEDIA=os.path.relpath(folder)):
                with self.assertRaisesRegex(ValueError,"absolute"):
                    p.media_file(good["pixel_file"])

    def test_store_mapping_command_says_what_is_wrong(self):
        with tempfile.TemporaryDirectory() as folder:
            def store(path):
                return subprocess.run([sys.executable,str(ROOT/"plugins/pixelmap/pixelmap.py"),
                                       "--store-mapping",str(path)],capture_output=True,text=True,
                                      env={**os.environ,"LUMORA_PIXEL_MEDIA":folder},timeout=30)
            source = Path(folder)/"draft.json"
            missing = store(source)
            self.assertEqual(missing.returncode,1)
            self.assertEqual(missing.stderr.strip(),f"No mapping file at {source}")
            for data in (dict(self.MAPPING,extra=1), dict(self.MAPPING,loss=float("nan"))):
                source.write_text(json.dumps(data))
                refused = store(source)
                self.assertEqual(refused.returncode,1,refused.stdout)
                self.assertNotIn("Traceback",refused.stderr)
            source.write_text(json.dumps(self.MAPPING))
            stored = store(source)
            self.assertEqual(stored.returncode,0,stored.stderr)
            self.assertEqual(list(json.loads(stored.stdout)),["pixel_file"])
            self.assertEqual(len(list(Path(folder).glob("pixelmap-*.json"))),1)

    def test_main_sends_only_changes_and_says_when_the_map_is_agreed(self):
        # With an agreed map the step builds no JSON message, so main must
        # decide from the values whether there is something to send.
        first = {("lamp","red"):1}
        frames, indexed = [first,first,{},{}], []

        def step(session, settings, rig, now):
            indexed.append(session.indexed)
            return None, frames.pop(0), {}

        def send(message, wanted, held):
            # As Engine does: the map is agreed by a frame, and gone by a release.
            engine.return_value.dictionary = object() if wanted else None
            sent.append((wanted,held))

        def stop(seconds):
            if not frames:
                raise KeyboardInterrupt

        sent = []
        with patch.object(p,"Engine") as engine, patch.object(p.Session,"step",step), \
             patch.object(p.time,"sleep",stop):
            engine.return_value.send_pixels = send
            p.main()
        self.assertEqual(indexed,[False,True,True,False])
        self.assertEqual(sent,[(first,{}),({},first)])

    def test_a_setting_cannot_claim_to_come_from_a_file(self):
        settings = {"mapping":{"strips":[],"layers":[]},"_file_source":"0"*64}
        self.assertEqual(p.resolve_mapping(settings),{"mapping":settings["mapping"]})

    def benchmark(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location("pixelmap_benchmark",ROOT/"tools/pixelmap-benchmark.py")
        benchmark = importlib.util.module_from_spec(spec)
        with patch.object(sys,"path",list(sys.path)):
            spec.loader.exec_module(benchmark)
        return benchmark

    def test_benchmark_names_the_slow_part(self):
        import contextlib, io
        benchmark = self.benchmark()
        def run(convert, encode):
            # Three clock readings a frame; the two warm-up frames are very slow.
            readings, at = [], 0.
            for frame in range(22):
                first = 900 if frame < 2 else convert+frame-2
                second = 900 if frame < 2 else encode
                readings += [at, at+first/1000, at+(first+second)/1000]
                at += 10
            out = io.StringIO()
            with contextlib.redirect_stdout(out), patch.object(benchmark,"loop",return_value=[.04]*20), \
                 patch.object(benchmark.time,"perf_counter",side_effect=readings):
                benchmark.scale(20,(64,))
            return out.getvalue()
        slow = run(40,1)
        self.assertIn("64 dense RGBW, 1 codec block(s)",slow)
        self.assertIn("convert median 49.50 ms p95 58.00 ms",slow)
        self.assertIn("encode median 1.00 ms p95 1.00 ms",slow)
        self.assertIn("total median 50.50 ms p95 59.00 ms",slow)
        self.assertIn("convert takes the most time of the work, which leaves out the loop's wait",slow)
        self.assertIn("encode takes the most time",run(1,15))

    def test_benchmark_counts_the_wait_of_the_plugin_loop_in_its_claim(self):
        import contextlib, io
        benchmark = self.benchmark()
        def run(work, count=64):
            # A clock that only the frame's work and the loop's own waits move.
            clock = [0.]
            def advance(seconds):
                clock[0] += seconds
            render = p.render
            def slow(*args, **options):
                advance(work)
                return render(*args, **options)
            out = io.StringIO()
            with contextlib.redirect_stdout(out), patch.object(p,"render",slow), \
                 patch.object(benchmark,"render",slow), patch.object(time,"sleep",advance), \
                 patch.object(time,"monotonic",lambda: clock[0]), \
                 patch.object(time,"perf_counter",lambda: clock[0]):
                benchmark.scale(10,(count,))
            return out.getvalue()
        # 20 ms of work is inside 33.33 ms, but with the wait of 25 ms it is not.
        late = run(.020)
        self.assertIn("convert median 20.00 ms",late)
        self.assertIn("median 45.00 ms a frame, p95 45.00 ms, 22.2 frames/s",late)
        self.assertIn("does not reach 30 frames/s",late)
        self.assertNotIn("within",late)
        soon = run(.004)
        self.assertIn("median 29.00 ms a frame, p95 29.00 ms, 34.5 frames/s",soon)
        self.assertIn("  reaches 30 frames/s",soon)

    def test_benchmark_loop_runs_above_the_limit_without_keeping_it_lifted(self):
        benchmark = self.benchmark()
        before = (p.distributed.MAX_PIXELS, p.MAX_BATCH_ROWS, p.MAX_LOGICAL_BYTES, p.MAX_BATCH_BYTES)
        periods = benchmark.loop(8200,2)
        self.assertEqual(len(periods),2)
        self.assertTrue(all(period >= .025 for period in periods),periods)
        self.assertEqual((p.distributed.MAX_PIXELS, p.MAX_BATCH_ROWS, p.MAX_LOGICAL_BYTES,
                          p.MAX_BATCH_BYTES),before)

    def test_benchmark_measures_whole_frames_above_one_codec_block(self):
        import contextlib, io
        benchmark = self.benchmark()
        out = io.StringIO()
        with contextlib.redirect_stdout(out), patch.object(benchmark,"loop",return_value=[.04]*10):
            benchmark.scale(10,(4097,))
        self.assertIn("4097 dense RGBW, 2 codec block(s)",out.getvalue())
        with patch.object(benchmark,"render",return_value=({},[])):
            with self.assertRaisesRegex(RuntimeError,"partial RGBW frame"):
                benchmark.scale(10,(64,))
        with patch.object(sys,"argv",["pixelmap-benchmark.py","--scale","--frames","30"]), \
             patch.object(benchmark,"scale") as scale:
            benchmark.main()
        scale.assert_called_once_with(30)

    def test_status_tells_the_page_what_the_file_holds(self):
        rig = [{"number":1,"id":"s","kind":"LED","attributes":["red_led","green_led","blue_led"]}]
        mapping = {"strips":[{"targets":[{"id":"s"}]}],"stream_input":"multiple","loss":"layer",
                   "tracking_transform":{"axes":[1,-3,2],"offset":[1,2,3]},
                   "layers":[{"kind":"stream","source":"front"},{"kind":"stream","source":"back"},
                             {"kind":"stream","source":"front"}]}
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, LUMORA_PIXEL_MEDIA=folder):
            source = Path(folder)/"draft.json"
            source.write_text(json.dumps(mapping))
            ref = p.store_mapping(source)
            _,_,status = p.Session().step(p.resolve_mapping({"mapping":ref}),rig,0)
            self.assertEqual(status["file"],{"pixel_file":ref["pixel_file"],"renderer":"cpu",
                "stream_input":"multiple","loss":"layer","sources":["front","back"],
                "axes":[1,-3,2],"offset":[1,2,3]},status["error"])
            _,_,status = p.Session().step(p.resolve_mapping({"mapping":mapping}),rig,0)
            self.assertIsNone(status["file"])

    def test_large_mapping_reopens_and_releases_when_changed(self):
        rig = [{"number":1,"id":"s","kind":"LED","attributes":
                [f"{c}.{i}" for i in range(1,1025) for c in ("red_led","green_led","blue_led","white_led")]}]
        mapping = {"strips":[{"targets":[{"id":"s","first":1,"count":1024}],
                             "points":[[i/1024,0,0] for i in range(1024)]}],
                   "layers":[LAYERS[0]]}
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, LUMORA_PIXEL_MEDIA=folder):
            source = Path(folder)/"draft.json"
            source.write_text(json.dumps(mapping))
            self.assertGreater(source.stat().st_size,8192)
            ref = p.store_mapping(source)
            self.assertEqual(p.store_mapping(source),ref)
            # A distributed mapping of this size only fits in a file.
            large = dict(mapping,renderer="distributed")
            with self.assertRaisesRegex(ValueError,"must fit within"):
                p.make_plan(large,rig)
            other = Path(folder)/"large.json"
            other.write_text(json.dumps(large))
            _,_,status = p.Session().step(p.resolve_mapping({"mapping":p.store_mapping(other)}),rig,0)
            self.assertEqual(status["pixels"],1024,status["error"])
            settings = {"mapping":ref}
            session = p.Session()
            _,_,status = session.step(p.resolve_mapping(settings),rig,0)
            self.assertEqual(status["pixels"],1024,status["error"])
            settings["_session_arm"] = status["arm"]
            _,wanted,_ = session.step(p.resolve_mapping(settings),rig,1)
            self.assertTrue(wanted)
            session.accepted(wanted)
            path = p.media_file(ref["pixel_file"])
            # A valid mapping that is not the one that was saved.
            path.write_text(json.dumps(dict(mapping,layers=[LAYERS[1]])))
            change,wanted,status = session.step(p.resolve_mapping(settings),rig,2)
            self.assertFalse(wanted)
            self.assertTrue(change["Set"]["gone"])
            self.assertTrue(status["error"])
            with self.assertRaisesRegex(ValueError,"damaged"):
                p.store_mapping(source)
            path.unlink()
            self.assertIsNone(p.resolve_mapping(settings)["mapping"])
            path.symlink_to(source)
            self.assertIsNone(p.resolve_mapping(settings)["mapping"])
            path.unlink()
            source.write_bytes(source.read_bytes()+b" "*p.MAX_MAPPING_FILE)
            with self.assertRaisesRegex(ValueError,"512 KiB"):
                p.store_mapping(source)
            with self.assertRaises(ValueError):
                p.media_file("../draft")


if __name__=="__main__":
    unittest.main()
