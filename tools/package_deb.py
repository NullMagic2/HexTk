#!/usr/bin/env python3
# Module: hex_toolkit.tools.package_deb
# Purpose: Assemble Debian binary packages (Debian, Ubuntu, Linux Mint) from release executables.
# Created: 2026-12-05
# Architecture: Stages each package tree, derives the libc floor from the executables' versioned
# symbols, writes DEP-5 copyright from Cargo metadata and builds with dpkg-deb --root-owner-group.
"""Build hextk-display-scaling and hextk-desktop-session .deb packages.

Usage:
  python3 tools/package_deb.py --bin-dir target/release --maintainer "Name <mail>" [--out dist]

The executables must already be built (release profile, stripped). No network is used.
"""

import argparse
import datetime
import email.utils
import gzip
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HOMEPAGE = "https://github.com/NullMagic2/HexTk"
ARCH = "amd64"

PACKAGES = {
    "hextk-display-scaling": {
        "binary": "hextk-display-scaling",
        "section": "x11",
        "depends": [],
        "recommends": ["fontconfig-config", "fonts-dejavu-core"],
        "suggests": ["libvulkan1", "mesa-vulkan-drivers"],
        "summary": "per-output display scaling for X11 desktops",
        "description": [
            "A native controller and settings utility for per-output display scaling",
            "on X11 desktops, built on HexTk, a pure Rust reimplementation of GTK 3",
            "behaviour with no GTK runtime dependency.",
            ".",
            "The settings window edits fractional scales for each output. The",
            "controller publishes them to HexTk applications and can bridge them to",
            "the GTK/Xfce settings daemon. Run 'hextk-display-scaling --install' as",
            "a user to enable restoring the saved scales at login.",
        ],
        "docs": {
            "README.md": "apps/display_scaling/README.md",
        },
        "desktop": (
            "hextk-display-scaling.desktop",
            "[Desktop Entry]\nVersion=1.0\nType=Application\nName=HexTk Display Scaling\n"
            "Comment=Configure display scaling\nExec=hextk-display-scaling --settings\n"
            "Icon=preferences-desktop-display\nTerminal=false\nStartupNotify=false\n"
            "Categories=Settings;HardwareSettings;\n",
        ),
    },
    "hextk-desktop-session": {
        "binary": "hextk-desktop-session",
        "section": "x11",
        "depends": ["hextk-display-scaling (= {version})", "xfce4-session", "xfce4-settings",
                    "xfconf", "dbus"],
        "recommends": ["pulseaudio-utils", "fontconfig-config", "fonts-dejavu-core"],
        "suggests": ["libvulkan1", "mesa-vulkan-drivers"],
        "summary": "native HexTk panel, desktop and window manager for Xfce",
        "description": [
            "Native Rust replacements for selected Xfce user-interface components,",
            "built on HexTk: panel, desktop, notifications, window manager,",
            "application finder, settings dialogs and the logout dialog, all with",
            "exact fractional scaling on X11.",
            ".",
            "Run 'hextk-desktop-session --install' as a user to create the session",
            "selection, then 'hextk-desktop-session --start-session' from an X11",
            "login. Individual tools can be opened directly, for example",
            "'hextk-desktop-session --settings-manager'. Do not start a second",
            "session inside an existing desktop on the same display.",
        ],
        "docs": {
            "README.md": "apps/xfce_session/README.md",
        },
        "desktop": None,
    },
}

README_DEBIAN = """\
{name} for Debian, Ubuntu and Linux Mint
{rule}

The package installs the executable system-wide in /usr/bin. It does not change any
user's login session by itself.

Per-user setup uses the program's own installer, which records what it owns and refuses
to overwrite files it did not create:

    {binary} --install
    {binary} --uninstall

See README.md.gz in this directory for the full guide. Upstream: {homepage}
"""


def run(*args, **kwargs):
    return subprocess.run(args, check=True, capture_output=True, text=True, **kwargs).stdout


def crate_version():
    with open(ROOT / "Cargo.toml", "rb") as handle:
        return tomllib.load(handle)["package"]["version"]


def glibc_floor(binary):
    """Highest GLIBC_x.y symbol version the executable needs, and its NEEDED libraries."""
    symbols = run("objdump", "-T", str(binary))
    versions = {tuple(int(part) for part in match.split("."))
                for match in re.findall(r"GLIBC_(\d+\.\d+(?:\.\d+)?)", symbols)}
    dynamic = run("objdump", "-p", str(binary))
    needed = re.findall(r"NEEDED\s+(\S+)", dynamic)
    return ".".join(map(str, max(versions))), needed


def library_depends(binary):
    floor, needed = glibc_floor(binary)
    known = {"libc.so.6", "libm.so.6", "libdl.so.2", "libpthread.so.0", "librt.so.1",
             "ld-linux-x86-64.so.2", "libgcc_s.so.1"}
    unknown = sorted(set(needed) - known)
    if unknown:
        sys.exit(f"{binary.name}: unmapped shared libraries {unknown}")
    depends = [f"libc6 (>= {floor})"]
    if "libgcc_s.so.1" in needed:
        depends.append("libgcc-s1")
    return depends, floor


