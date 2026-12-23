#!/usr/bin/env python3
"""Fail if a Windows binary imports anything newer than Windows 7.

Usage: check_win7_imports.py Windows.Win32.winmd FILE.exe [FILE.dll ...]

The Win32 metadata published by Microsoft records the first Windows version of
each function. A binary that imports a newer one does not start at all on
Windows 7, so this finds the problem without a Windows 7 machine. Functions
that are looked up at run time are not covered.

Needs the Python package pefile.
"""

import re
import struct
import sys

import pefile

WINDOWS_7 = (6, 1)

# Every library a build may import from. Others, such as combase.dll, first
# shipped with a later version, whatever the metadata says about a function.
LIBRARIES = {
    "advapi32.dll", "bcrypt.dll", "cfgmgr32.dll", "comctl32.dll", "comdlg32.dll",
    "crypt32.dll", "dwmapi.dll", "dwrite.dll", "gdi32.dll", "imm32.dll",
    "iphlpapi.dll", "kernel32.dll", "mpr.dll", "msvcrt.dll", "ncrypt.dll", "ntdll.dll",
    "ole32.dll", "oleaut32.dll", "opengl32.dll", "propsys.dll", "psapi.dll",
    "rpcrt4.dll", "secur32.dll", "setupapi.dll", "shell32.dll", "shlwapi.dll",
    "uiautomationcore.dll", "user32.dll", "userenv.dll", "uxtheme.dll",
    "version.dll", "winmm.dll", "ws2_32.dll",
}  # fmt: skip

# The metadata claims Windows 8.1 for the whole of Winsock, most of which is as
# old as Windows 95. These are the functions that really are newer.
NEW_WINSOCK = {
    "GetAddrInfoExCancel",
    "GetAddrInfoExOverlappedResult",
    "GetHostNameW",
    "ProcessSocketNotifications",
}

# Not described by the metadata.
C_RUNTIME = {"msvcrt.dll"}

# Verified by hand; the metadata has no version or no entry for these. NT system
# calls that have existed since Windows 2000 are missing from it, for example.
KNOWN_GOOD = {
    "ntdll.dll": {
        "NtCancelIoFileEx",
        "NtCreateFile",
        "NtCreateNamedPipeFile",
        "NtDeviceIoControlFile",
        "NtOpenFile",
        "NtQueryInformationFile",
        "NtReadFile",
        "NtWriteFile",
        "RtlNtStatusToDosError",
        "RtlCaptureContext",
        "RtlLookupFunctionEntry",
        "RtlVirtualUnwind",
        "RtlUnwindEx",
        "RtlGetVersion",
    },
    "kernel32.dll": {
        "GetConsoleMode",
        "GetConsoleScreenBufferInfo",
        "GetCurrentDirectoryW",
        "GetStdHandle",
        "InterlockedIncrement",
        "ReadConsoleW",
        "RtlCaptureContext",
        "RtlLookupFunctionEntry",
        "RtlUnwindEx",
        "RtlVirtualUnwind",
        "SetConsoleCtrlHandler",
        "SetConsoleMode",
        "SetCurrentDirectoryW",
        "WriteConsoleW",
        "__C_specific_handler",
    },
    "oleaut32.dll": {
        "GetErrorInfo",
        "SafeArrayCreateVector",
        "SafeArrayPutElement",
        "SetErrorInfo",
        "SysAllocString",
        "SysAllocStringByteLen",
        "SysAllocStringLen",
        "SysFreeString",
        "SysStringByteLen",
        "SysStringLen",
        "VariantClear",
        "VariantCopy",
    },
    "advapi32.dll": {
        "GetFileSecurityW",
        "SetFileSecurityW",
        "SystemFunction036",  # RtlGenRandom
    },
}


