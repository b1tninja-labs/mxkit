//! `Content-Type` (RFC 2045 section 5) and `Content-Disposition` (RFC 2183 section 2), with the continuations,
//! charsets and languages of RFC 2231.
//!
//! The functions take an unfolded field body, as [`Field::value`](crate::message::header::Field::value) returns it.
//! Comments are skipped. Two things real mail contains are accepted beyond the grammar: an empty parameter, as
//! left by a trailing `;`, and UTF-8 inside a quoted string (RFC 6532). A parameter given twice is refused.
//!
//! [`compose_content_type`] and [`compose_disposition`] write such a body, for
//! [`write_field`](crate::message::header::write_field) to fold.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use crate::message::charset::Charset;

/// Most parameter pieces one field may hold, continuation sections counted one by one.
pub const MAX_PARAMETERS: usize = 256;

/// Why a MIME field body was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MimeError {
    /// The body does not follow the grammar.
    Syntax,
    /// More than [`MAX_PARAMETERS`] parameter pieces.
    TooManyParameters,
    /// An attribute occurs twice.
    DuplicateParameter,
    /// Continuation sections do not count 0, 1, 2 and so on without a gap or a repeat.
    Continuation,
    /// An extended value lacks its two quotes or has a malformed `%` escape.
    ExtendedValue,
}

impl fmt::Display for MimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Syntax => "invalid MIME field syntax",
            Self::TooManyParameters => "too many parameters",
            Self::DuplicateParameter => "parameter given twice",
            Self::Continuation => "broken parameter continuation",
            Self::ExtendedValue => "invalid extended parameter value",
        })
    }
}

impl core::error::Error for MimeError {}

/// Why a parameter value could not be turned into text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextError {
    /// The value names a charset this crate does not convert. The octets are in [`Parameter::value`].
    UnknownCharset(String),
    /// The octets are not valid in the charset named, or are not UTF-8 when none is named.
    Invalid,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCharset(name) => write!(f, "unknown charset {}", name.escape_debug()),
            Self::Invalid => f.write_str("parameter value is not valid text"),
        }
    }
}

impl core::error::Error for TextError {}

/// One parameter, with its continuations joined and its `%` escapes decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    /// The attribute in lower case, without the `*` markers.
    pub name: String,
    /// The value's octets, without quotes.
    pub value: Vec<u8>,
    /// The charset an extended value named.
    pub charset: Option<String>,
    /// The language tag an extended value named.
    pub language: Option<String>,
}

impl Parameter {
    /// The value as text.
    ///
    /// # Errors
    ///
    /// [`TextError`] for a charset other than those of [`Charset`], or octets that do not fit it.
    pub fn text(&self) -> Result<String, TextError> {
        let charset = match &self.charset {
            Some(name) => {
                Charset::from_name(name).ok_or_else(|| TextError::UnknownCharset(name.clone()))?
            }
            None => Charset::Utf8,
        };
        charset.decode(&self.value).ok_or(TextError::Invalid)
    }
}

/// The parameters of one field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parameters(Vec<Parameter>);

impl Parameters {
    /// The parameter with this attribute, ignoring case.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Parameter> {
        self.0.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// All parameters, in the order their first piece appeared.
    pub fn iter(&self) -> impl Iterator<Item = &Parameter> {
        self.0.iter()
    }
}

/// A media type with its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentType {
    /// The top-level type, in lower case.
    pub main: String,
    /// The subtype, in lower case.
    pub sub: String,
    /// The parameters.
    pub parameters: Parameters,
}

impl ContentType {
    /// Parse the body of a `Content-Type` field.
    ///
    /// # Errors
    ///
    /// [`MimeError`]. RFC 2045 section 5.2 recommends treating such a field as `text/plain` in US-ASCII.
    pub fn parse(body: &[u8]) -> Result<Self, MimeError> {
        let mut c = Cursor(body);
        let main = lower(c.word()?);
        c.expect(b'/')?;
        let sub = lower(c.word()?);
        let parameters = c.parameters()?;
        Ok(Self {
            main,
            sub,
            parameters,
        })
    }

