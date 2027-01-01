//! What the structured fields share (RFC 5322 sections 3.2 and 4): the error, the limits and the tokens.
//!
//! The parsers take an unfolded field body, as [`Field::value`](crate::message::header::Field::value) returns it. They
//! accept UTF-8 (RFC 6532) and the obsolete forms, with one exception: a control character other than tab,
//! which the obsolete syntax allowed, is refused wherever it stands, inside quotes and comments too.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// Why a structured field body was refused. No variant carries an octet of input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StructuredError {
    /// The body does not follow the grammar.
    Syntax,
    /// The body is not UTF-8.
    Encoding,
    /// The body holds CR, LF, NUL or another control character other than tab.
    ControlCharacter,
    /// The body is longer than the limit.
    TooLong {
        /// The limit that was exceeded, in octets.
        limit: usize,
    },
    /// More addresses or identifiers than the limit.
    TooMany {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// A date or time that does not exist, or a year before 1900 or after 9999.
    Range,
}

impl fmt::Display for StructuredError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax => f.write_str("invalid structured field syntax"),
            Self::Encoding => f.write_str("structured field is not UTF-8"),
            Self::ControlCharacter => f.write_str("control character in structured field"),
            Self::TooLong { limit } => write!(f, "structured field longer than {limit} octets"),
            Self::TooMany { limit } => write!(f, "more than {limit} entries in the field"),
            Self::Range => f.write_str("date or time out of range"),
        }
    }
}

impl core::error::Error for StructuredError {}

/// Bounds on a field that holds a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListLimits {
    /// Longest field body accepted, in octets.
    pub max_octets: usize,
    /// Most entries: addresses, group members counted one by one with their group, or message identifiers.
    pub max_entries: usize,
}

impl Default for ListLimits {
    fn default() -> Self {
        Self {
            max_octets: 64 * 1024,
            max_entries: 1000,
        }
    }
}

/// The body as text, bounded and free of control characters.
pub(crate) fn text(body: &[u8], max: usize) -> Result<&str, StructuredError> {
    if body.len() > max {
        return Err(StructuredError::TooLong { limit: max });
    }
    let text = core::str::from_utf8(body).map_err(|_| StructuredError::Encoding)?;
    if text.chars().any(|c| c.is_control() && c != '\t') {
        return Err(StructuredError::ControlCharacter);
    }
    Ok(text)
}

/// Skip white space and comments from `at`. Comments nest; a counter follows them.
pub(crate) fn skip_cfws(text: &str, mut at: usize) -> Result<usize, StructuredError> {
    let octets = text.as_bytes();
    let mut depth = 0usize;
    while let Some(&b) = octets.get(at) {
        match b {
            b'(' => depth += 1,
            b')' if depth > 0 => depth -= 1,
            b'\\' if depth > 0 => at += 1,
            b' ' | b'\t' => {}
            _ if depth > 0 => {}
            _ => break,
        }
        at += 1;
    }
    if depth == 0 {
        Ok(at)
    } else {
        Err(StructuredError::Syntax)
    }
}

/// `atext` of RFC 5322 section 3.2.3, with the non-ASCII characters RFC 6532 section 3.2 adds.
pub(crate) fn is_atext(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&b) || !b.is_ascii()
}

/// Whether `s` is a `dot-atom-text`.
pub(crate) fn is_dot_atom(s: &str) -> bool {
    s.split('.')
        .all(|atom| !atom.is_empty() && atom.bytes().all(is_atext))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind<'a> {
    Atom(&'a str),
    Dot,
    /// A quoted string without its quotes, quoted pairs undone.
    Quoted(String),
    /// A domain literal with its brackets and without white space.
    Literal(String),
    /// One of `<>:;@,`.
    Special(u8),
}

#[derive(Debug, Clone)]
pub(crate) struct Token<'a> {
    pub(crate) kind: Kind<'a>,
    /// Where it stands in the text.
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// White space or a comment came before it.
    pub(crate) spaced: bool,
}

fn quoted(text: &str, at: usize) -> Result<(String, usize), StructuredError> {
    let mut out = String::new();
    let mut chars = text[at + 1..].char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Ok((out, at + 1 + i + 1)),
            '\\' => out.push(chars.next().ok_or(StructuredError::Syntax)?.1),
            c => out.push(c),
        }
    }
    Err(StructuredError::Syntax)
}

/// A `domain-literal`. The quoted pairs the obsolete syntax allowed in one are refused.
fn literal(text: &str, at: usize) -> Result<(String, usize), StructuredError> {
    let mut out = String::from("[");
    for (i, c) in text[at + 1..].char_indices() {
        match c {
            ']' => {
                out.push(']');
                return Ok((out, at + 1 + i + 1));
            }
            '[' | '\\' => break,
            ' ' | '\t' => {}
            c => out.push(c),
        }
    }
    Err(StructuredError::Syntax)
}

/// Take `text` apart into tokens, leaving out white space and comments.
pub(crate) fn tokenize(text: &str) -> Result<Vec<Token<'_>>, StructuredError> {
    let octets = text.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    loop {
        let start = skip_cfws(text, at)?;
        let spaced = start > at;
        let Some(&b) = octets.get(start) else {
            return Ok(tokens);
        };
        let (kind, end) = match b {
            b'.' => (Kind::Dot, start + 1),
            b'<' | b'>' | b':' | b';' | b'@' | b',' => (Kind::Special(b), start + 1),
            b'"' => {
                let (content, end) = quoted(text, start)?;
                (Kind::Quoted(content), end)
            }
            b'[' => {
                let (content, end) = literal(text, start)?;
                (Kind::Literal(content), end)
            }
            _ => {
                let length = octets[start..].iter().take_while(|&&b| is_atext(b)).count();
                if length == 0 {
                    return Err(StructuredError::Syntax);
                }
                (Kind::Atom(&text[start..start + length]), start + length)
            }
        };
        tokens.push(Token {
            kind,
            start,
            end,
            spaced,
        });
        at = end;
    }
}
