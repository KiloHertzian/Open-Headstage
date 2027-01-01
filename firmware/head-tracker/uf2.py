#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes a UF2 file from the compiled program.

    python3 uf2.py INPUT.elf OUTPUT.uf2                  wired tracker, RP2040
    python3 uf2.py --board band INPUT.elf OUTPUT.uf2     wireless headband
    python3 uf2.py --board dongle INPUT.elf OUTPUT.uf2   wireless dongle

Block layout: boot/uf2.h of the Raspberry Pi Pico SDK. Standard library only.
"""

import struct
import sys
from typing import NamedTuple

PAGE = 256
MAGIC_START = (0x0A324655, 0x9E5D5157)
MAGIC_END = 0x0AB16F30
FAMILY_ID_PRESENT = 0x00002000


class Board(NamedTuple):
    start: int  # first address the program may use
    end: int  # first address after what it may use
    family: int
    vectors: bool  # the program starts with its Cortex-M vector table


RP2040 = Board(0x10000000, 0x10000000 + 8 * 1024 * 1024, 0xE48BFF56, False)  # QT Py RP2040

# The Adafruit UF2 bootloader of the nRF52840 boards
# (github.com/adafruit/Adafruit_nRF52_Bootloader, src/usb/uf2/uf2cfg.h). The
# application starts after the SoftDevice that the board is sold with, and ends
# where the bootloader keeps the application's data (0xEA000; older releases of
# the bootloader allow up to 0xED000).
NRF52840_FAMILY = 0xADA52840
NRF52840_END = 0x000EA000
BOARDS = {
    "band": Board(0x00026000, NRF52840_END, NRF52840_FAMILY, True),  # S140 6.1.1
    "dongle": Board(0x00027000, NRF52840_END, NRF52840_FAMILY, True),  # S140 7.3.0
}
RAM_START = 0x20000000
RAM_END = 0x20040000
SKIPS_DOUBLE_RESET = 0x87EEB07C  # at start + 0x200, the bootloader reads this


def flash_image(elf, board=RP2040):
    """The bytes that go to the start of the program, gaps filled with zeros."""
    if elf[:6] != b"\x7fELF\x01\x01":
        sys.exit("not a 32-bit little-endian ELF file")
    table, = struct.unpack_from("<I", elf, 28)
    size, count = struct.unpack_from("<HH", elf, 42)
    image = bytearray()
    for index in range(count):
        kind, offset, _, address, length = struct.unpack_from("<5I", elf, table + index * size)
        if kind != 1 or length == 0:  # not loaded, or nothing in the file
            continue
        if not board.start <= address <= board.end - length:
            sys.exit(f"a part at {address:#010x} is outside the flash for this program")
        start = address - board.start
        image.extend(bytes(max(0, start + length - len(image))))
        image[start:start + length] = elf[offset:offset + length]
    if not image:
        sys.exit("nothing to flash")
    if board.vectors:
        check_vectors(image, board)
    image.extend(bytes(-len(image) % PAGE))
    return bytes(image)


def check_vectors(image, board):
    """Refuse a program that the processor or the bootloader could not start."""
    if len(image) < 8:
        sys.exit("too short to hold a vector table")
    stack, reset = struct.unpack_from("<II", image)
    if not (RAM_START < stack <= RAM_END and stack % 8 == 0):
        sys.exit(f"the initial stack pointer {stack:#010x} is not in RAM")
    if not (reset & 1 and board.start + 8 <= reset - 1 < board.start + len(image)):
        sys.exit(f"the reset vector {reset:#010x} is not in the program")
    if image[0x200:0x204] == struct.pack("<I", SKIPS_DOUBLE_RESET):
        sys.exit("the word at 0x200 would switch off the double reset into the bootloader")


def uf2(image, board=RP2040):
    total = len(image) // PAGE
    blocks = []
    for number in range(total):
        head = struct.pack(
            "<8I", *MAGIC_START, FAMILY_ID_PRESENT,
            board.start + number * PAGE, PAGE, number, total, board.family,
        )
        data = image[number * PAGE:(number + 1) * PAGE].ljust(476, b"\0")
        blocks.append(head + data + struct.pack("<I", MAGIC_END))
    return b"".join(blocks)


def main(arguments):
    board = RP2040
    if arguments[:1] == ["--board"]:
        if len(arguments) < 2 or arguments[1] not in BOARDS:
            sys.exit(__doc__)
        board = BOARDS[arguments[1]]
        arguments = arguments[2:]
    if len(arguments) != 2:
        sys.exit(__doc__)
    with open(arguments[0], "rb") as source:
        out = uf2(flash_image(source.read(), board), board)
    with open(arguments[1], "wb") as target:
        target.write(out)
    print(f"{arguments[1]}: {len(out) // 512} blocks")


if __name__ == "__main__":
    main(sys.argv[1:])
