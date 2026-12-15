use std::{env, fs, process::Command};

fn main() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let compiler = Command::new(env::var_os("RUSTC").unwrap())
        .arg("-vV")
        .output()
        .expect("Cannot query rustc");
    let version = fs::read_to_string("rustc.txt").expect("Missing HexTk compiler information");
    if compiler.stdout != version.as_bytes() || env::var("TARGET") != env::var("HOST") {
        panic!("This HexTk binary requires the following native compiler. Use the source SDK for other compilers and targets.\n{version}");
    }
    println!("cargo:rerun-if-changed=rustc.txt");
    println!("cargo:rerun-if-changed=libhex_toolkit.rlib");
    println!("cargo:rerun-if-changed=deps");
    println!("cargo:rustc-link-search={dir}");
    println!("cargo:rustc-link-search=dependency={dir}/deps");
}
