use std::{env, fs, process::Command};

fn rustc_signature(raw: &str) -> (String, String) {
    let mut release = String::new();
    let mut commit = String::new();
    for line in raw.lines() {
        if let Some(v) = line.strip_prefix("release:") {
            release = v.trim().to_owned();
        } else if let Some(v) = line.strip_prefix("commit-hash:") {
            commit = v.trim().to_owned();
        }
    }
    (release, commit)
}

fn main() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let compiler = Command::new(env::var_os("RUSTC").expect("RUSTC not set"))
        .arg("-vV")
        .output()
        .expect("Cannot query rustc");
    let current = String::from_utf8_lossy(&compiler.stdout);
    let expected = fs::read_to_string("rustc.txt").expect("Missing HexTk compiler information");
    let expected_target = fs::read_to_string("target.txt")
        .expect("Missing HexTk target triple")
        .trim()
        .to_owned();
    let actual_target = env::var("TARGET").unwrap_or_default();

    if actual_target != expected_target {
        panic!(
            "This prebuilt HexTk Windows SDK targets `{expected_target}`, but Cargo is building for `{actual_target}`."
        );
    }
    if rustc_signature(&current) != rustc_signature(&expected) {
        panic!(
            "This prebuilt HexTk Windows SDK requires matching rustc release/commit:\n{expected}\nCurrent compiler:\n{current}"
        );
    }

    println!("cargo:rerun-if-changed=rustc.txt");
    println!("cargo:rerun-if-changed=target.txt");
    println!("cargo:rerun-if-changed=libhex_toolkit.rlib");
    println!("cargo:rerun-if-changed=deps");
    println!("cargo:rustc-link-search={dir}");
    println!("cargo:rustc-link-search=dependency={dir}/deps");
}
