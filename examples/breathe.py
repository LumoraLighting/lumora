"""An example plugin: every dimmer slowly breathes over the cues.

In Lumora:   plugin breathe values
Then here:   python3 examples/breathe.py
Stop with Ctrl-C, and the cues show again. See engine/src/wire.rs for all messages.
"""
import json
import math
import os
import pathlib
import socket
import time

HOME = pathlib.Path(os.environ.get("LUMORA_HOME") or pathlib.Path.home() / ".lumora")


class Engine:
    def __init__(self, name):
        address = json.loads((HOME / "plugins" / f"{name}.json").read_text())
        self.connection = socket.create_connection(("127.0.0.1", address["port"]), 5)
        self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.lines = self.connection.makefile("r", encoding="utf-8")
        self.welcome = self.say({"lumora": 2, "key": address["key"]})

    def say(self, message):
        """Send one message and return the answer to it."""
        self.connection.sendall((json.dumps(message) + "\n").encode())
        line = self.lines.readline()
        if not line:
            raise SystemExit("The engine closed the connection")
        answer = json.loads(line)
        if "Err" in answer:
            raise SystemExit(f"The engine says: {answer['Err']}")
        return answer["Ok"]


def main():
    try:
        engine = Engine("breathe")
    except (FileNotFoundError, ConnectionRefusedError):
        raise SystemExit("Type this in Lumora first: plugin breathe values")
    units = engine.say({"Ask": "Rig"})["Rig"]
    dimmers = [unit["id"] for unit in units if "dimmer" in unit["attributes"]]
    print(f"{len(dimmers)} dimmers breathe. Stop with Ctrl-C", flush=True)
    start = time.monotonic()
    while True:
        # From 20 to 100 percent and back in 6 seconds.
        wave = 0.6 - 0.4 * math.cos((time.monotonic() - start) * math.tau / 6)
        level = round(wave * 65535)
        engine.say({"Set": {"values": [[unit, "dimmer", level] for unit in dimmers]}})
        time.sleep(1 / 40)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
