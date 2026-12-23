"""Keyboard reports and the HID control channel. No I/O, so it can be tested."""

# Linux key code -> HID usage
USAGE = {1: 0x29, 14: 0x2A, 15: 0x2B, 28: 0x28, 57: 0x2C, 12: 0x2D, 13: 0x2E, 26: 0x2F, 27: 0x30, 43: 0x31,
         39: 0x33, 40: 0x34, 41: 0x35, 51: 0x36, 52: 0x37, 53: 0x38, 58: 0x39, 87: 0x44, 88: 0x45, 99: 0x46,
         70: 0x47, 119: 0x48, 110: 0x49, 102: 0x4A, 104: 0x4B, 111: 0x4C, 107: 0x4D, 109: 0x4E, 106: 0x4F,
         105: 0x50, 108: 0x51, 103: 0x52, 69: 0x53, 98: 0x54, 55: 0x55, 74: 0x56, 78: 0x57, 96: 0x58,
         79: 0x59, 80: 0x5A, 81: 0x5B, 75: 0x5C, 76: 0x5D, 77: 0x5E, 71: 0x5F, 72: 0x60, 73: 0x61, 82: 0x62,
         83: 0x63, 86: 0x64}
USAGE.update({code: 0x1E + i for i, code in enumerate(range(2, 12))})  # 1-9, 0
USAGE.update({code: 0x3A + i for i, code in enumerate(range(59, 69))})  # F1-F10
_LETTERS = {30: "a", 48: "b", 46: "c", 32: "d", 18: "e", 33: "f", 34: "g", 35: "h", 23: "i", 36: "j", 37: "k",
            38: "l", 50: "m", 49: "n", 24: "o", 25: "p", 16: "q", 19: "r", 31: "s", 20: "t", 22: "u", 47: "v",
            17: "w", 45: "x", 21: "y", 44: "z"}
USAGE.update({code: 4 + ord(c) - ord("a") for code, c in _LETTERS.items()})

MODIFIERS = {29: 0x01, 42: 0x02, 56: 0x04, 125: 0x08, 97: 0x10, 54: 0x20, 100: 0x40, 126: 0x80}

SHIFT = 42
CHARS = {c: (code, False) for code, c in _LETTERS.items()}
CHARS.update({c.upper(): (code, True) for code, c in _LETTERS.items()})
for _codes, _plain, _upper in ((range(2, 14), "1234567890-=", "!@#$%^&*()_+"), ((26, 27, 43), "[]\\", "{}|"),
                               ((39, 40, 41), ";'`", ":\"~"), ((51, 52, 53), ",./", "<>?")):
    CHARS.update({c: (code, False) for code, c in zip(_codes, _plain)})
    CHARS.update({c: (code, True) for code, c in zip(_codes, _upper)})
CHARS.update({" ": (57, False), "\n": (28, False), "\t": (15, False)})

DESCRIPTOR = bytes.fromhex(
    "05010906a1018501"  # keyboard, report 1
    "050719e029e71500250175019508" "8102"  # 8 modifier bits
    "950175088101"  # reserved byte
    "95057501050819012905" "9102" "950175039101"  # LEDs
    "95067508150026ff000507190029ff" "8100" "c0")  # 6 keys


class Keyboard:
    def __init__(self):
        self.modifiers = 0
        self.keys = []

    def report(self):
        keys = self.keys[-6:]
        return bytes([0xA1, 1, self.modifiers, 0, *keys, *[0] * (6 - len(keys))])

    def key(self, code, down):
        """The report to send, or None if nothing changed (such as key repeat)."""
        before = self.report()
        if code in MODIFIERS:
            bit = MODIFIERS[code]
            self.modifiers = self.modifiers | bit if down else self.modifiers & ~bit
        elif code in USAGE:
            usage = USAGE[code]
            if down and usage not in self.keys:
                self.keys.append(usage)
            elif not down and usage in self.keys:
                self.keys.remove(usage)
        after = self.report()
        return after if after != before else None

    def release_all(self):
        self.modifiers, self.keys = 0, []
        return self.report()


def control_reply(message, keyboard):
    """Answer a request on the control channel. Returns (reply, hang_up)."""
    kind, param = message[0] >> 4, message[0] & 0x0F
    if kind == 1:  # HID_CONTROL, 5 is "virtual cable unplug"
        return None, param == 5
    if kind == 4:  # GET_REPORT
        return keyboard.report(), False
    if kind == 6:  # GET_PROTOCOL
        return b"\xa0\x01", False
    if kind in (5, 7, 9):  # SET_REPORT, SET_PROTOCOL, SET_IDLE
        return b"\x00", False
    if kind == 8:  # GET_IDLE
        return b"\xa0\x00", False
    if kind == 10:  # DATA has no reply
        return None, False
    return b"\x03", False  # unsupported request


SDP_RECORD = f"""<?xml version="1.0" encoding="UTF-8"?>
<record>
  <attribute id="0x0001"><sequence><uuid value="0x1124"/></sequence></attribute>
  <attribute id="0x0004"><sequence>
    <sequence><uuid value="0x0100"/><uint16 value="0x0011"/></sequence>
    <sequence><uuid value="0x0011"/></sequence>
  </sequence></attribute>
  <attribute id="0x0005"><sequence><uuid value="0x1002"/></sequence></attribute>
  <attribute id="0x0006"><sequence>
    <uint16 value="0x656e"/><uint16 value="0x006a"/><uint16 value="0x0100"/>
  </sequence></attribute>
  <attribute id="0x0009"><sequence>
    <sequence><uuid value="0x1124"/><uint16 value="0x0101"/></sequence>
  </sequence></attribute>
  <attribute id="0x000d"><sequence><sequence>
    <sequence><uuid value="0x0100"/><uint16 value="0x0013"/></sequence>
    <sequence><uuid value="0x0011"/></sequence>
  </sequence></sequence></attribute>
  <attribute id="0x0100"><text value="Laptop Keyboard"/></attribute>
  <attribute id="0x0101"><text value="Keyboard"/></attribute>
  <attribute id="0x0102"><text value="Linux"/></attribute>
  <attribute id="0x0200"><uint16 value="0x0100"/></attribute>
  <attribute id="0x0201"><uint16 value="0x0111"/></attribute>
  <attribute id="0x0202"><uint8 value="0x40"/></attribute>
  <attribute id="0x0203"><uint8 value="0x00"/></attribute>
  <attribute id="0x0204"><boolean value="true"/></attribute>
  <attribute id="0x0205"><boolean value="true"/></attribute>
  <attribute id="0x0206"><sequence><sequence>
    <uint8 value="0x22"/><text encoding="hex" value="{DESCRIPTOR.hex()}"/>
  </sequence></sequence></attribute>
  <attribute id="0x0207"><sequence><sequence>
    <uint16 value="0x0409"/><uint16 value="0x0100"/>
  </sequence></sequence></attribute>
  <attribute id="0x020b"><uint16 value="0x0100"/></attribute>
  <attribute id="0x020c"><uint16 value="0x0c80"/></attribute>
  <attribute id="0x020d"><boolean value="true"/></attribute>
  <attribute id="0x020e"><boolean value="true"/></attribute>
</record>
"""
