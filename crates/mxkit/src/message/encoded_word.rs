//! Encoded words (RFC 2047), with the language suffix of RFC 2231 section 5.
//!
//! [`decode_unstructured`] is for `*text` fields such as `Subject`, [`decode_phrase`] for a phrase of a
//! structured field such as a display name, and [`decode_comment`] for the inside of a comment. A word that
//! cannot be decoded stays in the result as it was written and is listed in [`Text::problems`]; it never stops
//! the rest (RFC 2047 section 6.3). Encoded words are not used in quoted strings or parameter values (section
//! 5), and this crate does not look for them there.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use crate::message::charset::Charset;
use crate::message::mime::hex;
use crate::message::structured::{self, Kind, ListLimits, StructuredError, Token};

/// The longest encoded word (RFC 2047 section 2).
const MAX_WORD: usize = 75;

/// Why a piece of header text was not decoded as asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The word names a charset this crate does not convert.
    UnknownCharset(String),
    /// The word names an encoding other than `B` or `Q`.
    UnknownEncoding,
    /// The encoded text is not well formed, or its octets are not valid in its charset.
    Malformed,
    /// The word decodes to CR, LF, NUL or another control character other than tab.
    ControlCharacter,
    /// The word is longer than 75 characters.
    Overlong,
    /// Text outside encoded words is not UTF-8; the bad octets were replaced with U+FFFD.
    InvalidUtf8,
}

/// Decoded header text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Text {
    /// The text to show. It is not header syntax any more: do not parse it as such.
    pub text: String,
    /// What could not be decoded, in order.
    pub problems: Vec<Problem>,
}

/// One encoded word, taken apart but not yet converted from its charset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// The charset name as written.
    pub charset: String,
    /// The language tag, if the word had one.
    pub language: Option<String>,
    /// The decoded octets, in that charset.
    pub octets: Vec<u8>,
}

/// `token` of RFC 2047 section 2, with `\` among the especials as its erratum 506 has it.
fn is_token(b: u8) -> bool {
    b.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?.=".contains(&b)
}

/// Take apart one word of the form `=?charset?encoding?text?=`.
///
/// Returns `None` when `token` does not have that form at all, so is ordinary text.
///
/// # Errors
///
/// [`Problem::Overlong`], [`Problem::UnknownEncoding`] or [`Problem::Malformed`].
pub fn parse_word(token: &[u8]) -> Option<Result<Word, Problem>> {
    let inner = token.strip_prefix(b"=?")?.strip_suffix(b"?=")?;
    let mut parts = inner.split(|&b| b == b'?');
    let (charset, encoding, text) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || charset.is_empty()
        || encoding.is_empty()
        || !charset.iter().chain(encoding).all(|&b| is_token(b))
        || !text.iter().all(u8::is_ascii_graphic)
    {
        return None;
    }
    if token.len() > MAX_WORD {
        return Some(Err(Problem::Overlong));
    }
    let octets = match encoding {
        b"B" | b"b" => crate::base64::decode(text).ok(),
        b"Q" | b"q" => decode_q(text),
        _ => return Some(Err(Problem::UnknownEncoding)),
    };
    let Some(octets) = octets.filter(|_| !text.is_empty()) else {
        return Some(Err(Problem::Malformed));
    };
    let mut names = charset.splitn(2, |&b| b == b'*');
    let ascii = |s: &[u8]| String::from_utf8_lossy(s).into_owned();
    Some(Ok(Word {
        charset: ascii(names.next().unwrap_or_default()),
        language: names.next().map(ascii),
        octets,
    }))
}

/// The `Q` encoding (RFC 2047 section 4.2).
fn decode_q(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        match b {
            b'_' => out.push(b' '),
            b'=' => {
                let [high, low, tail @ ..] = rest else {
                    return None;
                };
                out.push(hex(*high)? << 4 | hex(*low)?);
                rest = tail;
            }
            _ => out.push(b),
        }
    }
    Some(out)
}

fn word_text(word: Word) -> Result<String, Problem> {
    let Some(charset) = Charset::from_name(&word.charset) else {
        return Err(Problem::UnknownCharset(word.charset));
    };
    let text = charset.decode(&word.octets).ok_or(Problem::Malformed)?;
    if text.chars().any(|c| c.is_control() && c != '\t') {
        return Err(Problem::ControlCharacter);
    }
    Ok(text)
}

impl Text {
    fn push_plain(&mut self, octets: &[u8]) {
        let text = String::from_utf8_lossy(octets);
        if core::str::from_utf8(octets).is_err() {
            self.problems.push(Problem::InvalidUtf8);
        }
        self.text.push_str(&text);
    }
}