    /// The default of RFC 2045 section 5.2: `text/plain; charset=us-ascii`.
    #[must_use]
    pub fn text_plain() -> Self {
        Self {
            main: "text".into(),
            sub: "plain".into(),
            parameters: Parameters(alloc::vec![Parameter {
                name: "charset".into(),
                value: b"us-ascii".to_vec(),
                charset: None,
                language: None,
            }]),
        }
    }

    /// `message/rfc822`, the default inside `multipart/digest` (RFC 2046 section 5.1.5).
    #[must_use]
    pub fn message_rfc822() -> Self {
        Self {
            main: "message".into(),
            sub: "rfc822".into(),
            parameters: Parameters::default(),
        }
    }

    /// `type/subtype`.
    #[must_use]
    pub fn essence(&self) -> String {
        let mut s = self.main.clone();
        s.push('/');
        s.push_str(&self.sub);
        s
    }

    /// The `boundary` parameter, when it is one RFC 2046 section 5.1.1 allows.
    #[must_use]
    pub fn boundary(&self) -> Option<&str> {
        let value = &self.parameters.get("boundary")?.value;
        crate::message::multipart::is_boundary(value)
            .then(|| core::str::from_utf8(value).ok())
            .flatten()
    }
}

/// The presentation asked for (RFC 2183 sections 2.1, 2.2 and 2.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispositionType {
    /// Show with the message.
    Inline,
    /// Show only when the user asks.
    Attachment,
    /// Another token, in lower case. RFC 2183 section 2.8 says to treat it as an attachment.
    Other(String),
}

/// A parsed `Content-Disposition` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disposition {
    /// The disposition type.
    pub kind: DispositionType,
    /// The parameters.
    pub parameters: Parameters,
}

impl Disposition {
    /// Parse the body of a `Content-Disposition` field.
    ///
    /// # Errors
    ///
    /// [`MimeError`].
    pub fn parse(body: &[u8]) -> Result<Self, MimeError> {
        let mut c = Cursor(body);
        let kind = match lower(c.word()?).as_str() {
            "inline" => DispositionType::Inline,
            "attachment" => DispositionType::Attachment,
            other => DispositionType::Other(other.into()),
        };
        let parameters = c.parameters()?;
        Ok(Self { kind, parameters })
    }

    /// The suggested file name as text, cut to its last path component (RFC 2183 section 2.3 says not to honour
    /// directories), a Windows drive such as `C:` included. `None` when there is no usable name: absent, not
    /// text, holding a control character, or made of dots and spaces alone, as `..` is. It is still a
    /// suggestion: check it against the local file system before using it.
    #[must_use]
    pub fn file_name(&self) -> Option<String> {
        let text = self.parameters.get("filename")?.text().ok()?;
        let mut last = text.rsplit(['/', '\\']).next().unwrap_or_default();
        while let [drive, b':', ..] = last.as_bytes() {
            if !drive.is_ascii_alphabetic() {
                break;
            }
            last = &last[2..];
        }
        let dots = last.trim_matches(['.', ' ']).is_empty();
        (!dots && !last.chars().any(char::is_control)).then(|| last.into())
    }
}

/// Longest parameter name [`compose_content_type`] and [`compose_disposition`] write.
const MAX_WRITTEN_NAME: usize = 40;
/// Longest parameter piece written, so that it fits a line of 78 with a space before and `;` after.
const MAX_PIECE: usize = 76;

/// Why parameters could not be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteError {
    /// The media type or disposition type is not made of tokens.
    Type,
    /// A parameter name is empty, longer than 40 characters or holds an octet a name may not, or a
    /// `boundary` is not one RFC 2046 section 5.1.1 allows.
    Parameter,
    /// A value holds CR, LF, NUL or another control character.
    ControlCharacter,
    /// A name is given twice.
    DuplicateParameter,
    /// The values need more than [`MAX_PARAMETERS`] pieces.
    TooManyParameters,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Type => "invalid media or disposition type",
            Self::Parameter => "invalid parameter name or boundary",
            Self::ControlCharacter => "control character in parameter value",
            Self::DuplicateParameter => "parameter given twice",
            Self::TooManyParameters => "parameter values too long",
        })
    }
}

impl core::error::Error for WriteError {}

