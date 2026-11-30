#!/usr/bin/env python3
"""Fail when a Windows executable imports the Visual C++ runtime.

The Windows zip must run on a clean Windows install with no Visual C++
redistributable, so `x86_64-pc-windows-msvc` is built with `+crt-static`
(see `.cargo/config.toml`). That removes `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`,
`MSVCP140.dll` and the `api-ms-win-crt-*` UCRT stubs from the import table.

Usage: check-pe-imports.py [--list] <exe> [<exe> ...]

Exit codes: 0 clean, 1 forbidden import, 2 unreadable file or not a PE.
Pure stdlib so it runs the same on the Windows runner and a Linux checkout.
"""

import struct
import sys

FORBIDDEN_PREFIXES = ("vcruntime", "msvcp", "api-ms-win-crt-")


def _u16(blob, offset):
    return struct.unpack_from("<H", blob, offset)[0]


def _u32(blob, offset):
    return struct.unpack_from("<I", blob, offset)[0]


def sections(blob):
    if blob[:2] != b"MZ":
        raise ValueError("not a PE file (no MZ header)")
    pe = _u32(blob, 0x3C)
    if blob[pe : pe + 4] != b"PE\0\0":
        raise ValueError("not a PE file (no PE signature)")
    coff = pe + 4
    count = _u16(blob, coff + 2)
    optional_size = _u16(blob, coff + 16)
    optional = coff + 20
    magic = _u16(blob, optional)
    if magic == 0x10B:
        directories = optional + 96
    elif magic == 0x20B:
        directories = optional + 112
    else:
        raise ValueError(f"unknown optional-header magic 0x{magic:x}")
    table = []
    first = optional + optional_size
    for index in range(count):
        offset = first + index * 40
        virtual_size = _u32(blob, offset + 8)
        virtual_address = _u32(blob, offset + 12)
        raw_size = _u32(blob, offset + 16)
        raw_pointer = _u32(blob, offset + 20)
        table.append(
            (virtual_address, max(virtual_size, raw_size), raw_pointer)
        )
    return directories, table


def offset_of(table, rva):
    for virtual_address, size, raw_pointer in table:
        if virtual_address <= rva < virtual_address + size:
            return rva - virtual_address + raw_pointer
    raise ValueError(f"RVA 0x{rva:x} is outside every section")


def imported_dlls(path):
    with open(path, "rb") as handle:
        blob = handle.read()
    directories, table = sections(blob)
    import_rva = _u32(blob, directories + 8)
    import_size = _u32(blob, directories + 12)
    if import_rva == 0:
        return []
    cursor = offset_of(table, import_rva)
    end = min(cursor + import_size, len(blob)) if import_size else len(blob)
    names = []
    while cursor + 20 <= end:
        name_rva = _u32(blob, cursor + 12)
        if name_rva == 0:
            break
        start = offset_of(table, name_rva)
        stop = blob.find(b"\0", start)
        if stop < 0:
            break
        names.append(blob[start:stop].decode("ascii", "replace"))
        cursor += 20
    return names


def forbidden(dlls):
    return sorted({d for d in dlls if d.lower().startswith(FORBIDDEN_PREFIXES)})


def main(argv):
    paths = [arg for arg in argv[1:] if not arg.startswith("--")]
    show_all = "--list" in argv[1:]
    if not paths:
        print(__doc__.strip().splitlines()[0], file=sys.stderr)
        print("usage: check-pe-imports.py [--list] <exe> [...]", file=sys.stderr)
        return 2
    failed = False
    for path in paths:
        try:
            dlls = imported_dlls(path)
        except (OSError, ValueError) as error:
            print(f"check-pe-imports: {path}: {error}", file=sys.stderr)
            return 2
        if show_all:
            for dll in dlls:
                print(f"{path}: {dll}")
        bad = forbidden(dlls)
        if bad:
            failed = True
            print(
                f"check-pe-imports: {path} imports the Visual C++ runtime: "
                f"{', '.join(bad)}",
                file=sys.stderr,
            )
            print(
                "The exe must run on a clean Windows install: keep "
                "`-C target-feature=+crt-static` for the MSVC target.",
                file=sys.stderr,
            )
        else:
            print(
                f"check-pe-imports: {path}: {len(dlls)} imports, "
                "none from the Visual C++ runtime"
            )
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
