#!/usr/bin/env bash
# Add a native binary to a staged libhextk-dev tree, before computing package
# size and checksums. The build uses only the staged SDK and system Rust sources.
set -euo pipefail
pkg=$(realpath "${1:?usage: install-prebuilt.sh PACKAGE_ROOT BUILD_DIR}")
build=$(realpath -m "${2:?provide a build directory outside the package}")
templates=$(dirname "$(realpath "$0")")/prebuilt
vendor="$pkg/usr/share/hextk/rust-vendor"
crate="$vendor/hex-toolkit-0.6.0"
prefix="/usr/lib/$(dpkg-architecture -qDEB_HOST_MULTIARCH)/hextk"
dest="$pkg$prefix"
mkdir -p "$build/home" "$dest/deps"
cd "$build"
export CARGO_HOME="$build/home"
cat >"$CARGO_HOME/config.toml" <<CONFIG
[source.crates-io]
replace-with = "hextk"
[source.hextk]
directory = "$vendor"
CONFIG
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=256 CARGO_PROFILE_RELEASE_OPT_LEVEL=1
artifacts=$(mktemp "$build/artifacts.XXXXXX")
cargo build --release --manifest-path "$crate/Cargo.toml" --locked --offline \
    --target-dir "$build/packaged" --message-format=json-render-diagnostics >"$artifacts"

install -m644 "$templates"/{Cargo.toml,lib.rs,build.rs} "$dest/"
rustc -vV >"$dest/rustc.txt"
install -m644 packaged/release/libhex_toolkit.rlib "$dest/"
# Select the exact dependency artifacts reported by Cargo, even in a warm cache.
python3 - "$dest/deps" "$artifacts" <<'PY'
import json, pathlib, shutil, sys
for line in open(sys.argv[2]):
    item = json.loads(line)
    if item["reason"] != "compiler-artifact" or item["target"]["name"] == "hex_toolkit":
        continue
    for filename in item["filenames"]:
        if filename.endswith((".rlib", ".so")):
            shutil.copy(filename, sys.argv[1])
PY
printf '[patch.crates-io]\nhex-toolkit = { path = "%s" }\n' "$prefix" >"$dest/prebuilt.toml"
