//! Tells the crate whether the compiler's `std` has `File::try_lock`, which is stable from Rust 1.89, above the
//! minimum Rust version of this workspace. No dependency: it asks `rustc` for its version.
//!
//! The choice is never silent. On a Unix target without the lock it warns at build time, and it hands the
//! version it found to the crate (`MXKIT_RUSTC_VERSION`), so that a test can say what the compiler should have
//! given and fail where the two differ (`tests/lock_mode.rs`).

use std::env;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");
    println!("cargo:rustc-check-cfg=cfg(std_file_lock)");
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = Command::new(rustc)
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
    match version {
        Some((major, minor)) => println!("cargo:rustc-env=MXKIT_RUSTC_VERSION={major}.{minor}"),
        None => println!("cargo:rustc-env=MXKIT_RUSTC_VERSION=unknown"),
    }
    if version.is_some_and(|v| v >= (1, 89)) {
        println!("cargo:rustc-cfg=std_file_lock");
    } else if env::var_os("CARGO_CFG_UNIX").is_some() {
        let found = match version {
            Some((major, minor)) => format!("rustc {major}.{minor}"),
            None => "a compiler whose version could not be read".to_owned(),
        };
        println!(
            "cargo:warning=mxkit-host: {found} has no File::try_lock (Rust 1.89), so the state directory \
             lock is the file ~lock.create, which a crash leaves behind for the operator to remove; \
             mxkit_host::STATE_LOCK_RELEASED_BY_KERNEL is false"
        );
    }
}
