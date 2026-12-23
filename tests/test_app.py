"""Runs the real app on this computer, with pipes in place of input devices."""
import os
import pathlib
import shutil
import struct
import subprocess
import tempfile
import time
import unittest

APP = pathlib.Path(__file__).parents[1] / "kindle/target/release/typewriter"
WIDTH, HEIGHT = 1236, 1648
EV_SYN, EV_KEY, EV_ABS = 0, 1, 3
X, Y, TRACKING_ID = 0x35, 0x36, 0x39
KEY_ESC, KEY_ENTER, KEY_CTRL, KEY_SHIFT, KEY_Q, KEY_L, KEY_POWER = 1, 28, 29, 42, 16, 38, 116
UP, LEFT = 103, 105
LETTERS = {c: 16 + i for i, c in enumerate("qwertyuiop")} | {c: 30 + i for i, c in enumerate("asdfghjkl")}
LETTERS |= {c: 44 + i for i, c in enumerate("zxcvbnm")} | {" ": 57, "\n": KEY_ENTER, "/": 53, ".": 52, "-": 12, "[": 26, "]": 27}
CLOSE, REFRESH, BACK, TOP, MIDDLE = (1150, 50), (618, 50), (150, 50), (600, 30), (600, 900)
NEW_NOTE, FIRST_NOTE, TITLE = (300, 140), (300, 232), (300, 160)
# On the vault page: "+", then the notes outside any vault, then the vaults
NEW_VAULT, LOOSE, FIRST_VAULT = (300, 140), (300, 232), (300, 324)


