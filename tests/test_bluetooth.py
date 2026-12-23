"""The Bluetooth helper and the picker, against a stand-in for the Kindle's library."""
import pathlib
import subprocess
import tempfile
import time
import unittest

from test_app import HEIGHT, KEY_ESC, WIDTH, Case

ROOT = pathlib.Path(__file__).parents[1]
FOOTER, SHEET = (300, HEIGHT - 30), HEIGHT - 828
CROSS, OUTSIDE, HANDLE = (WIDTH - 90, SHEET + 50), (600, SHEET - 100), (300, SHEET + 50)
YES, CANCEL = (200, HEIGHT - 130), (1100, HEIGHT - 130)
REAL, LOW_ENERGY, BROKEN, OLD, KNOWN = ((300, SHEET + 146 + 92 * i) for i in range(5))
BUILD = tempfile.TemporaryDirectory()


def setUpModule():
    subprocess.run([ROOT / "kindle/bluetooth/build.sh", "--host", f"{BUILD.name}/helper"], check=True)
    subprocess.run(["clang", "-shared", "-fPIC", "-Wall", "-o", f"{BUILD.name}/libace_bt.so",
                    ROOT / "tests/fake_ace_bt.c", "-lpthread"], check=True)


def tearDownModule():
    BUILD.cleanup()