/// Write the body of a `Content-Type` field: `type/subtype; name="value"`.
///
/// A short printable US-ASCII value is quoted. A long one, one with other characters or one holding `=?`, which
/// a reader might decode as an encoded word, is written as
/// extended values in `us-ascii` or `UTF-8`, split into numbered sections where one line cannot hold it
/// (RFC 2231 sections 3 and 4). A `boundary` is always quoted in one piece. The result is US-ASCII and folds
/// at its spaces.
///
/// # Errors
///
/// [`WriteError`].
pub fn compose_content_type(
    media_type: &str,
    parameters: &[(&str, &str)],
) -> Result<String, WriteError> {
    let (main, sub) = media_type.split_once('/').ok_or(WriteError::Type)?;
    if !is_written_token(main) || !is_written_token(sub) {
        return Err(WriteError::Type);
    }
    compose(media_type, parameters)
}

/// Write the body of a `Content-Disposition` field, such as `attachment; filename="a.txt"`, with parameters as
/// [`compose_content_type`] writes them.
///
/// # Errors
///
/// [`WriteError`].
pub fn compose_disposition(kind: &str, parameters: &[(&str, &str)]) -> Result<String, WriteError> {
    if !is_written_token(kind) {
        return Err(WriteError::Type);
    }
    compose(kind, parameters)
}

fn is_written_token(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_PIECE && s.bytes().all(is_token)
}

fn compose(head: &str, parameters: &[(&str, &str)]) -> Result<String, WriteError> {
    if parameters.len() > MAX_PARAMETERS {
        return Err(WriteError::TooManyParameters);
    }
    let mut out = String::from(head);
    let mut pieces = 0;
    for (i, &(name, value)) in parameters.iter().enumerate() {
        if name.is_empty() || name.len() > MAX_WRITTEN_NAME || !name.bytes().all(is_attribute_char)
        {
            return Err(WriteError::Parameter);
        }
        if parameters[..i]
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case(name))
        {
            return Err(WriteError::DuplicateParameter);
        }
        if value.chars().any(char::is_control) {
            return Err(WriteError::ControlCharacter);
        }
        let boundary = name.eq_ignore_ascii_case("boundary");
        if boundary && !crate::message::multipart::is_boundary(value.as_bytes()) {
            return Err(WriteError::Parameter);
        }
        let escapes = value.bytes().filter(|&b| matches!(b, b'"' | b'\\')).count();
        // `name="value"`. Readers decode an encoded word there although RFC 2047 section 5 forbids one.
        let short = name.len() + value.len() + escapes + 3 <= MAX_PIECE;
        if value.is_ascii() && (boundary || (short && !value.contains("=?"))) {
            pieces += 1;
            quote(&mut out, name, value);
        } else {
            pieces += extend(&mut out, name, value, MAX_PARAMETERS.saturating_sub(pieces))?;
        }
        if pieces > MAX_PARAMETERS {
            return Err(WriteError::TooManyParameters);
        }
    }
    Ok(out)
}

fn quote(out: &mut String, name: &str, value: &str) {
    out.push_str("; ");
    out.push_str(name);
    out.push_str("=\"");
    for c in value.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
}

/// Append `value` as one extended value, or as numbered sections of whole characters, returning how many.
fn extend(out: &mut String, name: &str, value: &str, left: usize) -> Result<usize, WriteError> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let charset = if value.is_ascii() {
        "us-ascii''"
    } else {
        "UTF-8''"
    };
    let width = |c: char| {
        if u8::try_from(c).is_ok_and(is_attribute_char) {
            1
        } else {
            3 * c.len_utf8()
        }
    };
    // `name*=` in front of a value that fits, `name*255*=` in front of a section.
    let whole = name.len() + 2 + charset.len() + value.chars().map(width).sum::<usize>();
    let room = MAX_PIECE - name.len() - 6;

    let mut sections = 0;
    let mut chunk = String::from(charset);
    let mut buffer = [0; 4];
    for c in value.chars() {
        if whole > MAX_PIECE && chunk.len() + width(c) > room {
            if sections >= left {
                return Err(WriteError::TooManyParameters);
            }
            section(out, name, Some(sections), &chunk);
            sections += 1;
            chunk.clear();
        }
        if width(c) == 1 {
            chunk.push(c);
        } else {
            for &b in c.encode_utf8(&mut buffer).as_bytes() {
                chunk.push('%');
                chunk.push(char::from(HEX[usize::from(b >> 4)]));
                chunk.push(char::from(HEX[usize::from(b & 15)]));
            }
        }
    }
    let number = (whole > MAX_PIECE).then_some(sections);
    section(out, name, number, &chunk);
    Ok(sections + 1)
}