class Pipe:
    def __init__(self, path):
        self.path = path
        os.mkfifo(path)
        self.fd = os.open(path, os.O_RDWR)

    def send(self, kind, code, value):
        sec, nsec = divmod(time.monotonic_ns(), 10**9)
        os.write(self.fd, struct.pack("@LLHHi", sec, nsec // 1000, kind, code, value))

    def close(self):
        if self.fd is not None:
            os.unlink(self.path)
            os.close(self.fd)
            self.fd = None


class Case(unittest.TestCase):
    options = []
    # Start in the list of notes, not on the vault page
    in_notes = True

    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir)
        (self.dir / "input").mkdir()
        self.touch, self.power = self.add("event1-touch"), self.add("event0-power")
        log = open(self.dir / "log", "w")
        self.addCleanup(log.close)
        self.log = log
        self.start()

    def start(self, count=1):
        self.app = subprocess.Popen([APP, "--test-input", self.dir / "input", "--fake-screen", self.dir / "screen",
                                     *self.options], stdout=self.log, stderr=self.log, cwd=self.dir)
        self.addCleanup(self.app.wait)
        self.addCleanup(self.app.kill)
        self.wait_log("ready", count)
        if self.in_notes:
            self.tap(LOOSE)

    def add(self, name):
        pipe = Pipe(self.dir / "input" / name)
        self.addCleanup(pipe.close)
        return pipe

    def output(self):
        return (self.dir / "log").read_text()

    def wait_log(self, text, count=1):
        end = time.time() + 8
        while self.output().count(text) < count:
            self.assertLess(time.time(), end, f"no {text!r} in:\n{self.output()}")
            time.sleep(0.02)

    def connect(self, count=1):
        keyboard = self.add("event2-keyboard")
        self.wait_log("keyboard connected", count)
        time.sleep(0.1)
        return keyboard

    def disconnect(self, keyboard, count=1):
        keyboard.close()
        self.wait_log("lost", count)
        time.sleep(0.2)

    def type(self, device, *codes):
        for code in codes:
            device.send(EV_KEY, code, 1)
            device.send(EV_KEY, code, 0)
        time.sleep(0.2)

    def write(self, device, text):
        self.type(device, *(LETTERS[c] for c in text))

    def chord(self, device, modifier, code):
        device.send(EV_KEY, modifier, 1)
        self.type(device, code)
        device.send(EV_KEY, modifier, 0)

    def drag(self, start, end):
        for code, value in ((TRACKING_ID, 7), (X, start[0]), (Y, start[1])):
            self.touch.send(EV_ABS, code, value)
        self.touch.send(EV_SYN, 0, 0)
        time.sleep(0.05)
        for code, value in ((X, end[0]), (Y, end[1]), (TRACKING_ID, -1)):
            self.touch.send(EV_ABS, code, value)
        self.touch.send(EV_SYN, 0, 0)
        time.sleep(0.25)

    def tap(self, at):
        self.drag(at, at)

    def ink(self, top, bottom):
        return (self.dir / "screen").read_bytes()[top * WIDTH:bottom * WIDTH].count(0)

    def note(self, name):
        return self.dir / "writing" / f"{name}.md"

    def wait_note(self, name, text):
        end = time.time() + 8
        while not self.note(name).exists() or self.note(name).read_text() != text:
            self.assertLess(time.time(), end, f"{list((self.dir / 'writing').iterdir())}\n{self.output()}")
            time.sleep(0.05)

    def new_note(self, keyboard, name):
        self.tap(NEW_NOTE)
        self.write(keyboard, name + "\n")

    def assert_closed(self):
        self.assertEqual(self.app.wait(5), 0, self.output())
        self.assertEqual(list((self.dir / "buffers").iterdir()), [], "a buffer is left")

    def assert_running(self):
        time.sleep(0.4)
        self.assertIsNone(self.app.poll(), self.output())


class AppTest(Case):
    def test_a_note_is_saved_while_it_is_open(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        self.write(keyboard, "hello world")
        self.wait_note("day", "hello world")
        self.assertIsNone(self.app.poll())
        self.assertTrue((self.dir / "buffers/day.md").read_text().endswith("\nhello world"))

    def test_steady_typing_is_saved_too(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        end = time.time() + 6.5
        while time.time() < end:
            self.write(keyboard, "a")
        self.assertGreater(len(self.note("day").read_text()), 5)

    def test_the_word_count_is_live(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        time.sleep(1)
        footer = lambda: (self.dir / "screen").read_bytes()[(HEIGHT - 60) * WIDTH:]
        seen = {footer()}
        for word in ("a ", "b ", "c ", "d "):  # never a pause of 0.6 s
            self.write(keyboard, word)
            seen.add(footer())
        self.assertEqual(len(seen), 5)

    def test_killing_it_loses_nothing(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        self.write(keyboard, "hello")
        self.wait_note("day", "hello")
        self.app.kill()
        self.app.wait()
        self.note("day").write_text("")  # as after a power cut in the middle of a save
        self.start(2)
        self.assertEqual(self.note("day").read_text(), "hello")
        self.assertIn('recovered "day"', self.output())

    def test_closing_saves_the_last_letters(self):
        keyboard = self.connect()
        for close in (lambda: self.chord(keyboard, KEY_CTRL, KEY_Q), lambda: self.type(self.power, KEY_POWER),
                      lambda: (self.tap(TOP), self.tap(CLOSE)), lambda: self.app.terminate()):
            self.new_note(keyboard, "x")
            self.write(keyboard, "last")
            close()
            self.assert_closed()
            newest = max((self.dir / "writing").iterdir(), key=lambda p: p.stat().st_mtime_ns)
            self.assertEqual(newest.read_text(), "last")
            newest.unlink()
            self.start(self.output().count("ready") + 1)
            time.sleep(0.2)

    def test_the_bar_opens_and_goes_back(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        self.write(keyboard, "hi")
        self.assertEqual(self.ink(0, 100), 0)
        self.tap(TOP)
        self.assertGreater(self.ink(0, 100), 1000)
        self.tap(MIDDLE)
        self.assertEqual(self.ink(0, 100), 0)
        self.tap(TOP)
        self.write(keyboard, "g")
        self.assertEqual(self.ink(0, 100), 0, "typing closes the bar")
        self.tap(TOP)
        self.tap(BACK)
        self.assertEqual(self.note("day").read_text(), "hig")
        self.tap(FIRST_NOTE)
        self.write(keyboard, "h")
        self.wait_note("day", "high")

    def test_close_from_the_notes(self):
        self.tap(CLOSE)
        self.assert_closed()

    def test_checkboxes(self):
        keyboard = self.connect()
        self.new_note(keyboard, "list")
        self.write(keyboard, "- [ ] one\ntwo\n\nend")
        self.wait_note("list", "- [ ] one\n- [ ] two\nend")
        self.tap((100, 310))
        self.wait_note("list", "- [ ] one\n- [x] two\nend")
        self.type(keyboard, UP, UP)
        self.chord(keyboard, KEY_CTRL, KEY_ENTER)
        self.wait_note("list", "- [x] one\n- [x] two\nend")

    def test_refresh_changes_no_pixels(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        self.write(keyboard, "- [ ] one\nbig red dog\n\nend")
        self.type(keyboard, UP, LEFT, LEFT)
        self.write(keyboard, "new")
        self.tap(TOP)
        time.sleep(1)
        before = (self.dir / "screen").read_bytes()
        self.tap(REFRESH)
        time.sleep(1)
        self.assertEqual((self.dir / "screen").read_bytes(), before)

    def test_swipes_turn_pages(self):
        self.note("long").write_text("\n".join(f"line {i}" for i in range(80)))
        keyboard = self.connect()
        self.tap(CLOSE)
        self.assert_closed()
        self.start(2)
        self.tap(FIRST_NOTE)
        last = (self.dir / "screen").read_bytes()
        self.drag((600, 400), (600, 1200))
        self.assertNotEqual((self.dir / "screen").read_bytes(), last)
        time.sleep(0.3)
        self.write(keyboard, "x")
        self.wait_note("long", "\n".join(f"line {i}" for i in range(80)) + "x")

    def test_text_survives_a_reconnect(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        self.write(keyboard, "h")
        self.disconnect(keyboard)
        self.assert_running()
        keyboard = self.connect(2)
        self.write(keyboard, "i")
        self.wait_note("day", "hi")

    def test_a_note_without_a_name_gets_the_date(self):
        keyboard = self.connect()
        self.tap(NEW_NOTE)
        self.tap(MIDDLE)
        self.write(keyboard, "a")
        self.wait_note(time.strftime("%Y-%m-%d"), "a")

    def names(self):
        return sorted(p.name for p in (self.dir / "writing").iterdir())

    def test_names_have_no_spaces_or_special_characters(self):
        keyboard = self.connect()
        self.new_note(keyboard, "my /new. note")
        self.write(keyboard, "a")
        self.wait_note("my-new-note", "a")
        self.assertEqual(self.names(), ["my-new-note.md"])

    def test_the_title_renames_the_file(self):
        keyboard = self.connect()
        self.new_note(keyboard, "day")
        self.write(keyboard, "text")
        self.tap(TITLE)
        self.write(keyboard, "s\nmore ")
        self.wait_note("days", "more text")
        self.type(keyboard, UP)
        self.write(keyboard, "x")
        self.type(keyboard, KEY_ESC)
        self.assertEqual(self.names(), ["daysx.md"])
        self.new_note(keyboard, "daysx")
        self.write(keyboard, "b")
        self.wait_note("daysx-2", "b")
        self.assertEqual(self.note("daysx").read_text(), "more text")

    def test_an_unused_new_note_leaves_no_file(self):
        keyboard = self.connect()
        self.tap(NEW_NOTE)
        self.assertEqual(len(self.names()), 1)
        self.type(keyboard, KEY_ESC)
        self.assertEqual(self.names(), [])
        self.new_note(keyboard, "kept")
        self.type(keyboard, KEY_ESC)
        self.assertEqual(self.names(), ["kept.md"])


class VaultTest(Case):
    in_notes = False

    def new_vault(self, keyboard, name, password=""):
        self.tap(NEW_VAULT)
        self.write(keyboard, name + "\n")
        self.write(keyboard, password + "\n")
        if password:
            self.write(keyboard, password + "\n")

    def files(self):
        root = self.dir / "writing"
        return sorted(str(p.relative_to(root)) for p in root.rglob("*"))

    def restart(self):
        self.chord(self.keyboard, KEY_CTRL, KEY_Q)
        self.assert_closed_but_for_folders()
        self.keyboard.close()
        self.start(self.output().count("ready") + 1)
        self.keyboard = self.connect(self.output().count("keyboard connected") + 1)

    def assert_closed_but_for_folders(self):
        self.assertEqual(self.app.wait(5), 0, self.output())
        self.assertEqual([p for p in (self.dir / "buffers").rglob("*") if p.is_file()], [])

    def test_a_password_is_asked_once_until_the_app_closes(self):
        self.keyboard = self.connect()
        self.new_vault(self.keyboard, "komputer", "sesame")
        self.new_note(self.keyboard, "day")
        self.write(self.keyboard, "mine")
        self.wait_note("komputer/day", "mine")
        self.assertEqual(self.files(), ["komputer", "komputer/.password", "komputer/day.md"])
        self.assertNotIn("sesame", (self.dir / "writing/komputer/.password").read_text())
        # Still unlocked after going back to the vaults
        self.type(self.keyboard, KEY_ESC, KEY_ESC)
        self.tap(FIRST_VAULT)
        self.tap(FIRST_NOTE)
        self.write(self.keyboard, " too")
        self.wait_note("komputer/day", "mine too")

        self.restart()
        self.tap(FIRST_VAULT)
        self.write(self.keyboard, "wrong\n")
        self.tap(FIRST_NOTE)  # nothing to open there
        self.write(self.keyboard, "x")
        self.type(self.keyboard, KEY_ESC)
        self.assertEqual((self.dir / "writing/komputer/day.md").read_text(), "mine too")
        self.tap(FIRST_VAULT)
        self.write(self.keyboard, "sesame\n")
        self.tap(FIRST_NOTE)
        self.write(self.keyboard, "s")
        self.wait_note("komputer/day", "mine toos")

    def test_a_vault_without_a_password_opens_at_once(self):
        self.keyboard = self.connect()
        self.new_vault(self.keyboard, "shared")
        self.restart()
        self.tap(FIRST_VAULT)
        self.new_note(self.keyboard, "day")
        self.write(self.keyboard, "a")
        self.wait_note("shared/day", "a")
        self.assertEqual(self.files(), ["shared", "shared/day.md"])

    def test_the_passwords_must_match(self):
        keyboard = self.connect()
        self.tap(NEW_VAULT)
        self.write(keyboard, "a\none\ntwo\n")
        self.assertEqual(self.files(), [])
        self.write(keyboard, "one\none\n")
        self.assertEqual(self.files(), ["a", "a/.password"])

    def test_a_killed_app_gives_text_back_to_its_vault(self):
        self.keyboard = self.connect()
        self.new_vault(self.keyboard, "komputer", "sesame")
        self.new_note(self.keyboard, "day")
        self.write(self.keyboard, "hello")
        self.wait_note("komputer/day", "hello")
        self.app.kill()
        self.app.wait()
        self.note("komputer/day").write_text("")
        self.start(2)
        self.assertEqual(self.note("komputer/day").read_text(), "hello")
        self.assertEqual(self.files(), ["komputer", "komputer/.password", "komputer/day.md"])


class PairTest(Case):
    options = ["--pair-command", "sh -c 'sleep 0.3; echo pairing' >>pair.log", "--paired-file", "paired"]

    def test_pairs_at_the_start_only(self):
        time.sleep(1)
        self.tap((300, HEIGHT - 30))
        time.sleep(1)
        self.assertEqual((self.dir / "pair.log").read_text().split(), ["pairing"])
        self.connect()
        self.assertTrue((self.dir / "paired").exists())


if __name__ == "__main__":
    unittest.main()
