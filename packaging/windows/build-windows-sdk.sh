#!/usr/bin/env bash
# Build and verify a prebuilt HexTk Windows SDK archive matching libhextk-dev's layout.
# Works offline on Linux (with x86_64-pc-windows-gnu + mingw-w64) or natively on Windows.
#
# Usage:
#   packaging/windows/build-windows-sdk.sh [OUT_DIR] [TARGET]
#
# Example:
#   packaging/windows/build-windows-sdk.sh /tmp/hextk-win-sdk x86_64-pc-windows-gnu
set -euo pipefail

repo_root=$(realpath "$(dirname "$(realpath "$0")")/../..")
out_dir=$(realpath -m "${1:-$repo_root/target/windows-sdk}")
target="${2:-x86_64-pc-windows-gnu}"
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$repo_root/Cargo.toml" | head -n 1)
sdk_name="hextk-windows-sdk-${version}-${target}"
stage="$out_dir/$sdk_name"
templates="$repo_root/packaging/windows/prebuilt"
cargo_target_dir="${HEXTK_WIN_TARGET_DIR:-$out_dir/cargo-target}"

mkdir -p "$stage/deps" "$cargo_target_dir"

if [[ "$target" == *"-pc-windows-gnu" ]]; then
    export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="${CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER:-x86_64-w64-mingw32-gcc}"
fi

export CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-256}"
export CARGO_PROFILE_RELEASE_OPT_LEVEL="${CARGO_PROFILE_RELEASE_OPT_LEVEL:-2}"

artifacts=$(mktemp "$out_dir/artifacts.XXXXXX")
trap 'rm -f "$artifacts"' EXIT

offline_args=()
if [[ "${HEXTK_OFFLINE:-1}" == "1" ]]; then
    offline_args+=(--offline)
fi

echo "==> Building hex-toolkit v${version} (${target}, release)"
RUSTFLAGS="-D warnings" cargo build --release --lib \
    --manifest-path "$repo_root/Cargo.toml" \
    --target "$target" \
    --target-dir "$cargo_target_dir" \
    --locked "${offline_args[@]}" \
    --message-format=json-render-diagnostics >"$artifacts"

install -m644 "$templates/Cargo.toml" "$templates/lib.rs" "$templates/build.rs" "$stage/"
install -m644 "$repo_root/packaging/smoke.rs" "$stage/"
install -m644 "$repo_root/packaging/windows/run-vm-smoke.ps1" "$stage/"
rustc -vV >"$stage/rustc.txt"
printf '%s\n' "$target" >"$stage/target.txt"
install -m644 "$cargo_target_dir/$target/release/libhex_toolkit.rlib" "$stage/"

# Copy the exact transitive dependency artifacts reported by Cargo for this build.
python3 - "$stage/deps" "$artifacts" <<'PY'
import json, pathlib, shutil, sys
dest = pathlib.Path(sys.argv[1])
for line in open(sys.argv[2], encoding="utf-8"):
    line = line.strip()
    if not line.startswith("{"):
        continue
    item = json.loads(line)
    if item.get("reason") != "compiler-artifact":
        continue
    if item.get("target", {}).get("name") == "hex_toolkit":
        continue
    for filename in item.get("filenames", []):
        if filename.endswith((".rlib", ".dll", ".a", ".lib", ".so")):
            shutil.copy2(filename, dest)
PY

cat >"$stage/prebuilt.toml" <<EOF
# Add this patch to your application's .cargo/config.toml to link the prebuilt Windows SDK:
[patch.crates-io]
hex-toolkit = { path = "./$sdk_name" }
EOF

cat >"$stage/README.txt" <<EOF
HexTk Windows Prebuilt SDK v${version} (${target})
===================================================

Contents:
  - libhex_toolkit.rlib : Precompiled HexTk static Rust library (${target})
  - deps/               : Matching transitive dependency artifacts (.rlib)
  - Cargo.toml / lib.rs / build.rs : Drop-in Cargo shim matching libhextk-dev
  - rustc.txt / target.txt         : Exact compiler & target provenance
  - smoke.rs            : Minimal verification app
  - run-vm-smoke.ps1    : Windows 11 VM smoke & visual regression runner

Quick smoke test (cross-compiled or native Windows):
  rustc --edition=2024 --target ${target} smoke.rs \\
    --extern hex_toolkit=libhex_toolkit.rlib -L dependency=deps -o smoke.exe
EOF

echo "==> Smoke-linking packaging/smoke.rs against staged libhex_toolkit.rlib"
linker_args=()
if [[ "$target" == *"-pc-windows-gnu" ]] && command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
    linker_args+=(-C linker=x86_64-w64-mingw32-gcc)
fi
rustc --edition=2024 --target "$target" "${linker_args[@]}" \
    "$stage/smoke.rs" \
    --extern "hex_toolkit=$stage/libhex_toolkit.rlib" \
    -L "dependency=$stage/deps" \
    -o "$out_dir/smoke.exe"

if [[ ! -s "$out_dir/smoke.exe" ]]; then
    echo "ERROR: smoke.exe was not generated" >&2
    exit 1
fi
if command -v file >/dev/null 2>&1; then
    file "$out_dir/smoke.exe"
fi

echo "==> Packaging archive"
archive="$out_dir/${sdk_name}.zip"
rm -f "$archive" "${archive}.sha256"
if command -v zip >/dev/null 2>&1; then
    (cd "$out_dir" && zip -qr "$archive" "$sdk_name")
else
    archive="$out_dir/${sdk_name}.tar.gz"
    (cd "$out_dir" && tar -czf "$archive" "$sdk_name")
fi
sha256sum "$archive" >"${archive}.sha256"
cat "${archive}.sha256"
echo "==> Windows SDK ready: $archive"