fn section(out: &mut String, name: &str, number: Option<usize>, chunk: &str) {
    out.push_str("; ");
    out.push_str(name);
    if let Some(number) = number {
        out.push('*');
        out.push_str(&number.to_string());
    }
    out.push_str("*=");
    out.push_str(chunk);
}

/// A single token with nothing but comments around it, as in `Content-Transfer-Encoding`.
pub(crate) fn single_token(body: &[u8]) -> Result<String, MimeError> {
    let mut c = Cursor(body);
    let word = lower(c.word()?);
    c.skip_cfws()?;
    if c.0.is_empty() {
        Ok(word)
    } else {
        Err(MimeError::Syntax)
    }
}

fn lower(token: &[u8]) -> String {
    token
        .iter()
        .map(|&b| char::from(b.to_ascii_lowercase()))
        .collect()
}

/// `token` of RFC 2045 section 5.1.
fn is_token(b: u8) -> bool {
    b.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?=".contains(&b)
}

/// `attribute-char` of RFC 2231 section 7.
fn is_attribute_char(b: u8) -> bool {
    is_token(b) && !matches!(b, b'*' | b'\'' | b'%')
}

struct Piece {
    name: String,
    section: Option<u32>,
    extended: bool,
    quoted: bool,
    value: Vec<u8>,
}

/// Split `name*3*` into its attribute, section number and extended marker.
fn split_name(token: &[u8]) -> Result<(String, Option<u32>, bool), MimeError> {
    let star = token.iter().position(|&b| b == b'*');
    let (name, mut rest) = token.split_at(star.unwrap_or(token.len()));
    if name.is_empty() || !name.iter().all(|&b| is_attribute_char(b)) {
        return Err(MimeError::Syntax);
    }
    let (mut section, mut extended) = (None, false);
    if let [b'*', tail @ ..] = rest {
        rest = tail;
        let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            extended = true;
        } else {
            let (number, tail) = rest.split_at(digits);
            rest = tail;
            if digits > 4 || (digits > 1 && number[0] == b'0') {
                return Err(MimeError::Continuation);
            }
            section = Some(number.iter().fold(0, |n, &d| n * 10 + u32::from(d - b'0')));
            if let [b'*', tail @ ..] = rest {
                rest = tail;
                extended = true;
            }
        }
    }
    if !rest.is_empty() {
        return Err(MimeError::Syntax);
    }
    Ok((lower(name), section, extended))
}

fn percent_decode(text: &[u8], out: &mut Vec<u8>) -> Result<(), MimeError> {
    let mut rest = text;
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        if b == b'%' {
            let [high, low, tail @ ..] = rest else {
                return Err(MimeError::ExtendedValue);
            };
            let (Some(high), Some(low)) = (hex(*high), hex(*low)) else {
                return Err(MimeError::ExtendedValue);
            };
            out.push(high << 4 | low);
            rest = tail;
        } else if is_attribute_char(b) {
            out.push(b);
        } else {
            return Err(MimeError::ExtendedValue);
        }
    }
    Ok(())
}

pub(crate) fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// Join the pieces of one attribute, already sorted by section.
fn assemble(pieces: &[Piece]) -> Result<Parameter, MimeError> {
    let first = &pieces[0];
    if pieces.len() > 1 && pieces.iter().any(|p| p.section.is_none()) {
        return Err(MimeError::DuplicateParameter);
    }
    if first.section.is_some() && !pieces.iter().zip(0u32..).all(|(p, i)| p.section == Some(i)) {
        return Err(MimeError::Continuation);
    }
    let mut parameter = Parameter {
        name: first.name.clone(),
        value: Vec::new(),
        charset: None,
        language: None,
    };
    for (i, piece) in pieces.iter().enumerate() {
        if !piece.extended {
            parameter.value.extend_from_slice(&piece.value);
            continue;
        }
        if piece.quoted {
            return Err(MimeError::ExtendedValue);
        }
        let mut text = &piece.value[..];
        if i == 0 {
            let mut fields = text.splitn(3, |&b| b == b'\'');
            let (Some(charset), Some(language), Some(value)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return Err(MimeError::ExtendedValue);
            };
            parameter.charset = label(charset);
            parameter.language = label(language);
            text = value;
        }
        percent_decode(text, &mut parameter.value)?;
    }
    Ok(parameter)
}