# Columns of the metadata tables up to ImplMap, as defined by ECMA-335 II.22.
# 2 and 4 are plain integers; S, G and B index the string, GUID and blob heaps;
# a number in brackets indexes a table; a name refers to a coded index below.
TABLES = {
    0x00: [2, "S", "G", "G", "G"],
    0x01: ["ResolutionScope", "S", "S"],
    0x02: [4, "S", "S", "TypeDefOrRef", [0x04], [0x06]],
    0x04: [2, "S", "B"],
    0x06: [4, 2, 2, "S", "B", [0x08]],
    0x08: [2, 2, "S"],
    0x09: [[0x02], "TypeDefOrRef"],
    0x0A: ["MemberRefParent", "S", "B"],
    0x0B: [2, "HasConstant", "B"],
    0x0C: ["HasCustomAttribute", "CustomAttributeType", "B"],
    0x0D: ["HasFieldMarshal", "B"],
    0x0E: [2, "HasDeclSecurity", "B"],
    0x0F: [2, 4, [0x02]],
    0x10: [4, [0x04]],
    0x11: ["B"],
    0x12: [[0x02], [0x14]],
    0x14: [2, "S", "TypeDefOrRef"],
    0x15: [[0x02], [0x17]],
    0x17: [2, "S", "B"],
    0x18: [2, [0x06], "HasSemantics"],
    0x19: [[0x02], "MethodDefOrRef", "MethodDefOrRef"],
    0x1A: ["S"],
    0x1B: ["B"],
    0x1C: [2, "MemberForwarded", "S", [0x1A]],
}
CODED = {  # tag bits, then the tables in tag order (None: unused)
    "ResolutionScope": (2, [0x00, 0x1A, 0x23, 0x01]),
    "TypeDefOrRef": (2, [0x02, 0x01, 0x1B]),
    "MemberRefParent": (3, [0x02, 0x01, 0x1A, 0x06, 0x1B]),
    "HasConstant": (2, [0x04, 0x08, 0x17]),
    "HasCustomAttribute": (
        5,
        [0x06, 0x04, 0x01, 0x02, 0x08, 0x09, 0x0A, 0x00, 0x0E, 0x17, 0x14, 0x11, 0x1A, 0x1B]
        + [0x20, 0x23, 0x26, 0x27, 0x28, 0x2A, 0x2C, 0x2B],
    ),
    "CustomAttributeType": (3, [None, None, 0x06, 0x0A, None]),
    "HasFieldMarshal": (1, [0x04, 0x08]),
    "HasDeclSecurity": (2, [0x02, 0x06, 0x20]),
    "HasSemantics": (1, [0x14, 0x17]),
    "MethodDefOrRef": (1, [0x06, 0x0A]),
    "MemberForwarded": (1, [0x04, 0x06]),
}


