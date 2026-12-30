#!/usr/bin/env python3
"""Lumora render-only worker: no engine connection, DMX or fixture identities."""
from __future__ import annotations

import argparse
import hmac
import math
import os
import secrets
import socket
import time

if __package__:
    from . import distributed as d, gpu, pixelmap
else:
    import distributed as d
    import gpu, pixelmap


def frame_input(meta, body, job, count, previous, cached):
    base={"op","job","sequence","seconds","count","source"}
    if (set(meta)!=base|({"width","height"} if meta.get("source")=="new" else set())
            or meta.get("op")!="frame" or meta.get("job")!=job or type(meta.get("count")) is not int
            or meta["count"]!=count or type(meta.get("sequence")) is not int
            or not previous<meta["sequence"]<=d.MAX_SEQ):
        raise ValueError("invalid or stale distributed frame")
    seconds=pixelmap.num(meta["seconds"],-1e12,1e12)
    point_bytes=count*d.POINT.size
    if len(body)<point_bytes:
        raise ValueError("partial render positions")
    positions,linear=[],[]
    for x,y,z,inside,flag in d.POINT.iter_unpack(body[:point_bytes]):
        if not all(math.isfinite(v) and 0<=v<=1 for v in (x,y,z)) or inside not in (0,1) or flag not in (0,1):
            raise ValueError("invalid render position/colour-space flag")
        positions.append(((x,y,z),bool(inside)));linear.append(bool(flag))
    raw=body[point_bytes:]
    if meta["source"]=="new":
        cached=d.validate_frame((meta["width"],meta["height"],raw))
    elif meta["source"]=="none" and not raw:
        cached=None
    elif meta["source"]!="same" or raw or cached is None:
        raise ValueError("invalid render source snapshot")
    return positions,linear,seconds,cached


def serve_connection(raw,context,token,renderer):
    """Exactly one authenticated coordinator job per connection."""
    worker=None
    try:
        raw.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1)
        with context.wrap_socket(raw,server_side=True,do_handshake_on_connect=False) as conn:
            conn.settimeout(d.SETUP_TIMEOUT);conn.do_handshake()
            deadline=time.monotonic()+d.SETUP_TIMEOUT
            hello,body=d.receive_record(conn,deadline)
            if (body or set(hello)!={"op","version","token"} or hello["op"]!="hello" or hello["version"]!=d.VERSION
                    or not isinstance(hello["token"],str) or not hmac.compare_digest(hello["token"],token)):
                raise ValueError("worker pairing failed")
            d.send_record(conn,{"op":"hello","version":d.VERSION,"renderer":renderer},b"",deadline)
            config,body=d.receive_record(conn,deadline)
            if body or set(config)!={"op","job","count","layers"} or config["op"]!="configure":
                raise ValueError("missing render configuration")
            job=d.hex_value(config["job"],32)
            count=pixelmap.integer(config["count"],1,d.MAX_SHARD)
            layers=pixelmap.parse_layers(config["layers"])
            if renderer=="gpu" and any(l.kind=="nodes" for l in layers):
                raise ValueError("CPU required for node graphs")
            if renderer=="gpu":
                worker=gpu.Worker()
                worker.configure(layers,count)
            d.send_record(conn,{"op":"configured","job":job,"count":count},b"",deadline)
            previous=-1;cached=None
            while True:
                meta,body=d.receive_record(conn,time.monotonic()+d.IDLE_TIMEOUT)
                if any(l.kind=="nodes" for l in layers):
                    inputs = pixelmap.nodes.controls(meta.pop("inputs",{}))
                    for layer in layers:
                        if layer.kind=="nodes":
                            layer.raster.inputs = inputs
                positions,linear,seconds,cached=frame_input(meta,body,job,count,previous,cached)
                previous=meta["sequence"]
                rows=pixelmap.compose_linear(layers,positions,linear,seconds,cached,worker)
                result=b"".join(d.COLOUR.pack(*row) for row in rows)
                d.send_record(conn,{"op":"result","job":job,"sequence":previous,"count":count},result,time.monotonic()+d.FRAME_TIMEOUT)
    finally:
        if worker is not None:worker.close()
        raw.close()


def serve_listener(listener,context,token,renderer,stop=None):
    listener.settimeout(.25)
    while stop is None or not stop.is_set():
        try:raw,_=listener.accept()
        except socket.timeout:continue
        except OSError:
            if stop is not None and stop.is_set():return
            raise
        try:serve_connection(raw,context,token,renderer)
        except (OSError,ValueError,TypeError,RuntimeError,KeyError):
            # Never log peer records, source frames or pairing credentials.
            raw.close()


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bind",required=True,help="explicit local IPv4 interface (127.0.0.1 for dry tests)")
    parser.add_argument("--port",type=int,default=9470)
    parser.add_argument("--cert",required=True,help="operator-provisioned PEM TLS certificate")
    parser.add_argument("--key",required=True,help="PEM TLS private key (keep private)")
    parser.add_argument("--renderer",choices=("cpu","gpu"),default="cpu")
    args=parser.parse_args()
    endpoint=d.address(args.bind);port=d.port_number(args.port)
    supplied=os.environ.get("LUMORA_PIXEL_WORKER_TOKEN")
    token=d.hex_value(supplied,64) if supplied else secrets.token_hex(32)
    context=d.server_context(args.cert,args.key)
    with socket.socket(socket.AF_INET,socket.SOCK_STREAM) as listener:
        if hasattr(socket,"SO_EXCLUSIVEADDRUSE"):
            listener.setsockopt(socket.SOL_SOCKET,socket.SO_EXCLUSIVEADDRUSE,1)
        else:listener.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
        listener.bind((endpoint,port));listener.listen(1)
        print(f"Render-only worker {endpoint}:{port} ({args.renderer})",flush=True)
        print(f"Certificate SHA256: {d.certificate_fingerprint(args.cert)}",flush=True)
        if not supplied:print(f"Pairing token (local only; do not log/share): {token}",flush=True)
        else:print("Using operator-provided pairing token from environment",flush=True)
        try:serve_listener(listener,context,token,args.renderer)
        except KeyboardInterrupt:pass


if __name__=="__main__":
    try:main()
    except (OSError,ValueError) as error:raise SystemExit(str(error)) from None