/// A charset or language field, which may be left blank (RFC 2231 section 4).
fn label(octets: &[u8]) -> Option<String> {
    (!octets.is_empty()).then(|| String::from_utf8_lossy(octets).into_owned())
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    /// Skip white space and comments (RFC 5322 section 3.2.2). Comments nest; a counter follows them.
    fn skip_cfws(&mut self) -> Result<(), MimeError> {
        let mut depth = 0usize;
        while let Some((&b, mut rest)) = self.0.split_first() {
            match b {
                b'\r' | b'\n' | 0 => return Err(MimeError::Syntax),
                b'(' => depth += 1,
                b')' if depth > 0 => depth -= 1,
                b'\\' if depth > 0 => rest = rest.get(1..).ok_or(MimeError::Syntax)?,
                b' ' | b'\t' => {}
                _ if depth > 0 => {}
                _ => break,
            }
            self.0 = rest;
        }
        if depth == 0 {
            Ok(())
        } else {
            Err(MimeError::Syntax)
        }
    }

    /// A non-empty token, with the white space and comments before it skipped.
    fn word(&mut self) -> Result<&'a [u8], MimeError> {
        self.skip_cfws()?;
        let n = self.0.iter().take_while(|&&b| is_token(b)).count();
        if n == 0 {
            return Err(MimeError::Syntax);
        }
        let (word, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(word)
    }

    fn expect(&mut self, wanted: u8) -> Result<(), MimeError> {
        self.skip_cfws()?;
        match self.0.split_first() {
            Some((&b, rest)) if b == wanted => {
                self.0 = rest;
                Ok(())
            }
            _ => Err(MimeError::Syntax),
        }
    }

    fn quoted(&mut self) -> Result<Vec<u8>, MimeError> {
        self.expect(b'"')?;
        let mut out = Vec::new();
        loop {
            let (&b, rest) = self.0.split_first().ok_or(MimeError::Syntax)?;
            self.0 = rest;
            match b {
                b'"' => return Ok(out),
                b'\r' | b'\n' | 0 => return Err(MimeError::Syntax),
                b'\\' => {
                    let (&next, rest) = self.0.split_first().ok_or(MimeError::Syntax)?;
                    if matches!(next, b'\r' | b'\n' | 0) {
                        return Err(MimeError::Syntax);
                    }
                    self.0 = rest;
                    out.push(next);
                }
                _ => out.push(b),
            }
        }
    }

    /// `*(";" parameter)` up to the end of the body.
    fn parameters(mut self) -> Result<Parameters, MimeError> {
        let mut pieces: Vec<Piece> = Vec::new();
        loop {
            self.skip_cfws()?;
            if self.0.is_empty() {
                break;
            }
            self.expect(b';')?;
            self.skip_cfws()?;
            if matches!(self.0.first(), None | Some(b';')) {
                continue;
            }
            if pieces.len() >= MAX_PARAMETERS {
                return Err(MimeError::TooManyParameters);
            }
            let (name, section, extended) = split_name(self.word()?)?;
            self.expect(b'=')?;
            self.skip_cfws()?;
            let quoted = self.0.first() == Some(&b'"');
            let value = if quoted {
                self.quoted()?
            } else {
                self.word()?.to_vec()
            };
            pieces.push(Piece {
                name,
                section,
                extended,
                quoted,
                value,
            });
        }

        let mut parameters: Vec<Parameter> = Vec::new();
        while let Some(name) = pieces.first().map(|p| p.name.clone()) {
            let (mut same, others): (Vec<Piece>, Vec<Piece>) =
                pieces.into_iter().partition(|p| p.name == name);
            pieces = others;
            same.sort_by_key(|p| p.section);
            parameters.push(assemble(&same)?);
        }
        Ok(Parameters(parameters))
    }
}
