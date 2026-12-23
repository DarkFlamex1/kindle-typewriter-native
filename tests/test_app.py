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
EV_KEY, EV_ABS, TRACKING_ID = 1, 3, 0x39
KEY_Q, KEY_CTRL, KEY_H, KEY_I, KEY_POWER = 16, 29, 35, 23, 116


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


class AppTest(unittest.TestCase):
    def setUp(self):
        self.dir = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir)
        (self.dir / "input").mkdir()
        self.touch, self.power = self.add("event1-touch"), self.add("event0-power")
        log = open(self.dir / "log", "w")
        self.addCleanup(log.close)
        self.app = subprocess.Popen([APP, "--test-input", self.dir / "input", "--fake-screen", self.dir / "screen"],
                                    stdout=log, stderr=log, cwd=self.dir)
        self.addCleanup(self.app.wait)
        self.addCleanup(self.app.kill)
        self.wait_log("waiting for a keyboard")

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
        self.wait_log("as Keyboard", count)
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

    def finger(self, seconds):
        self.touch.send(EV_ABS, TRACKING_ID, 7)
        time.sleep(seconds)
        self.touch.send(EV_ABS, TRACKING_ID, -1)

    def ink(self, top, bottom):
        return (self.dir / "screen").read_bytes()[top * WIDTH:bottom * WIDTH].count(0)

    def assert_closed(self, reason):
        self.assertEqual(self.app.wait(3), 0)
        self.assertIn(reason, self.output())

    def assert_running(self):
        time.sleep(0.4)
        self.assertIsNone(self.app.poll(), self.output())

    def test_tap_closes_while_waiting(self):
        self.finger(0.05)
        self.assert_closed("closed by a tap")

    def test_tap_closes_after_the_keyboard_is_lost(self):
        keyboard = self.connect()
        self.type(keyboard, KEY_H, KEY_I)
        self.assertGreater(self.ink(0, 200), 0)
        self.assertEqual(self.ink(HEIGHT - 60, HEIGHT), 0)
        self.disconnect(keyboard)
        self.assertGreater(self.ink(HEIGHT - 60, HEIGHT), 0, "no message about the lost keyboard")
        self.assert_running()
        self.finger(0.05)
        self.assert_closed("closed by a tap")

    def test_text_survives_a_reconnect(self):
        keyboard = self.connect()
        self.type(keyboard, KEY_H)
        before = self.ink(0, 105)
        self.disconnect(keyboard)
        keyboard = self.connect(2)
        self.type(keyboard, KEY_H)
        self.assertEqual(self.ink(0, 105), 2 * before)
        self.assertEqual(self.ink(HEIGHT - 60, HEIGHT), 0, "message still there")

    def test_only_a_long_touch_closes_while_typing(self):
        keyboard = self.connect()
        self.type(keyboard, KEY_H)
        self.finger(0.1)
        self.assert_running()
        self.finger(1.4)
        self.assert_closed("closed by holding")

    def test_power_button_closes_after_the_keyboard_is_lost(self):
        self.disconnect(self.connect())
        self.type(self.power, KEY_POWER)
        self.assert_closed("closed by the power button")

    def test_ctrl_q(self):
        keyboard = self.connect()
        keyboard.send(EV_KEY, KEY_CTRL, 1)
        self.type(keyboard, KEY_Q)
        self.assert_closed("")


if __name__ == "__main__":
    unittest.main()
