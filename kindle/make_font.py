#!/usr/bin/env python3
"""Draw the built-in font as 1-bit glyph cells, one byte per pixel (0 ink, 255 paper).

A2 and DU can only drive pixels to black or white, so there is no antialiasing.
"""
import pathlib
from PIL import Image, ImageDraw, ImageFont

CELL_W, CELL_H, SIZE = 24, 48, 40
font = ImageFont.truetype("/usr/share/fonts/TTF/DejaVuSansMono.ttf", SIZE)
out = bytearray()
for code in range(0x20, 0x7F):
    cell = Image.new("L", (CELL_W, CELL_H), 255)
    ImageDraw.Draw(cell).text((0, 38), chr(code), font=font, fill=0, anchor="ls")
    out += cell.point(lambda v: 0 if v < 140 else 255).tobytes()
pathlib.Path(__file__).with_name("src").joinpath("font.bin").write_bytes(out)
print(len(out), "bytes")
