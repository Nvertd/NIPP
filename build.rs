//! Gives the Windows program its icon and version.
//!
//! `assets/windows.o` is made from `windows.rc` beforehand, so that building
//! needs no resource compiler:
//! `x86_64-w64-mingw32-windres assets/windows.rc -O coff -o assets/windows.o`

fn main() {
    println!("cargo:rerun-if-changed=assets/windows.o");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let folder = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets this");
        println!("cargo:rustc-link-arg-bins={folder}/assets/windows.o");
    }
}
