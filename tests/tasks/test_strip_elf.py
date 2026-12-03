from __future__ import annotations

import struct
from typing import TYPE_CHECKING, Final

from tasks.strip_elf import main

if TYPE_CHECKING:
    from pathlib import Path

_LOADED: Final[int] = 0x300


def test_main_drops_unloaded_sections_in_place(tmp_path: Path) -> None:
    source = tmp_path / "source"
    names = b"\0.text\0.shstrtab\0"
    null: tuple[int, ...] = (0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    text: tuple[int, ...] = (1, 1, 0x6, 0x240, 0x240, 0x40, 0, 0, 16, 0)
    # Its info field counts entries, so it keeps the value 2 although section 2 goes away.
    plt: tuple[int, ...] = (0, 1, 0x6, 0x280, 0x280, 0x20, 0, 2, 16, 16)
    source.write_bytes(
        _elf(
            b"S" * 24 + names + b"C" * 5,
            [
                null,
                text,
                (0, 2, 0, 0, _LOADED, 24, 6, 1, 8, 24),
                plt,
                (0, 4, 0x42, 0x2A0, 0x2A0, 0x18, 3, 3, 8, 24),
                (7, 3, 0, 0, _LOADED + 24, len(names), 0, 0, 1, 0),
                (0, 1, 0x30, 0, _LOADED + 24 + len(names), 5, 0, 0, 1, 1),
            ],
            names=5,
        )
    )

    main(source, stripped := tmp_path / "stripped")

    assert stripped.read_bytes() == _elf(
        names,
        [
            null,
            text,
            plt,
            (0, 4, 0x42, 0x2A0, 0x2A0, 0x18, 2, 2, 8, 24),
            (7, 3, 0, 0, _LOADED, len(names), 0, 0, 1, 0),
        ],
        names=4,
    )


def _elf(unloaded: bytes, sections: list[tuple[int, ...]], names: int) -> bytes:
    unloaded += bytes(-len(unloaded) % 8)
    header = struct.pack(
        "<16sHHIQQQIHHHHHH",
        b"\x7fELF\x02\x01\x01",
        3,
        62,
        1,
        0x240,
        64,
        _LOADED + len(unloaded),
        0,
        64,
        56,
        3,
        64,
        len(sections),
        names,
    )
    segments = (
        struct.pack("<IIQQQQQQ", 1, 5, 0, 0, 0, _LOADED, _LOADED + 0x1000, 0x1000)
        + struct.pack("<IIQQQQQQ", 1, 6, 0x100, 0x100, 0x100, 0x80, 0x80, 0x1000)
        # Not loaded, so the bytes it names past the last loaded segment go as well.
        + struct.pack("<IIQQQQQQ", 4, 4, _LOADED, 0, 0, 0x100, 0, 4)
    )
    return (
        (header + segments).ljust(_LOADED, b"\xaa")
        + unloaded
        + b"".join(struct.pack("<IIQQQQIIQQ", *section) for section in sections)
    )
