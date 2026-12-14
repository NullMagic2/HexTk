# HexTk Wayland

Applications that use a Wayland compositor can opt into the
`hextk-wayland` crate. It provides native surfaces, input, clipboard,
fractional scaling, output transforms, color and desktop protocols.
It uses the installed HexTk key symbol API. The Linux x86-64 file descriptor
transport belongs to this package. Applications can keep using the base
HexTk package independently.

## Install on Ubuntu

Install the [base SDK](https://github.com/NullMagic2/HexTk/releases/tag/v0.5.1)
first. Any 0.5.1 Debian revision is supported. Download the
[Wayland package and checksum](https://github.com/NullMagic2/HexTk/releases/tag/hextk-wayland-v0.5.1)
for amd64 and run these commands in the download directory.

```sh
sha256sum -c libhextk-wayland-dev_0.5.1-1_amd64.deb.sha256
sudo apt install ./libhextk-wayland-dev_0.5.1-1_amd64.deb
```

Rebuild applications using the add-on after upgrading the SDK. For Hexface,
run `./build.sh --wayland` from a checkout targeting HexTk 0.5.1.

## Build

Use Rust 1.85 or newer, Python 3.11 or newer and dpkg-deb. Run these
commands inside this directory with the system SDK installed.

```sh
cargo test --offline --locked
python3 package.py
```

The Debian package and SHA-256 file go to the parent project's `dist`
directory. The package adds only the Wayland crate to
`/usr/share/hextk/rust-vendor` and its own documentation. It leaves
the existing toolkit and system defaults alone.

## Use

After installing `libhextk-wayland-dev`, use the same Cargo directory
source configuration as the base SDK and add this dependency.

```toml
[dependencies]
hextk-wayland = "=0.5.1"
```

Import `hextk_wayland::Client` directly or re-export the crate as
`wayland` in a desktop application's platform module. Application
dependencies such as JSON serialization stay outside the SDK.

The native transport currently supports Linux x86-64. The package
provides a client library. A compositor is required to run a session.
