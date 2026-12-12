//! The charsets this crate converts itself: US-ASCII, UTF-8 and ISO-8859-1.
//!
//! Only those names are recognised, ignoring case. A name this module does not know is reported to the caller,
//! never guessed at, so the caller can bring its own converter for the raw octets.

use alloc::string::String;
use alloc::vec::Vec;

/// A charset this crate can convert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    /// `US-ASCII`: octets 0 to 127.
    UsAscii,
    /// `UTF-8` (RFC 3629).
    Utf8,
    /// `ISO-8859-1`: each octet is the character with the same number.
    Latin1,
}

impl Charset {
    /// Look a charset name up, ignoring ASCII case. `None` for any other name, aliases included.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::UsAscii, Self::Utf8, Self::Latin1]
            .into_iter()
            .find(|c| c.name().eq_ignore_ascii_case(name))
    }

    /// The name to write.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::UsAscii => "US-ASCII",
            Self::Utf8 => "UTF-8",
            Self::Latin1 => "ISO-8859-1",
        }
    }

    /// Convert octets in this charset to text. `None` when they are not valid in it.
    #[must_use]
    pub fn decode(self, octets: &[u8]) -> Option<String> {
        match self {
            Self::UsAscii if !octets.is_ascii() => None,
            Self::UsAscii | Self::Utf8 => core::str::from_utf8(octets).ok().map(String::from),
            Self::Latin1 => Some(octets.iter().map(|&b| char::from(b)).collect()),
        }
    }

    /// Convert text to octets in this charset. `None` when a character has no place in it.
    #[must_use]
    pub fn encode(self, text: &str) -> Option<Vec<u8>> {
        match self {
            Self::UsAscii => text.is_ascii().then(|| text.as_bytes().to_vec()),
            Self::Utf8 => Some(text.as_bytes().to_vec()),
            Self::Latin1 => text.chars().map(|c| u8::try_from(c).ok()).collect(),
        }
    }
}
