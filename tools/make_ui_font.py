#!/usr/bin/env python3
"""Draws the glyphs of `rust/xenia-cli/assets/ui-font.bin` from Noto Sans.

Usage: make_ui_font.py NotoSans-Regular.ttf NotoSans-SemiBold.ttf OUTPUT

Two faces, each: u16 number of glyphs, then per glyph u16 character, i8 left, i8 top, u8 width,
u8 height, u8 advance and the coverage in 4 bits per pixel (little endian, low half first).
"""
import struct
import sys

from PIL import Image, ImageDraw, ImageFont

CHARACTERS = [*range(0x20, 0x7F), *range(0xA0, 0x180)]
CHARACTERS += [0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026, 0x20AC, 0x2122]


def face(path, size):
    font = ImageFont.truetype(path, size)
    out = struct.pack("<H", len(CHARACTERS))
    for code in CHARACTERS:
        text = chr(code)
        left, top, right, bottom = font.getbbox(text)
        width, height = max(right - left, 0), max(bottom - top, 0)
        image = Image.new("L", (max(width, 1), max(height, 1)))
        ImageDraw.Draw(image).text((-left, -top), text, font=font, fill=255)
        if image.getbbox() is None:
            left = top = width = height = 0
        pixels = [(value + 8) // 17 for value in image.tobytes()][: width * height]
        pixels += [0] * (len(pixels) % 2)
        out += struct.pack("<HbbBBB", code, left, top, width, height, round(font.getlength(text)))
        out += bytes(a | b << 4 for a, b in zip(pixels[::2], pixels[1::2]))
    return out


regular, bold, output = sys.argv[1:]
with open(output, "wb") as file:
    file.write(face(regular, 24) + face(bold, 28))
