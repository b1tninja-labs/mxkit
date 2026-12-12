//! Base64 (RFC 4648 section 4), with a strict decoder for protocol arguments and a lenient one for MIME bodies.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The strict decoder refused the text. It carries no input octets, since the text may hold a password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeError;

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid base64")
    }
}

impl core::error::Error for DecodeError {}

/// Encode with padding and without line breaks.
#[must_use]
pub fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 0x3f) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn value(b: u8) -> Option<u32> {
    Some(u32::from(match b {
        b'A'..=b'Z' => b - b'A',
        b'a'..=b'z' => b - b'a' + 26,
        b'0'..=b'9' => b - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    }))
}

/// Decode canonical base64 only: the alphabet, correct padding, and zero pad bits (RFC 4648 sections 3.2, 3.3
/// and 3.5). Use it for SASL and other protocol arguments.
///
/// # Errors
///
/// [`DecodeError`] for anything else, including white space.
pub fn decode(text: &[u8]) -> Result<Vec<u8>, DecodeError> {
    if text.len() % 4 != 0 {
        return Err(DecodeError);
    }
    let pad = text.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 {
        return Err(DecodeError);
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in &text[..text.len() - pad] {
        acc = (acc << 6 | value(b).ok_or(DecodeError)?) & 0x00ff_ffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits).to_le_bytes()[0]);
        }
    }
    if acc & ((1 << bits) - 1) != 0 {
        return Err(DecodeError);
    }
    Ok(out)
}

/// Decode a MIME body: octets outside the alphabet, `=` included, are skipped, as RFC 4648 section 3.3 allows
/// a referring specification to say and MIME does. Returns what the alphabet octets spell; an incomplete
/// trailing group yields only its whole octets.
///
/// Because `=` is skipped, two padded chunks joined together decode misaligned. A caller that wants the first `=` to end
/// the data, as MIME permits, cuts the text there first.
#[must_use]
pub fn decode_lenient(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for v in text.iter().filter_map(|&b| value(b)) {
        acc = (acc << 6 | v) & 0x00ff_ffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits).to_le_bytes()[0]);
        }
    }
    out
}
