#!/usr/bin/env python3
"""Prepare the pinned transcribe.cpp libraries for cargo and native packaging."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request

VERSION = "0.5.2"
LANES = {
    "macos-arm64": (
        "macos-arm64-metal",
        "e61421afccf8fb3d93154e6c84b518b485fb45a06e33038628555d96f8e720f7",
    ),
    "macos-x64": (
        "macos-x86_64-cpu",
        "f2aec2d32908ec471ace9fdebc595752117bdb23421837db9d9334263fb976e2",
    ),
    "windows-x64": (
        "windows-x86_64-cpu-vulkan",
        "1a6e671b2cbf12020772583b14aad0ee0b23b8264cd5fec376fee1112eb028ae",
    ),
}


def download(url: str, path: Path, expected_hash: str) -> None:
    with urllib.request.urlopen(url, timeout=90) as response, path.open("wb") as output:
        shutil.copyfileobj(response, output, length=1024 * 1024)
    with path.open("rb") as source:
        actual_hash = hashlib.file_digest(source, "sha256").hexdigest()
    if actual_hash != expected_hash:
        raise RuntimeError(f"Checksum mismatch for {url}")


def windows_link_files(runtime: Path) -> None:
    library = runtime / "lib"
    dll = runtime / "transcribe.dll"
    definition = library / "transcribe.def"

    if os.name == "nt":
        vswhere = (
            Path(os.environ["ProgramFiles(x86)"])
            / "Microsoft Visual Studio"
            / "Installer"
            / "vswhere.exe"
        )
        tool_paths = subprocess.check_output(
            [vswhere, "-latest", "-products", "*", "-find",
             "VC/Tools/MSVC/**/bin/Hostx64/x64/dumpbin.exe"],
            text=True,
        ).splitlines()
        if not tool_paths:
            raise RuntimeError("Install the MSVC C++ x64 build tools.")
        dumpbin = Path(tool_paths[0])
        exports = subprocess.check_output([dumpbin, "/EXPORTS", dll], text=True)
        names = re.findall(r"^\s*\d+\s+[\dA-F]+\s+[\dA-F]+\s+(transcribe_\w+)", exports, re.M | re.I)
        command = [
            dumpbin.with_name("lib.exe"),
            "/NOLOGO",
            "/MACHINE:X64",
            f"/DEF:{definition}",
            f"/OUT:{library / 'transcribe.lib'}",
        ]
    else:
        exports = subprocess.check_output(["llvm-readobj", "--coff-exports", dll], text=True)
        names = re.findall(r"^\s*Name: (transcribe_\w+)$", exports, re.M)
        command = [
            "llvm-dlltool", "-m", "i386:x86-64", "-d", definition,
            "-l", library / "libtranscribe.dll.a",
        ]

    if len(set(names)) < 30:
        raise RuntimeError("The native DLL export list is incomplete.")
    definition.write_text(
        "LIBRARY transcribe.dll\nEXPORTS\n" + "\n".join(sorted(set(names))) + "\n",
        encoding="ascii",
    )
    subprocess.run(command, check=True)
    # Cargo stages native DLLs next to test binaries on Windows from bin/.
    bindir = runtime / "bin"
    bindir.mkdir()
    for source in runtime.glob("*.dll"):
        shutil.copyfile(source, bindir / source.name)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lane", choices=LANES)
    parser.add_argument("destination", type=Path)
    parser.add_argument(
        "--archive",
        type=Path,
        help="Use an already downloaded release asset after verifying its checksum.",
    )
    args = parser.parse_args()
    lane, checksum = LANES[args.lane]
    target = args.destination.resolve()
    if target.exists():
        parser.error(f"destination already exists: {target}")
    target.parent.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(dir=target.parent) as scratch:
        directory = Path(scratch)
        archive = directory / "runtime.tar.gz"
        if args.archive is None:
            basename = f"transcribe-native-{VERSION}-{lane}.tar.gz"
            download(
                f"https://github.com/handy-computer/transcribe.cpp/releases/download/v{VERSION}/{basename}",
                archive,
                checksum,
            )
        else:
            archive = args.archive.resolve()
            with archive.open("rb") as source:
                if hashlib.file_digest(source, "sha256").hexdigest() != checksum:
                    raise RuntimeError(f"Checksum mismatch for {archive}")

        with tarfile.open(archive, "r:gz") as contents:
            contents.extractall(directory, filter="data")
        runtime = directory / f"transcribe-native-{lane}"
        contract = json.loads((runtime / "contract.json").read_text(encoding="utf-8"))
        if contract.get("version") != VERSION or contract.get("lane") != lane.split("-", 2)[2]:
            raise RuntimeError(f"Unexpected native runtime contract: {contract}")
        library = runtime / "lib"
        library.mkdir()
        if args.lane == "windows-x64":
            windows_link_files(runtime)
        else:
            shutil.copyfile(runtime / "libtranscribe.dylib", library / "libtranscribe.dylib")
        (library / "transcribe-link.json").write_text(
            json.dumps({"shared": True, "libraries": ["transcribe"], "lib_dir": "lib"}),
            encoding="utf-8",
        )
        runtime.rename(target)


if __name__ == "__main__":
    main()
