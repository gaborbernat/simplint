"""Drop the sections an ELF executable does not load, without moving the ones it does."""

from __future__ import annotations

import struct
import sys
from dataclasses import astuple, dataclass, replace
from pathlib import Path
from typing import Final


@dataclass(frozen=True, slots=True, kw_only=True)
class _Section:
    name: int
    kind: int
    flags: int
    address: int
    offset: int
    size: int
    link: int
    info: int
    alignment: int
    entry_size: int


#: Both BOLT targets, x86-64 and AArch64, are little-endian ELF64.
_SEGMENT: Final[struct.Struct] = struct.Struct("<IIQQQQQQ")
_SECTION: Final[struct.Struct] = struct.Struct("<IIQQQQIIQQ")
_ALLOC: Final[int] = 0x2
_INFO_LINK: Final[int] = 0x40


def main(source: Path, destination: Path) -> None:
    image = source.read_bytes()
    segment_table, section_table = struct.unpack_from("<QQ", image, 32)
    segment_count, _, section_count, names_index = struct.unpack_from("<HHHH", image, 56)
    loaded = max(
        offset + size
        for kind, _, offset, _, _, size, _, _ in _SEGMENT.iter_unpack(
            image[segment_table : segment_table + segment_count * _SEGMENT.size]
        )
        if kind == 1
    )
    sections = [
        _Section(**dict(zip(_Section.__slots__, fields, strict=True)))
        for fields in _SECTION.iter_unpack(image[section_table : section_table + section_count * _SECTION.size])
    ]
    kept = [index for index, section in enumerate(sections) if section.flags & _ALLOC or not index]
    renumbered = {old: new for new, old in enumerate(kept)}
    names = sections[names_index]
    # strip and llvm-strip move BOLT's segment, and the program headers in it, to a lower file offset. Linux before
    # 5.18 and user-mode QEMU then look for the headers in the wrong place and abort in ld.so.
    body = bytearray(image[:loaded] + image[names.offset : names.offset + names.size])
    body += bytes(-len(body) % 8)
    struct.pack_into("<Q", body, 40, len(body))
    struct.pack_into("<HH", body, 60, len(kept) + 1, len(kept))
    for section in (sections[index] for index in kept):
        info = renumbered[section.info] if section.flags & _INFO_LINK else section.info
        body += _SECTION.pack(*astuple(replace(section, link=renumbered[section.link], info=info)))
    destination.write_bytes(body + _SECTION.pack(*astuple(replace(names, offset=loaded))))


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))


__all__ = [
    "main",
]
