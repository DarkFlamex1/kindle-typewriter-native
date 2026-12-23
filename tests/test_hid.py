import pathlib
import sys
import unittest
import xml.dom.minidom

sys.path.insert(0, str(pathlib.Path(__file__).parents[1] / "laptop"))
import hid


class HidTest(unittest.TestCase):
    def test_press_and_release(self):
        k = hid.Keyboard()
        self.assertEqual(k.key(42, True).hex(), "a1010200000000000000")
        self.assertEqual(k.key(30, True).hex(), "a1010200040000000000")
        self.assertIsNone(k.key(30, True))
        self.assertEqual(k.key(42, False).hex(), "a1010000040000000000")
        self.assertEqual(k.key(30, False), k.release_all())

    def test_fast_overlapping_keys(self):
        k = hid.Keyboard()
        k.key(35, True)
        self.assertEqual(k.key(23, True)[4:6], bytes([0x0B, 0x0C]))
        self.assertEqual(k.key(35, False)[4:6], bytes([0x0C, 0]))

    def test_usages(self):
        for code, usage in {2: 0x1E, 11: 0x27, 28: 0x28, 57: 0x2C, 16: 0x14, 44: 0x1D, 59: 0x3A, 68: 0x43}.items():
            self.assertEqual(hid.USAGE[code], usage)
        self.assertEqual(len(set(hid.USAGE.values())), len(hid.USAGE))

    def test_every_printable_character_can_be_typed(self):
        self.assertEqual([c for c in map(chr, range(32, 127)) if c not in hid.CHARS], [])

    def test_control_channel(self):
        k = hid.Keyboard()
        self.assertEqual(hid.control_reply(b"\x71", k), (b"\x00", False))
        self.assertEqual(hid.control_reply(b"\x15", k), (None, True))
        self.assertEqual(hid.control_reply(b"\x41\x01", k), (k.report(), False))

    def test_record_is_xml(self):
        xml.dom.minidom.parseString(hid.SDP_RECORD.encode())

    def test_descriptor_describes_the_report(self):
        bits = size = count = 0
        d, i = hid.DESCRIPTOR, 0
        while i < len(d):
            n = (0, 1, 2, 4)[d[i] & 3]
            value = int.from_bytes(d[i + 1:i + 1 + n], "little")
            tag = d[i] & 0xFC
            size = value if tag == 0x74 else size
            count = value if tag == 0x94 else count
            bits += size * count if tag == 0x80 else 0
            i += 1 + n
        self.assertEqual(bits // 8, len(hid.Keyboard().report()) - 2)


if __name__ == "__main__":
    unittest.main()
