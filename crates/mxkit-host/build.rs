//! Tells the crate whether the compiler's `std` has `File::try_lock`, which is stable from Rust 1.89, above the
//! minimum Rust version of this workspace. No dependency: it asks `rustc` for its version.

use std::env;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");
    println!("cargo:rustc-check-cfg=cfg(std_file_lock)");
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let minor = Command::new(rustc)
        .arg("--version")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| {
            // `rustc 1.100.0 (hash date)`.
            let version = text.split_whitespace().nth(1)?;
            let mut parts = version.split('.');
            let major: u32 = parts.next()?.parse().ok()?;
            let minor: u32 = parts.next()?.parse().ok()?;
            Some((major, minor))
        });
    if minor.is_some_and(|v| v >= (1, 89)) {
        println!("cargo:rustc-cfg=std_file_lock");
    }
}
