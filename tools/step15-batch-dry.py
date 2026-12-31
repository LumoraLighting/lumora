#!/usr/bin/env python3
"""Actual dry engine: one 16,384-key SetBatch and all-key release.
No network DMX output; only the desk/engine's local plugin connections.
"""
from pathlib import Path
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT))
from plugins.pixelmap import pixelmap as p


def until(predicate, seconds=15):
    deadline=time.monotonic()+seconds
    while time.monotonic()<deadline:
        found=predicate()
        if found:
            return found
        time.sleep(.05)
    raise RuntimeError("dry engine did not become ready")


def main():
    with tempfile.TemporaryDirectory(prefix="lumora-batch-dry-") as tmp:
        home=Path(tmp)
        rig=home/"rig";rig.mkdir()
        profiles=home/"profiles";profiles.mkdir()
        profile=profiles/"profile.json"
        show=home/"show.json"
        names=["cyan","magenta","yellow","white"]
        cells=128
        # Long stable fixture IDs force both a full Set and release above 240 KiB.
        ids=[f"synthetic-batch-strip-{i+1:02}" for i in range(32)]
        attrs=[{"name":f"{n}.{i+1}","coarse":i*4+j+1,"fine":None,"default":0}
               for i in range(cells) for j,n in enumerate(names)]
        def write(path,obj):
            path.write_text(json.dumps(obj))
        write(profile,{"manufacturer":"Synthetic","model":"128 RGBW cells","mode":"atomic batch dry",
                       "channels":512,"inverted":[a["name"] for a in attrs if not a["name"].startswith("white.")],
                       "dimmed":[a["name"] for a in attrs],"attributes":attrs})
        write(rig/"patch.json",[{"fixture":f,"universe":i+1,"address":1,"channels":512}
                                for i,f in enumerate(ids)])
        write(rig/"fixtures.json",dict(zip(ids,range(1,len(ids)+1))))
        write(rig/"cues.json",[])
        write(show,{"cues":[],"groups":{},"presets":{}})
        exe=os.environ.get("LUMORA_PLAY",str(ROOT/"target/debug"/("lumora-play.exe" if os.name=="nt" else "lumora-play")))
        logfile=home/"desk.log"
        with logfile.open("w") as log:
            desk=subprocess.Popen([exe,"--rig",str(rig),"--profile",str(profile),"--cues",str(show),"--fade","0"],
                                  cwd=ROOT,env={**os.environ,"LUMORA_HOME":tmp},stdin=subprocess.PIPE,
                                  stdout=log,stderr=log,text=True)
            connections=[]
            try:
                def desk_ready():
                    if desk.poll() is not None:
                        raise RuntimeError("dry desk exited")
                    return "nothing is sent" in logfile.read_text()
                until(desk_ready)
                desk.stdin.write("plugin bulk values\nplugin observer\n");desk.stdin.flush()
                def connect(name):
                    file=home/"plugins"/(name+".json")
                    until(file.exists)
                    previous=os.environ.get("LUMORA_ENGINE")
                    try:
                        os.environ["LUMORA_ENGINE"]=file.read_text()
                        client=p.Engine()
                        connections.append(client)
                        return client
                    finally:
                        if previous is None:os.environ.pop("LUMORA_ENGINE",None)
                        else:os.environ["LUMORA_ENGINE"]=previous
                setter=connect("bulk")
                observer=connect("observer")
                # This is a read-only test observer: decoding all 16,384 debug
                # values can take longer than the production renderer timeout.
                # Do not change the setter timeout or the engine batch deadline.
                observer.socket.settimeout(15)
                def snapshot():
                    plain=observer.say({"Ask":"Values"})["Values"]["plain"]
                    return {(f,a["name"]):plain.get(f,{}).get(a["name"],a["default"]) for f in ids for a in attrs}
                before=snapshot()
                wanted={(f,a["name"]):12345+(i%4)*1000 for f in ids for i,a in enumerate(attrs)}
                full=p.packet(wanted,{})
                release=p.packet({},wanted)
                for message in (full,release):
                    assert len(json.dumps(message,separators=(",",":")).encode())>p.MAX_PACKET
                records=p.batch_records(full,1)
                setter.say(records[0]);setter.say(records[1])
                assert snapshot()==before,"first chunk changed the light"
                try:setter.say(records[-1])
                except ConnectionError:pass
                else:raise AssertionError("an incomplete commit was accepted")
                assert snapshot()==before,"incomplete commit changed the light"
                try:observer.say(records[0])
                except ConnectionError:pass
                else:raise AssertionError("Look-only observer could start a SetBatch")
                records=p.batch_records(full,2)
                setter.say(records[0]);setter.say(records[1])
                setter.say({"SetBatch":{"Abort":{"id":2}}})
                assert snapshot()==before,"aborted batch changed the light"
                setter.batch_id=2
                started=time.monotonic()
                setter.set_atomic(full)
                print(f"Committed {len(wanted)} values in {(time.monotonic()-started)*1000:.1f} ms (dry engine)",flush=True)
                assert snapshot()==wanted,"complete frame differs from expected encoded values"
                setter.set_atomic(release)
                assert snapshot()==before,"complete batch release did not restore underlying look"
                assert not observer.say({"Ask":"Look"})["Look"]["plugins"],"plugin still owns output keys"
                assert setter.indexed and not observer.indexed
                setter.send_pixels(full,wanted,{})
                assert snapshot()==wanted
                # Measure the host path through an actual ACK. Worker replies
                # are synthetic so this does not measure network latency.
                pixels = tuple(p.Pixel(f,k,(0.,0.,0.),tuple(f"{c}.{k}" for c in names),
                                       True,1.,4.) for f in ids for k in range(1,cells+1))
                plan = p.Plan(pixels,(),renderer="distributed")
                class Replies:
                    def compose(self,positions,linear,seconds,source):
                        return [source]*len(positions)
                cache, replies = p.RenderDeltaCache(), Replies()
                held = wanted
                times = []
                for i in range(32):
                    started = time.perf_counter()
                    current,_ = p.render(plan,i/30,((i+1)/40,)*4,coordinator=replies,cache=cache)
                    setter.send_pixels(None,current,held)
                    if i >= 2:
                        times.append(1000*(time.perf_counter()-started))
                    held = current
                if snapshot() != held or len(held) != len(wanted):
                    raise AssertionError("dense LPX1 frame differs from rendered values")
                print(f"4096 RGBW conversion through ACK: median {statistics.median(times):.2f} ms "
                      f"p95 {sorted(times)[28]:.2f} ms (30 frames; not a frame rate: "
                      "the plugin also waits 25 ms after each frame)",flush=True)
                setter.send_pixels(None,wanted,held)
                newer = dict(wanted)
                newer[next(iter(wanted))] = 100
                setter.send_pixels(p.packet(newer,wanted),newer,wanted)
                assert snapshot()==newer
                setter.send_pixels(release,{},newer)
                assert snapshot()==before
                setter.send_pixels(full,wanted,{})
                assert snapshot()==wanted
                setter.socket.sendall(p.encode_record({"SetBatch":{"PixelFrame":{"bytes":70}}})+b"LPX1")
                setter.close()
                until(lambda:snapshot()==before)
                print("LPX1 full, delta, release and truncated disconnect passed.",flush=True)
                print("Step 15 dry atomic batch: 4096 RGBW pixels / 16384 values / 32 universes; full commit and release passed.",flush=True)
            finally:
                for client in connections:
                    client.close()
                if desk.poll() is None:
                    try:
                        desk.stdin.write("q!\n");desk.stdin.flush()
                        desk.wait(timeout=5)
                    except (OSError,subprocess.TimeoutExpired):
                        desk.kill();desk.wait(timeout=5)
                if sys.exc_info()[0]:
                    print(logfile.read_text()[-3000:],file=sys.stderr)
    return 0


if __name__=="__main__":
    raise SystemExit(main())