def dependency_licenses():
    metadata = json.loads(run("cargo", "metadata", "--offline", "--locked",
                              "--format-version", "1", cwd=ROOT))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    root = metadata["resolve"]["root"]
    seen, stack = set(), [root]
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        for dep in nodes[current]["deps"]:
            if any(kind["kind"] in (None, "build") for kind in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    seen.discard(root)
    rows = sorted((packages[i]["name"], packages[i]["version"],
                   packages[i]["license"].replace("/", " OR ")) for i in seen)
    return rows


def copyright_text(rows):
    lines = [
        "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/",
        "Upstream-Name: HexTk",
        f"Source: {HOMEPAGE}",
        "",
        "Files: *",
        "Copyright: HexTk contributors",
        "License: LGPL-2.0+",
        "",
        "Files: vendor/harfrust/*",
        "Copyright: HarfBuzz developers",
        "           2020 Yevhenii Reizner",
        "License: MIT",
        "",
        "Comment: The executables statically link these Rust crates from crates.io;",
        " each keeps the copyright of its authors under the license shown.",
    ]
    lines += [f" {name} {version}: {license}" for name, version, license in rows]
    lines += [
        "",
        "License: LGPL-2.0+",
        " This library is free software; you can redistribute it and/or modify it",
        " under the terms of the GNU Library General Public License as published by",
        " the Free Software Foundation; either version 2 of the License, or (at your",
        " option) any later version.",
        " .",
        " On Debian systems, the complete text of the GNU Library General Public",
        " License version 2 can be found in /usr/share/common-licenses/LGPL-2.",
        "",
        "License: MIT",
    ]
    mit = (ROOT / "vendor/harfrust/LICENSE").read_text().strip().splitlines()
    lines += [" " + line if line.strip() else " ." for line in mit]
    return "\n".join(lines) + "\n"


def write(path, text, mode=0o644):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(mode)


def write_gzip(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, compresslevel=9, mtime=0) as out:
            out.write(data)
    path.chmod(0o644)


def build_package(name, spec, version, revision, maintainer, bin_dir, out_dir, copyright_body,
                  stamp):
    full_version = f"{version}-{revision}"
    stage = out_dir / "stage" / name
    if stage.exists():
        shutil.rmtree(stage)
    binary = bin_dir / spec["binary"]
    target = stage / "usr/bin" / spec["binary"]
    target.parent.mkdir(parents=True)
    shutil.copyfile(binary, target)
    target.chmod(0o755)

    doc = stage / "usr/share/doc" / name
    write(doc / "copyright", copyright_body)
    for doc_name, source in spec["docs"].items():
        write_gzip(doc / (doc_name + ".gz"), (ROOT / source).read_bytes())
    readme = README_DEBIAN.format(name=name, rule="=" * (len(name) + 37), binary=spec["binary"],
                                  homepage=HOMEPAGE)
    write_gzip(doc / "README.Debian.gz", readme.encode())
    changelog = (f"{name} ({full_version}) unstable; urgency=medium\n\n"
                 f"  * Release {version}.\n\n -- {maintainer}  {stamp}\n")
    write_gzip(doc / "changelog.Debian.gz", changelog.encode())
    if spec["desktop"]:
        file_name, body = spec["desktop"]
        write(stage / "usr/share/applications" / file_name, body)

    lib_depends, floor = library_depends(target)
    depends = lib_depends + [dep.format(version=full_version) for dep in spec["depends"]]
    installed_kib = sum(f.stat().st_size for f in stage.rglob("*") if f.is_file()) // 1024 + 1
    control = [
        f"Package: {name}",
        f"Version: {full_version}",
        f"Architecture: {ARCH}",
        f"Maintainer: {maintainer}",
        f"Installed-Size: {installed_kib}",
        f"Depends: {', '.join(depends)}",
    ]
    if spec["recommends"]:
        control.append(f"Recommends: {', '.join(spec['recommends'])}")
    if spec["suggests"]:
        control.append(f"Suggests: {', '.join(spec['suggests'])}")
    control += [
        f"Section: {spec['section']}",
        "Priority: optional",
        f"Homepage: {HOMEPAGE}",
        f"Description: {spec['summary']}",
    ]
    control += [" " + line for line in spec["description"]]
    write(stage / "DEBIAN/control", "\n".join(control) + "\n")

    sums = []
    for file in sorted(p for p in stage.rglob("*") if p.is_file() and "DEBIAN" not in p.parts):
        digest = hashlib.md5(file.read_bytes()).hexdigest()
        sums.append(f"{digest}  {file.relative_to(stage)}")
    write(stage / "DEBIAN/md5sums", "\n".join(sums) + "\n")
    for directory in [stage, *[p for p in stage.rglob("*") if p.is_dir()]]:
        directory.chmod(0o755)

    deb = out_dir / f"{name}_{full_version}_{ARCH}.deb"
    env = dict(os.environ, SOURCE_DATE_EPOCH=str(int(stamp_epoch(stamp))))
    run("dpkg-deb", "--root-owner-group", "-Zxz", "--build", str(stage), str(deb), env=env)
    return deb, floor


def stamp_epoch(stamp):
    return email.utils.parsedate_to_datetime(stamp).timestamp()


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--maintainer", required=True)
    parser.add_argument("--out", type=Path, default=ROOT / "dist")
    parser.add_argument("--revision", default="1")
    args = parser.parse_args()

    version = crate_version()
    out_dir = args.out.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    stamp = email.utils.format_datetime(datetime.datetime.now(datetime.timezone.utc)
                                        .replace(microsecond=0))
    copyright_body = copyright_text(dependency_licenses())
    built = []
    for name, spec in PACKAGES.items():
        deb, floor = build_package(name, spec, version, args.revision, args.maintainer,
                                   args.bin_dir.resolve(), out_dir, copyright_body, stamp)
        built.append(deb)
        print(f"{deb.name}: needs glibc >= {floor}")
    shutil.rmtree(out_dir / "stage")
    sums = "".join(f"{hashlib.sha256(deb.read_bytes()).hexdigest()}  {deb.name}\n"
                   for deb in built)
    write(out_dir / "SHA256SUMS", sums)


if __name__ == "__main__":
    main()
