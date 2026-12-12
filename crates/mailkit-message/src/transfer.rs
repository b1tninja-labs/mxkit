//! `Content-Transfer-Encoding` (RFC 2045 section 6): the mechanisms, quoted-printable (section 6.7) and base64
//! (section 6.8).
//!
//! The decoders always produce something, as the RFC asks of a robust reader, and say with
//! [`Decoded::damaged`] when the input was not a valid encoding. Their output is never longer than their input.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::mime::{self, MimeError};

/// The longest encoded line, without CRLF (RFC 2045 section 6.7 rule 5).
const MAX_QP_LINE: usize = 76;

/// A transfer encoding mechanism.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TransferEncoding {
    /// `7bit`, the default when the field is absent.
    #[default]
    SevenBit,
    /// `8bit`.
    EightBit,
    /// `binary`.
    Binary,
    /// `quoted-printable`.
    QuotedPrintable,
    /// `base64`.
    Base64,
    /// A token this crate does not know, in lower case. RFC 2045 section 6.4 says to treat such an entity as
    /// `application/octet-stream`.
    Other(String),
}

/// The encoding is one this crate cannot undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnknownEncoding;

impl fmt::Display for UnknownEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unknown content transfer encoding")
    }
}

impl core::error::Error for UnknownEncoding {}

/// Decoded octets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// The result.
    pub data: Vec<u8>,
    /// The input broke a rule of its encoding; the result is the decoder's best reading.
    pub damaged: bool,
}

impl TransferEncoding {
    /// Parse the body of a `Content-Transfer-Encoding` field.
    ///
    /// # Errors
    ///
    /// [`MimeError`] when the body is not one token.
    pub fn parse(body: &[u8]) -> Result<Self, MimeError> {
        Ok(match mime::single_token(body)?.as_str() {
            "7bit" => Self::SevenBit,
            "8bit" => Self::EightBit,
            "binary" => Self::Binary,
            "quoted-printable" => Self::QuotedPrintable,
            "base64" => Self::Base64,
            other => Self::Other(other.into()),
        })
    }

    /// Whether the body is carried as it is.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        matches!(self, Self::SevenBit | Self::EightBit | Self::Binary)
    }

    /// Undo the encoding.
    ///
    /// # Errors
    ///
    /// [`UnknownEncoding`].
    pub fn decode(&self, body: &[u8]) -> Result<Decoded, UnknownEncoding> {
        match self {
            Self::SevenBit | Self::EightBit | Self::Binary => Ok(Decoded {
                data: body.to_vec(),
                damaged: false,
            }),
            Self::QuotedPrintable => Ok(decode_quoted_printable(body)),
            Self::Base64 => Ok(decode_base64(body)),
            Self::Other(_) => Err(UnknownEncoding),
        }
    }
}

/// Decode a base64 body. Octets outside the alphabet are ignored, and the first `=` ends the data, as RFC 2045
/// section 6.8 allows. Anything else than line breaks and white space being skipped marks the result damaged.
#[must_use]
pub fn decode_base64(body: &[u8]) -> Decoded {
    let end = body.iter().position(|&b| b == b'=').unwrap_or(body.len());
    let (text, tail) = body.split_at(end);
    let is_space = |b: u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let letters = text
        .iter()
        .filter(|&&b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
        .count();
    let pad: usize = tail.iter().map(|&b| usize::from(b == b'=')).sum();
    let damaged = text
        .iter()
        .any(|&b| !(b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || is_space(b)))
        || tail.iter().any(|&b| b != b'=' && !is_space(b))
        || (letters + pad) % 4 != 0
        || pad > 2;
    Decoded {
        data: mailkit_core::base64::decode_lenient(text),
        damaged,
    }
}

/// Encode as base64 in lines of 76 characters, each ended by CRLF.
#[must_use]
pub fn encode_base64(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 3 * 4 + data.len() / 57 * 2 + 6);
    // 57 octets make 76 characters.
    for chunk in data.chunks(57) {
        out.extend_from_slice(mailkit_core::base64::encode(chunk).as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// Decode a quoted-printable body.
///
/// White space at the end of a line is removed and `=` at the end of a line joins it to the next. Lower-case
/// hex is read as upper case. An `=` that starts no escape, a control octet, an octet above 126, a bare CR or
/// LF, a line over 76 characters and a soft break at the very end are kept or dropped as section 6.7 suggests,
/// and mark the result damaged.
#[must_use]
pub fn decode_quoted_printable(body: &[u8]) -> Decoded {
    let mut data = Vec::with_capacity(body.len());
    let mut damaged = false;
    let mut rest = body;
    loop {
        let crlf = rest.windows(2).position(|w| w == b"\r\n");
        let mut line = &rest[..crlf.unwrap_or(rest.len())];
        while let [head @ .., b' ' | b'\t'] = line {
            line = head;
        }
        damaged |= line.len() > MAX_QP_LINE;
        let soft = line.last() == Some(&b'=');
        if soft {
            line = &line[..line.len() - 1];
        }
        let mut octets = line;
        while let Some((&b, tail)) = octets.split_first() {
            octets = tail;
            if b != b'=' {
                damaged |= !(matches!(b, 32..=126) || b == b'\t');
                data.push(b);
                continue;
            }
            match octets {
                [high, low, tail @ ..]
                    if mime::hex(*high).is_some() && mime::hex(*low).is_some() =>
                {
                    damaged |= high.is_ascii_lowercase() || low.is_ascii_lowercase();
                    data.push(mime::hex(*high).unwrap_or(0) << 4 | mime::hex(*low).unwrap_or(0));
                    octets = tail;
                }
                _ => {
                    damaged = true;
                    data.push(b);
                }
            }
        }
        let Some(end) = crlf else {
            damaged |= soft;
            break;
        };
        if !soft {
            data.extend_from_slice(b"\r\n");
        }
        rest = &rest[end + 2..];
    }
    Decoded { data, damaged }
}

/// What the data being encoded is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QpMode {
    /// Text in canonical form: a CRLF is a line break and stays one.
    Text,
    /// Anything else: CR and LF are data and are escaped.
    Binary,
}

/// Encode as quoted-printable, in lines of at most 76 characters.
#[must_use]
pub fn encode_quoted_printable(data: &[u8], mode: QpMode) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(data.len());
    let mut width = 0;
    let mut rest = data;
    while let Some((&b, tail)) = rest.split_first() {
        if mode == QpMode::Text && rest.starts_with(b"\r\n") {
            out.extend_from_slice(b"\r\n");
            width = 0;
            rest = &rest[2..];
            continue;
        }
        rest = tail;
        let ends_line = rest.is_empty() || (mode == QpMode::Text && rest.starts_with(b"\r\n"));
        let literal = matches!(b, 33..=60 | 62..=126) || (matches!(b, b' ' | b'\t') && !ends_line);
        let size = if literal { 1 } else { 3 };
        // A line that goes on needs one column left for the `=` of a soft break.
        let room = if ends_line {
            MAX_QP_LINE
        } else {
            MAX_QP_LINE - 1
        };
        if width + size > room {
            out.extend_from_slice(b"=\r\n");
            width = 0;
        }
        if literal {
            out.push(b);
        } else {
            out.extend_from_slice(&[b'=', HEX[usize::from(b >> 4)], HEX[usize::from(b & 15)]]);
        }
        width += size;
    }
    out
}
