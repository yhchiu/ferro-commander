#!/usr/bin/env python3
"""Prints the licenses of everything that is in the packages.

Usage: third-party-licenses.py TARGET
"""

import json
import pathlib
import subprocess
import sys

PLUGINS = ["archive", "ftp", "nfs", "rclone", "s3", "sftp", "smb", "webdav"]
OURS = ["ferro-commander", *(f"ferro-plugin-{name}" for name in PLUGINS)]
NAMES = ("licen", "copying", "copyright", "notice", "unlicense")


def main():
    command = ["cargo", "metadata", "--format-version", "1", "--locked"]
    output = subprocess.check_output(command + ["--filter-platform", sys.argv[1]])
    metadata = json.loads(output)
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    # What is in the folder third-party is not a member.
    members = set(metadata["workspace_members"])

    waiting = [key for key, package in packages.items() if package["name"] in OURS]
    found = set()
    while waiting:
        key = waiting.pop()
        if key in found:
            continue
        found.add(key)
        for dependency in nodes[key]["deps"]:
            # Tools and tests do not end up in the packages.
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                waiting.append(dependency["pkg"])

    print("Ferro Commander contains the following software and fonts.\n")
    texts = {}
    for package in sorted((packages[key] for key in found), key=lambda p: p["name"]):
        folder = pathlib.Path(package["manifest_path"]).parent
        is_ours = package["id"] in members
        if not is_ours:
            print("{name} {version}: {license}, {repository}".format(**package))
            files = [
                path
                for path in folder.glob("*")
                if path.is_file() and path.name.lower().startswith(NAMES)
            ]
        else:
            files = []
        for path in sorted([*files, *folder.glob("**/fonts/*.txt")]):
            text = path.read_text(encoding="utf-8", errors="replace").strip()
            names = texts.setdefault(text, [])
            name = path.stem if is_ours else package["name"]
            if name not in names:
                names.append(name)
    for text, names in texts.items():
        print("\n" + "=" * 80)
        print(", ".join(names) + "\n")
        print(text)

    print("\n" + "=" * 80)
    syntaxes = pathlib.Path(__file__).parent.parent / "packaging/syntax-licenses.txt"
    print(syntaxes.read_text(encoding="utf-8").strip())


main()
