#!/usr/bin/env python3
"""Draw the built-in fonts as 1-bit glyphs. Needs Pillow, fontTools and the Noto fonts.

A2 and DU can only drive pixels to black or white, so there is no antialiasing.

font.bin, little endian: the number of faces, then for each face the number of
glyphs and the glyphs (code point, advance, left, top above the baseline, width,
height, offset of the bitmap), sorted by code point. The bitmaps follow, 1 is
ink, each line starting on a new byte. Offsets count from the start of the file.
"""
import pathlib
import struct
from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw, ImageFont

NOTO, SPARE = "/usr/share/fonts/noto/", "/usr/share/fonts/TTF/DejaVuSans.ttf"
# In the order of `Face` in src/font.rs
FACES = [("NotoSerif-Regular", 41), ("NotoSerif-Bold", 41), ("NotoSerif-Italic", 41), ("NotoSerif-BoldItalic", 41),
         ("NotoSansMono-Regular", 36), ("NotoSerif-Bold", 66), ("NotoSerif-Bold", 54), ("NotoSerif-Bold", 46),
         ("NotoSans-Regular", 30)]
CODES = [*range(0x20, 0x7F), *range(0xA0, 0x180), *range(0x2010, 0x2016), *range(0x2018, 0x201F), 0x2020, 0x2022,
         0x2026, 0x2032, 0x2033, 0x2039, 0x203A, 0x20AC, 0x2122, 0x2190, 0x2191, 0x2192, 0x2193, 0x2212, 0x2248,
         0x2260, 0x2264, 0x2265, 0x25A1]

entries, bitmaps = [], bytearray()
for name, size in FACES:
    path = f"{NOTO}{name}.ttf"
    known = TTFont(path).getBestCmap()
    main, spare = ImageFont.truetype(path, size), ImageFont.truetype(SPARE, size)
    face = []
    for code in CODES:
        font = main if code in known else spare
        left, up, right, down = font.getbbox(chr(code), anchor="ls")
        w, h = right - left, down - up
        face.append((code, round(font.getlength(chr(code))), left, -up, w, h, len(bitmaps)))
        if w and h:
            cell = Image.new("L", (w, h), 0)
            ImageDraw.Draw(cell).text((-left, -up), chr(code), font=font, fill=255, anchor="ls")
            bitmaps += cell.point(lambda v: 255 if v > 115 else 0).convert("1").tobytes()
    entries.append(face)

GLYPH = "<IhhhHHI"
start = 4 + sum(4 + len(face) * struct.calcsize(GLYPH) for face in entries)
out = bytearray(struct.pack("<I", len(entries)))
for face in entries:
    out += struct.pack("<I", len(face))
    for *glyph, at in face:
        out += struct.pack(GLYPH, *glyph, start + at)
pathlib.Path(__file__).with_name("src").joinpath("font.bin").write_bytes(out + bitmaps)
print(len(out + bitmaps), "bytes")
