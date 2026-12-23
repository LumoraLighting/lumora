"""An example plugin: every dimmer slowly breathes over the cues.

In Lumora: plugin breathe on. See engine/src/wire.rs for all messages.

To start it yourself while you work on it: plugin breathe values, and then
python3 plugins/breathe/breathe.py in another terminal.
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
        # Lumora gives the address to plugins that it starts.
        address = os.environ.get("LUMORA_ENGINE")
        if not address:
            address = (HOME / "plugins" / f"{name}.json").read_text()
        address = json.loads(address)
        self.connection = socket.create_connection(("127.0.0.1", address["port"]), 5)
        self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.lines = self.connection.makefile("r", encoding="utf-8")
        self.welcome = self.say({"lumora": 9, "key": address["key"]})

    def say(self, message):
        """Send one message and return the answer to it."""
        try:
            self.connection.sendall((json.dumps(message) + "\n").encode())
            line = self.lines.readline()
        except ConnectionError:
            line = ""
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
    phase = 0
    frame = 0
    breathes = False
    last = time.monotonic()
    while True:
        # What its part on the canvas has set, or as it was made.
        settings = engine.say({"Ask": "Settings"})["Settings"]
        now = time.monotonic()
        phase = (phase + (now - last) / max(1, number(settings, "seconds", 6))) % 1
        last = now
        if settings.get("on", True):
            low, high = number(settings, "low", 20), number(settings, "high", 100)
            percent = low + (high - low) * (0.5 - 0.5 * math.cos(phase * math.tau))
            level = round(min(100, max(0, percent)) / 100 * 65535)
            engine.say({"Set": {"values": [[unit, "dimmer", level] for unit in dimmers]}})
            breathes = True
        elif breathes:
            # The cues show again.
            engine.say({"Set": {"gone": [[unit, "dimmer"] for unit in dimmers]}})
            breathes = False
        # The part goes on by itself in between.
        if frame % 20 == 0:
            engine.say({"Show": {"phase": round(phase, 3)}})
        frame += 1
        time.sleep(1 / 40)


def number(settings, name, otherwise):
    value = settings.get(name)
    return value if isinstance(value, (int, float)) else otherwise


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
