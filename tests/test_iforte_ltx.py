import pathlib
import unittest

from lumora.fixtures import FixtureRegistry
from lumora.link import unregistered_fixtures
from lumora.patch import Patch
from lumora.profile import Profile, render_frames

ROOT = pathlib.Path(__file__).resolve().parent.parent
RIG = ROOT / "rigs" / "iforte-ltx-24"

# Default DMX value for channels 1..54, Robe DMX protocol version 1.7, mode 1.
DEFAULTS = [
    128, 0, 128, 0, 0, 0, 10, 128, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128,
    0, 0, 0, 0, 0, 128, 0, 128, 0, 0, 0, 128, 0, 0, 128, 0, 128, 0,
    0, 0, 128, 0, 128, 0, 128, 0, 128, 0, 128, 0, 128, 0, 128, 32, 0, 0]


class IForteLtxTest(unittest.TestCase):
    def setUp(self):
        self.profile = Profile.loads(
            (ROOT / "profiles" / "robe-iforte-ltx-mode-1.json").read_text("utf-8"))
        self.patch = Patch.loads((RIG / "patch.json").read_text("utf-8"))
        self.registry = FixtureRegistry.loads(
            (RIG / "fixtures.json").read_text("utf-8"))
        self.profiles = {f: self.profile for f, _u, _a, _c in self.patch.entries()}

    def test_every_channel_is_mapped_once(self):
        used = [c for _n, coarse, fine, _d in self.profile.attributes()
                for c in (coarse, fine) if c is not None]
        self.assertEqual(sorted(used), list(range(1, 55)))

    def test_patch(self):
        entries = self.patch.entries()
        self.assertEqual(len(entries), 24)
        self.assertEqual(entries[0], ("iforte-ltx-01", 1, 1, 54))
        self.assertEqual(entries[8], ("iforte-ltx-09", 1, 433, 54))
        self.assertEqual(entries[9], ("iforte-ltx-10", 2, 1, 54))
        self.assertEqual(entries[23], ("iforte-ltx-24", 3, 271, 54))
        self.assertEqual(unregistered_fixtures(self.patch, self.registry), [])
        self.assertEqual([self.registry.number(e[0]) for e in entries],
                         list(range(1, 25)))

    def test_default_frames(self):
        frames = render_frames(self.patch, self.profiles, {})
        self.assertEqual(list(frames[1]), DEFAULTS * 9 + [0] * 26)
        self.assertEqual(list(frames[2]), DEFAULTS * 9 + [0] * 26)
        self.assertEqual(list(frames[3]), DEFAULTS * 6 + [0] * 188)

    def test_values_reach_the_right_channels(self):
        frames = render_frames(self.patch, self.profiles, {
            ("iforte-ltx-10", "dimmer"): 0x1234,
            ("iforte-ltx-10", "cyan"): 0xFF00})
        self.assertEqual(list(frames[2][52:54]), [0x12, 0x34])
        self.assertEqual(frames[2][13], 255)
        self.assertEqual(list(frames[1]), DEFAULTS * 9 + [0] * 26)


if __name__ == "__main__":
    unittest.main()
