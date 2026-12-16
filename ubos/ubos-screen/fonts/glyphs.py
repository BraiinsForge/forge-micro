# Copyright (C) 2026  Braiins Systems s.r.o.
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful,
# but WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
# GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License
# along with this program.  If not, see <https://www.gnu.org/licenses/>.
#
# Braiins Systems s.r.o. reserves the right to grant any party a license
# to this program, or any part thereof, under any terms, and such a grant
# shall be considered distinct from the grant above.

"""
Render a glyph file for the display from an OpenType font.

The firmware has no font rasterizer, so it draws text from these files,
in the format that `Font` in ubos-screen/src/font.rs reads. A file holds
printable ASCII and the degree sign at whole-pixel advances, without
kerning. Needs Pillow:

    python3 glyphs.py BraiinsSans-Regular.otf 24 braiins-sans-regular-24.bin
"""

import argparse

from PIL import Image, ImageDraw, ImageFont

CHARACTERS = [chr(code) for code in range(0x20, 0x7F)] + ["°"]
COVERAGE_MAX = 0x0F
OPAQUE = 0xFF


def glyph_file(font: ImageFont.FreeTypeFont) -> bytes:
    """The line height of `font`, then the record of each character."""
    ascent, descent = font.getmetrics()
    height = ascent + descent
    data = bytearray([height])
    for character in CHARACTERS:
        width = round(font.getlength(character))
        image = Image.new("L", (width, height))
        ImageDraw.Draw(image).text((0, ascent), character, OPAQUE, font, "ls")
        data += bytes([ord(character), width])
        for y in range(height):
            row = [round(image.getpixel((x, y)) * COVERAGE_MAX / OPAQUE) for x in range(width)]
            row.append(0)
            data += bytes(row[x] << 4 | row[x + 1] for x in range(0, width, 2))
    return bytes(data)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.strip().splitlines()[0])
    parser.add_argument("font", help="OpenType font file")
    parser.add_argument("size", type=int, help="size in pixels")
    parser.add_argument("output", help="glyph file to write")
    args = parser.parse_args()
    font = ImageFont.truetype(args.font, args.size, layout_engine=ImageFont.Layout.BASIC)
    with open(args.output, "wb") as output:
        output.write(glyph_file(font))


if __name__ == "__main__":
    main()
