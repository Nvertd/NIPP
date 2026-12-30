//! Links the ready-built LibRaw and libwebp, and gives the Windows program its
//! icon and version.
//!
//! `assets/windows.o` is made from `windows.rc` beforehand, so that building
//! needs no resource compiler:
//! `x86_64-w64-mingw32-windres assets/windows.rc -O coff -o assets/windows.o`
//! `libraries/native` says how its part is made.

fn main() {
    let folder = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets this");
    let system = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let (windows, mac) = (system == "windows", system == "macos");
    println!("cargo:rerun-if-changed=assets/windows.o");
    println!("cargo:rerun-if-changed=libraries/native/{system}/libnipp_native.a");
    println!("cargo:rustc-link-search=native={folder}/libraries/native/{system}");
    println!("cargo:rustc-link-lib=static=nipp_native");
    if windows {
        println!("cargo:rustc-link-arg-bins={folder}/assets/windows.o");
        println!("cargo:rustc-link-lib=static:-bundle=stdc++");
        println!("cargo:rustc-link-lib=dylib=ws2_32");
    } else {
        println!("cargo:rustc-link-lib=dylib={}", if mac { "c++" } else { "stdc++" });
    }
}
