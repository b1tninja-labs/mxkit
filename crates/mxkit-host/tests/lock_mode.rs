//! Which state-directory lock this build has, checked against the compiler that built it, in every build and
//! on every platform: a build that fell back to the file that a crash leaves behind, where the compiler had the
//! kernel's lock, is a failure here and not a quiet change of behaviour.

use mxkit_host::STATE_LOCK_RELEASED_BY_KERNEL;

/// `major.minor` of the compiler `build.rs` ran, or `unknown`.
const COMPILER: &str = env!("MXKIT_RUSTC_VERSION");

fn compiler_has_file_lock() -> Option<bool> {
    let (major, minor) = COMPILER.split_once('.')?;
    Some((major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?) >= (1, 89))
}

#[test]
fn the_lock_is_the_one_the_compiler_allows() {
    let allowed = compiler_has_file_lock().unwrap_or_else(|| {
        panic!("build.rs could not read the version of the compiler ({COMPILER}): the lock mode was chosen blind")
    });
    if cfg!(windows) {
        assert!(std::hint::black_box(STATE_LOCK_RELEASED_BY_KERNEL));
    } else {
        assert_eq!(
            STATE_LOCK_RELEASED_BY_KERNEL,
            allowed,
            "rustc {COMPILER} {} File::try_lock, and this build {} the lock the kernel releases",
            if allowed { "has" } else { "lacks" },
            if STATE_LOCK_RELEASED_BY_KERNEL {
                "has"
            } else {
                "lacks"
            },
        );
    }
    if !STATE_LOCK_RELEASED_BY_KERNEL {
        // Visible with --nocapture; the build already warned.
        eprintln!(
            "NOTICE: mxkit-host built with rustc {COMPILER}: the state lock is a file a crash leaves behind"
        );
    }
}

#[test]
fn the_constant_follows_the_cfg_that_gates_the_crash_tests() {
    assert_eq!(
        STATE_LOCK_RELEASED_BY_KERNEL,
        cfg!(any(windows, std_file_lock))
    );
}
