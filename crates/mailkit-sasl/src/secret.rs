//! Octets that may hold a password or token.

use alloc::vec::Vec;
use core::fmt;

use cryptokit::ct;

/// Octets that may be secret: a password, a token, or a response that carries one.
///
/// `Debug` shows only the length, and the buffer is overwritten on drop (best effort, see [`cryptokit::ct`]).
/// What the caller copies out of it, such as the base64 form, is the caller's to protect.
#[derive(Clone)]
pub struct Secret(Vec<u8>);

impl Secret {
    pub(crate) fn new(octets: Vec<u8>) -> Self {
        Self(octets)
    }

    /// Join `parts` into one buffer allocated at its final size, so that no partial copy is left behind.
    pub(crate) fn join(parts: &[&[u8]]) -> Self {
        let mut out = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
        for part in parts {
            out.extend_from_slice(part);
        }
        Self(out)
    }

    /// The octets.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secret({} octets, redacted)", self.0.len())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        ct::zeroize(&mut self.0);
    }
}
