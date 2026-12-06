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
Write a text in the build id symbol of a firmware ELF.

A firmware build does not know its version, so its ELF holds a symbol of
a fixed size for it. This script writes the version in that symbol
before a tool flashes the ELF or makes an image from it. The bytes after
the text are NUL, and no other byte of the file changes.
"""

import argparse
import sys

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile

SYMBOL = "UBOS_BUILD_ID"


def symbol_span(path: str) -> tuple[int, int]:
    """The file offset and the size of the build id symbol in the ELF at `path`.

    Exits with an error unless the ELF holds exactly one such symbol, in a
    section that holds data, because the stamp would otherwise change
    bytes that the firmware does not read.
    """
    with open(path, "rb") as stream:
        try:
            elf = ELFFile(stream)
        except ELFError:
            sys.exit(f"Error: {path} is not an ELF file. Give the ELF of the firmware.")
        symtab = elf.get_section_by_name(".symtab")
        if symtab is None:
            sys.exit(f"Error: {path} has no symbol table. Use an ELF that is not stripped.")
        symbols = symtab.get_symbol_by_name(SYMBOL) or []
        if len(symbols) != 1:
            sys.exit(f"Error: {path} has {len(symbols)} {SYMBOL} symbols. It must have exactly one.")
        symbol = symbols[0]
        index = symbol["st_shndx"]
        section = elf.get_section(index) if isinstance(index, int) else None
        if section is None or section["sh_type"] != "SHT_PROGBITS":
            sys.exit(f"Error: The {SYMBOL} symbol in {path} is not in a section that holds data.")
        return section["sh_offset"] + symbol["st_value"] - section["sh_addr"], symbol["st_size"]


def main():
    parser = argparse.ArgumentParser(description="Write a text in the build id symbol of a firmware ELF")
    parser.add_argument("elf", help="Firmware ELF to change")
    parser.add_argument("text", help="Text to write, such as the version of the tree")
    args = parser.parse_args()

    text = args.text.encode()
    if not text or b"\0" in text:
        sys.exit("Error: The text is empty or holds a NUL. Give a text of one byte or more with no NUL.")
    offset, size = symbol_span(args.elf)
    if len(text) > size:
        sys.exit(f"Error: The text has {len(text)} bytes and the {SYMBOL} symbol holds {size}. Give a shorter text.")
    with open(args.elf, "r+b") as stream:
        stream.seek(offset)
        stream.write(text.ljust(size, b"\0"))


if __name__ == "__main__":
    main()
