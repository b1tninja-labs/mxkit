//! What the mail protocol crates share: bounded CRLF line framing, dot-stuffing and base64, which are always built,
//! and as cargo features:
//!
//! * `sasl`: SASL mechanisms, the module `sasl`. `cram-md5` adds CRAM-MD5 to it.
//! * `message`: Internet message format and MIME, the module `message`.
//!
//! Everything here is sans-I/O: the caller moves octets. The peer is assumed hostile, so every buffer has a
//! limit the caller sets, and a line that is not terminated by CRLF is an error, never repaired.

#![no_std]

extern crate alloc;

pub mod base64;
pub mod dot;
pub mod line;
#[cfg(feature = "message")]
pub mod message;
#[cfg(feature = "sasl")]
pub mod sasl;

pub use line::{LineBuffer, LineError};