class HelperTest(unittest.TestCase):
    def helper(self, *lines, **env):
        """Sends each line after the text before it has been printed."""
        with tempfile.TemporaryDirectory() as folder:
            p = subprocess.Popen([f"{BUILD.name}/helper"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.DEVNULL, text=True, cwd=folder,
                                 env={"LD_LIBRARY_PATH": BUILD.name, "PATH": "/usr/bin:/bin", **env})
            out = ""
            for wait, line in lines:
                while wait not in out:
                    got = p.stdout.readline()
                    self.assertTrue(got, f"no {wait!r} in:\n{out}")
                    out += got
                if line:
                    p.stdin.write(line + "\n")
                    p.stdin.flush()
            p.stdin.close()
            out += p.stdout.read()
            p.stdout.close()
            p.wait(5)
            return out, (pathlib.Path(folder) / "bluetooth-calls").read_text().splitlines()

    def test_lists_and_stops_when_its_input_closes(self):
        out, calls = self.helper(("Known Keys", None))
        self.assertIn("device AA:BB:CC:00:00:01 002540 1 0 Real Keys\n", out)
        self.assertIn("device AA:BB:CC:00:00:02 000000 2 0 Low Energy Keys\n", out)
        self.assertIn("device AA:BB:CC:00:00:05 000540 1 1 Known Keys\n", out)
        self.assertEqual(calls, ["open 1", "scan 1", "scan 0", "close 0"])

    def test_stops_when_nobody_reads_it_any_more(self):
        with tempfile.TemporaryDirectory() as folder:
            p = subprocess.Popen([f"{BUILD.name}/helper"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.DEVNULL, cwd=folder, env={"LD_LIBRARY_PATH": BUILD.name})
            while p.stdout.readline() != b"scanning\n":
                pass
            p.stdout.close()
            time.sleep(0.5)  # it finds devices now
            p.stdin.close()
            p.wait(5)
            calls = (pathlib.Path(folder) / "bluetooth-calls").read_text().splitlines()
        self.assertEqual(calls, ["open 1", "scan 1", "scan 0", "close 0"])

    def test_confirms_a_code(self):
        out, calls = self.helper(("Known", "pair AA:BB:CC:00:00:01 1"), ("confirm 042817", "yes"),
                                 ("connected AA:BB:CC:00:00:01", None))
        self.assertLess(out.index("paired AA:BB:CC:00:00:01"), out.index("connected"))
        self.assertEqual(calls[2:], ["scan 0", "pair 11", "ssp 1142817", "close 0"])

    def test_refuses_a_code(self):
        _, calls = self.helper(("Known", "pair AA:BB:CC:00:00:01 1"), ("confirm", "no"), ("failed Canceled", None))
        self.assertIn("ssp 142817", calls)
        self.assertIn("cancel 1", calls)

    def test_shows_a_code_to_type(self):
        self.helper(("Known", "pair AA:BB:CC:00:00:02 2"), ("type 123456", None), ("connected", None))

    def test_makes_a_code_for_old_keyboards(self):
        _, calls = self.helper(("Known", "pair AA:BB:CC:00:00:04 1"), ("type ", None), ("connected", None))
        self.assertIn("pin 1", calls)

    def test_pairs_again_from_scratch(self):
        _, calls = self.helper(("Known", "again AA:BB:CC:00:00:05 1"), ("connected", None))
        self.assertLess(calls.index("unpair 5"), calls.index("pair 51"))

    def test_says_why_it_failed(self):
        self.helper(("Known", "pair AA:BB:CC:00:00:03 1"), ("failed The keyboard did not pair (-206)", "scan"),
                    ("scanning", None))
        self.assertIn("error ", self.helper(FAKE_NO_SERVICE="1")[0])


class PickerTest(Case):
    def setUp(self):
        self.options = ["--picker-command", f"env LD_LIBRARY_PATH={BUILD.name} {BUILD.name}/helper 2>>helper.log"]
        super().setUp()

    def calls(self):
        path = self.dir / "bluetooth-calls"
        return path.read_text().splitlines() if path.exists() else []

    def wait_call(self, text, count=1):
        end = time.time() + 8
        while self.calls().count(text) < count:
            self.assertLess(time.time(), end, f"no {text!r} in {self.calls()}")
            time.sleep(0.05)

    def open(self, count=1):
        self.tap(FOOTER)
        self.wait_call("scan 1", count)
        time.sleep(0.8)

    def test_scans_only_while_it_is_open(self):
        time.sleep(1)
        self.assertEqual(self.calls(), [])
        before = (self.dir / "screen").read_bytes()
        for i, close in enumerate((CROSS, OUTSIDE), 1):
            self.open(self.calls().count("scan 1") + 1)
            self.assertNotEqual((self.dir / "screen").read_bytes(), before)
            self.tap(HANDLE)
            self.assertEqual(self.calls().count("close 0"), i - 1)
            self.tap(close)
            self.wait_call("close 0", i)
            scans = len(self.calls())
            time.sleep(1.5)
            self.assertEqual(len(self.calls()), scans)
            self.assertEqual((self.dir / "screen").read_bytes(), before)
        self.assert_running()

    def test_keeps_searching(self):
        self.open()
        self.wait_call("scan 1", 3)

    def test_closing_the_app_ends_the_search(self):
        self.open()
        self.app.terminate()
        self.assert_closed()
        self.wait_call("close 0")

    def test_a_crash_ends_the_search(self):
        self.open()
        self.app.kill()
        self.wait_call("close 0")

    def test_pairs_by_touch(self):
        self.open()
        self.tap(REAL)
        self.wait_call("pair 11")
        time.sleep(0.4)
        self.tap(YES)
        self.wait_call("close 0")
        self.assertEqual((self.dir / "keyboard.txt").read_text(), "AA:BB:CC:00:00:01\n")
        self.assertTrue((self.dir / "paired").exists())
        self.assert_running()

    def test_cancels_and_tries_another(self):
        self.open()
        self.tap(REAL)
        time.sleep(0.4)
        self.tap(CANCEL)
        self.wait_call("cancel 1")
        self.assertFalse((self.dir / "keyboard.txt").exists())
        self.tap(BROKEN)
        self.wait_call("pair 31")
        time.sleep(0.4)
        self.tap(LOW_ENERGY)
        self.wait_call("pair 22")
        self.wait_call("close 0")

    def test_a_paired_one_takes_two_taps(self):
        self.open()
        self.tap(KNOWN)
        time.sleep(0.4)
        self.assertNotIn("unpair 5", self.calls())
        self.tap(KNOWN)
        self.wait_call("unpair 5")
        self.wait_call("pair 51")

    def test_the_connected_one_is_first(self):
        self.connect()
        self.open()
        self.tap(REAL)  # the connected one is here now
        time.sleep(0.4)
        self.assertFalse([c for c in self.calls() if c.startswith("pair")])
        self.tap(LOW_ENERGY)
        self.wait_call("pair 11")

    def test_over_an_open_note(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        self.write(keyboard, "ab")
        self.open()
        self.write(keyboard, "zz")
        self.type(keyboard, KEY_ESC)
        self.wait_call("close 0")
        self.write(keyboard, "c")
        self.wait_note("day", "abc")

    def test_closes_when_a_keyboard_connects(self):
        self.open()
        self.connect()
        self.wait_call("close 0")

    def test_a_missing_helper_can_be_closed(self):
        self.app.kill()
        self.app.wait()
        self.options = ["--picker-command", "./missing"]
        self.start(2)
        before = (self.dir / "screen").read_bytes()
        self.tap(FOOTER)
        time.sleep(0.5)
        self.assertNotEqual((self.dir / "screen").read_bytes(), before)
        self.tap(CROSS)
        self.assertEqual((self.dir / "screen").read_bytes(), before)


del Case  # or its tests would run here too

if __name__ == "__main__":
    unittest.main()