/// Decode the encoded words of an unfolded `*text` field body (RFC 2047 sections 6.1 and 6.2).
///
/// A word counts only when white space or an end of the text is on both sides. White space between two words
/// that both decode is dropped.
#[must_use]
pub fn decode_unstructured(value: &[u8]) -> Text {
    let is_wsp = |b: u8| b == b' ' || b == b'\t';
    let mut out = Text::default();
    let mut rest = value;
    let mut after_word = false;
    while !rest.is_empty() {
        let space = rest.iter().take_while(|&&b| is_wsp(b)).count();
        let (space, tail) = rest.split_at(space);
        let length = tail.iter().take_while(|&&b| !is_wsp(b)).count();
        let (token, tail) = tail.split_at(length);
        rest = tail;

        let decoded = match parse_word(token) {
            Some(word) => match word.and_then(word_text) {
                Ok(text) => Some(text),
                Err(problem) => {
                    out.problems.push(problem);
                    None
                }
            },
            None => None,
        };
        if let Some(text) = decoded {
            if !after_word {
                out.push_plain(space);
            }
            out.text.push_str(&text);
            after_word = true;
        } else {
            out.push_plain(space);
            out.push_plain(token);
            after_word = false;
        }
    }
    out
}

/// Decoded pieces being put together, which drops the white space between two decoded words.
#[derive(Default)]
struct Builder {
    out: Text,
    after_word: bool,
}

impl Builder {
    /// `token`, preceded by `space`: the word it decodes to, or else `plain`.
    fn push(&mut self, space: &str, token: &[u8], plain: &str) {
        let decoded = parse_word(token).and_then(|word| match word.and_then(word_text) {
            Ok(text) => Some(text),
            Err(problem) => {
                self.out.problems.push(problem);
                None
            }
        });
        if !(self.after_word && decoded.is_some()) {
            self.out.text.push_str(space);
        }
        self.after_word = decoded.is_some();
        self.out.text.push_str(decoded.as_deref().unwrap_or(plain));
    }
}

/// The text of a `phrase` given as its tokens, which are atoms, quoted strings and the dots of `obs-phrase`.
/// White space and comments between them become one space.
pub(crate) fn phrase(source: &str, tokens: &[Token<'_>]) -> Result<Text, StructuredError> {
    if !matches!(
        tokens.first().map(|t| &t.kind),
        Some(Kind::Atom(_) | Kind::Quoted(_))
    ) {
        return Err(StructuredError::Syntax);
    }
    let mut built = Builder::default();
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        at += 1;
        let space = if token.spaced && token.start > tokens[0].start {
            " "
        } else {
            ""
        };
        match &token.kind {
            Kind::Quoted(content) => built.push(space, &[], content),
            Kind::Atom(_) | Kind::Dot => {
                // A word is the whole run of atoms and dots that touch.
                let mut end = token.end;
                while let Some(next) = tokens.get(at) {
                    if next.spaced || !matches!(next.kind, Kind::Atom(_) | Kind::Dot) {
                        break;
                    }
                    end = next.end;
                    at += 1;
                }
                let run = &source[token.start..end];
                built.push(space, run.as_bytes(), run);
            }
            _ => return Err(StructuredError::Syntax),
        }
    }
    Ok(built.out)
}

/// Decode a `phrase` of a structured field (RFC 2047 sections 5 and 6.1): words and quoted strings, such as a
/// display name or one of the `Keywords`. The result is text to show, not header syntax.
///
/// # Errors
///
/// [`StructuredError`] when the body is not a phrase, or is longer than 64 KiB.
pub fn decode_phrase(body: &[u8]) -> Result<Text, StructuredError> {
    let source = structured::text(body, ListLimits::default().max_octets)?;
    phrase(source, &structured::tokenize(source)?)
}