class Metadata:
    """Just enough of a .NET metadata reader for the tables we need."""

    def __init__(self, path):
        image = pefile.PE(path, fast_load=True)
        directory = image.OPTIONAL_HEADER.DATA_DIRECTORY[14]
        cli = image.get_data(directory.VirtualAddress, directory.Size)
        rva, size = struct.unpack_from("<II", cli, 8)
        data = image.get_data(rva, size)
        length = struct.unpack_from("<I", data, 12)[0]
        count = struct.unpack_from("<H", data, 18 + length)[0]
        position, streams = 20 + length, {}
        for _ in range(count):
            offset, size = struct.unpack_from("<II", data, position)
            end = data.index(b"\0", position + 8)
            streams[data[position + 8 : end]] = data[offset : offset + size]
            position += 8 + ((end - position - 8) // 4 + 1) * 4
        self.strings, self.blobs = streams[b"#Strings"], streams[b"#Blob"]

        tables = streams[b"#~"]
        heap_sizes, valid = tables[6], struct.unpack_from("<Q", tables, 8)[0]
        present = [number for number in range(64) if valid >> number & 1]
        counts = struct.unpack_from(f"<{len(present)}I", tables, 24)
        rows = dict(zip(present, counts))
        position = 24 + 4 * len(present)

        def code(column):
            if column in (2, 4):
                return "H" if column == 2 else "I"
            if column in ("S", "G", "B"):
                return "I" if heap_sizes >> "SGB".index(column) & 1 else "H"
            if isinstance(column, list):
                return "I" if rows.get(column[0], 0) >= 1 << 16 else "H"
            bits, targets = CODED[column]
            largest = max(rows.get(target, 0) for target in targets)
            return "I" if largest >= 1 << (16 - bits) else "H"

        self.tables = {}
        for number in present:
            if number > 0x1C:
                break
            row = struct.Struct("<" + "".join(map(code, TABLES[number])))
            end = position + row.size * rows[number]
            self.tables[number] = list(row.iter_unpack(tables[position:end]))
            position = end

    def string(self, offset):
        return self.strings[offset : self.strings.index(b"\0", offset)].decode()


def load_versions(winmd):
    """Maps lower-case library to {function: (major, minor) or None}."""
    metadata = Metadata(winmd)
    tables = metadata.tables

    # Constructors of the attribute, as they appear in the CustomAttribute table:
    # tag 2 for one defined in this file, tag 3 for a reference.
    name = "SupportedOSPlatformAttribute"
    constructors = set()
    definitions = tables[0x02]
    for number, row in enumerate(definitions):
        if metadata.string(row[1]) == name:
            last = number + 1 == len(definitions)
            end = len(tables[0x06]) + 1 if last else definitions[number + 1][5]
            constructors.update(method << 3 | 2 for method in range(row[5], end))
    for number, (parent, _, _) in enumerate(tables[0x0A], 1):
        if parent & 7 == 1 and metadata.string(tables[0x01][(parent >> 3) - 1][1]) == name:
            constructors.add(number << 3 | 3)

    versions = {}
    for parent, constructor, blob in tables[0x0C]:
        if constructor in constructors and parent & 31 == 0:
            match = re.search(rb"windows(\d+)\.(\d+)", metadata.blobs[blob : blob + 40])
            if match:
                versions[parent >> 5] = tuple(map(int, match.groups()))

    result = {}
    for _, member, function, scope in tables[0x1C]:
        library = metadata.string(tables[0x1A][scope - 1][0]).lower()
        if "." not in library:
            library += ".dll"
        result.setdefault(library, {})[metadata.string(function)] = versions.get(member >> 1)
    return result


def lookup(versions, library, function):
    """Returns (found, version). Functions often exist as ...A and ...W."""
    known = versions.get(library, {})
    if function in known:
        return True, known[function]
    # An API set such as api-ms-win-core-synch-l1-2-0 may be listed elsewhere,
    # and the other way round.
    for functions in versions.values():
        if function in functions:
            return True, functions[function]
    return False, None


def check(path, versions):
    image = pefile.PE(path, fast_load=True)
    image.parse_data_directories(
        directories=[pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_IMPORT"]]
    )
    problems, total = [], 0
    header = image.OPTIONAL_HEADER
    subsystem = (header.MajorSubsystemVersion, header.MinorSubsystemVersion)
    if subsystem > WINDOWS_7:
        problems.append(f"requires Windows {subsystem[0]}.{subsystem[1]} in its header")
    for descriptor in getattr(image, "DIRECTORY_ENTRY_IMPORT", []):
        library = descriptor.dll.decode().lower()
        if library not in LIBRARIES:
            names = ", ".join((i.name or b"?").decode() for i in descriptor.imports)
            problems.append(f"imports from {library}: {names}")
            continue
        for imported in descriptor.imports:
            total += 1
            if library in C_RUNTIME or imported.name is None:
                continue
            function = imported.name.decode()
            if function in KNOWN_GOOD.get(library, ()):
                continue
            if library == "ws2_32.dll":
                if function in NEW_WINSOCK:
                    problems.append(f"{library}!{function} is newer than Windows 7")
                continue
            found, version = lookup(versions, library, function)
            if not found:
                problems.append(f"{library}!{function} is unknown, check it by hand")
            elif version is None:
                problems.append(f"{library}!{function} has no known version, check it by hand")
            elif version > WINDOWS_7:
                problems.append(f"{library}!{function} needs Windows {version[0]}.{version[1]}")
    return total, problems


def main(arguments):
    if len(arguments) < 2:
        sys.exit(__doc__)
    versions = load_versions(arguments[0])
    if sum(len(functions) for functions in versions.values()) < 10_000:
        sys.exit("the metadata was not understood")
    failed = False
    for path in arguments[1:]:
        total, problems = check(path, versions)
        print(f"{path}: {total} imports, {len(problems)} problems")
        for problem in problems:
            print(f"  {problem}")
        failed |= bool(problems)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main(sys.argv[1:])