/// Decode the inside of a comment, without its outer parentheses (RFC 2047 sections 5 and 6.1, with erratum
/// 504: a word holding a backslash is not one). Quoted pairs are undone and nested parentheses kept.
#[must_use]
pub fn decode_comment(content: &[u8]) -> Text {
    fn run(built: &mut Builder, space: &[u8], raw: &[u8]) {
        if raw.is_empty() && space.is_empty() {
            return;
        }
        let mut plain = Vec::with_capacity(raw.len());
        let mut escaped = false;
        for &b in raw {
            if b == b'\\' && !escaped {
                escaped = true;
            } else {
                plain.push(b);
                escaped = false;
            }
        }
        if core::str::from_utf8(&plain).is_err() {
            built.out.problems.push(Problem::InvalidUtf8);
        }
        let token = if raw.contains(&b'\\') {
            if parse_word(raw).is_some() {
                built.out.problems.push(Problem::Malformed);
            }
            &[]
        } else {
            raw
        };
        built.push(
            &String::from_utf8_lossy(space),
            token,
            &String::from_utf8_lossy(&plain),
        );
    }

    let is_wsp = |b: u8| b == b' ' || b == b'\t';
    let mut built = Builder::default();
    let mut at = 0;
    while at < content.len() {
        let space = content[at..].iter().take_while(|&&b| is_wsp(b)).count();
        let start = at + space;
        let mut end = start;
        while let Some(&b) = content.get(end) {
            if is_wsp(b) || b == b'(' || b == b')' {
                break;
            }
            end += if b == b'\\' { 2 } else { 1 };
        }
        let end = end.min(content.len());
        run(&mut built, &content[at..start], &content[start..end]);
        at = end;
        if let Some(&paren @ (b'(' | b')')) = content.get(at) {
            built.push("", &[], if paren == b'(' { "(" } else { ")" });
            at += 1;
        }
    }
    built.out
}

/// Why text could not be put into encoded words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeError {
    /// The text holds CR, LF, NUL or another control character other than tab.
    ControlCharacter,
    /// A character has no place in the charset asked for.
    Unrepresentable,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ControlCharacter => "control character in header text",
            Self::Unrepresentable => "text does not fit the charset",
        })
    }
}

impl core::error::Error for EncodeError {}

/// The characters `Q` leaves as they are, the narrow set that is also safe in a phrase (RFC 2047 section 5).
fn q_literal(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!*+-/".contains(&b)
}

fn q_width(octets: &[u8]) -> usize {
    octets
        .iter()
        .map(|&b| if q_literal(b) || b == b' ' { 1 } else { 3 })
        .sum()
}

fn encode_word(charset: Charset, q: bool, octets: &[u8], out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if !out.is_empty() {
        out.push(' ');
    }
    out.push_str("=?");
    out.push_str(charset.name());
    if q {
        out.push_str("?Q?");
        for &b in octets {
            if b == b' ' {
                out.push('_');
            } else if q_literal(b) {
                out.push(char::from(b));
            } else {
                out.push('=');
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 15)]));
            }
        }
    } else {
        out.push_str("?B?");
        out.push_str(&crate::base64::encode(octets));
    }
    out.push_str("?=");
}

/// Make `text` fit for a header field body.
///
/// The result is for an unstructured field such as `Subject`. It does not make `text` safe as a display name: in
/// a phrase, `,`, `<`, `@` and the other specials of RFC 5322 section 3.2.3 are syntax, and text returned
/// unchanged keeps them. Write a display name with [`write_phrase`](crate::message::address::write_phrase) or
/// [`write_mailbox`](crate::message::address::write_mailbox).
///
/// Printable US-ASCII that holds nothing looking like an encoded word, and no stretch too long to fold, comes
/// back unchanged. Anything else becomes encoded words of at most 75 characters, separated by spaces, each
/// holding whole characters; [`write_field`](crate::message::header::write_field) folds between them.
///
/// # Errors
///
/// [`EncodeError`].
pub fn encode(text: &str, charset: Charset) -> Result<String, EncodeError> {
    if text.chars().any(|c| c.is_control() && c != '\t') {
        return Err(EncodeError::ControlCharacter);
    }
    let plain = text.is_ascii()
        && !text.contains("=?")
        && text.split([' ', '\t']).all(|w| w.len() <= MAX_WORD);
    if plain {
        return Ok(text.to_string());
    }
    encode_all(text, charset)
}

/// `text` as encoded words whatever it holds. The caller has refused control characters.
pub(crate) fn encode_all(text: &str, charset: Charset) -> Result<String, EncodeError> {
    let all = charset.encode(text).ok_or(EncodeError::Unrepresentable)?;
    let q = q_width(&all) <= all.len().div_ceil(3) * 4;
    // `=?`, the name, `?Q?` and `?=`.
    let room = MAX_WORD - charset.name().len() - 7;

    let mut out = String::new();
    let mut word: Vec<u8> = Vec::new();
    let mut buffer = [0; 4];
    for c in text.chars() {
        let octets = charset
            .encode(c.encode_utf8(&mut buffer))
            .ok_or(EncodeError::Unrepresentable)?;
        let width = if q {
            q_width(&word) + q_width(&octets)
        } else {
            (word.len() + octets.len()).div_ceil(3) * 4
        };
        if width > room {
            encode_word(charset, q, &word, &mut out);
            word.clear();
        }
        word.extend_from_slice(&octets);
    }
    if !word.is_empty() {
        encode_word(charset, q, &word, &mut out);
    }
    Ok(out)
}
