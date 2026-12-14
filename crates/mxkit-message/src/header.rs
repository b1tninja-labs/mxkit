//! Header sections (RFC 5322 sections 2.2 and 3.6.8, with the obsolete forms of section 4 that a receiver has
//! to accept), and header fields with UTF-8 text (RFC 6532).
//!
//! Reading keeps every octet: [`Field::raw`] is what arrived, folding included, so the fields of a [`Header`]
//! concatenated are the header section without its closing empty line. Lines end with CRLF and nothing else.

use alloc::vec::Vec;
use core::fmt;

use mxkit_core::{LineBuffer, LineError};

/// The longest line RFC 5322 section 2.1.1 permits, without CRLF. RFC 6532 section 3.4 counts it in octets.
const MAX_WRITTEN_LINE: usize = 998;

/// Bounds on a header section being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Longest line accepted, counting its CRLF. The default is above the 998 of RFC 5322 section 2.1.1, which
    /// asks receivers to be robust; set 1000 to hold the sender to the limit.
    pub max_line: usize,
    /// Most octets in the whole section, the closing empty line included.
    pub max_section: usize,
    /// Most fields.
    pub max_fields: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_line: 8 * 1024,
            max_section: 256 * 1024,
            max_fields: 1000,
        }
    }
}

/// Why a header section was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderError {
    /// A line is too long, or holds a CR or LF that is not part of a CRLF pair.
    Line(LineError),
    /// The section is larger than [`Limits::max_section`].
    SectionTooLong {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// There are more fields than [`Limits::max_fields`].
    TooManyFields {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// A line that starts a field has no colon, or its name is empty or holds an octet a name may not.
    BadFieldName,
    /// The section starts with a folded line, which continues nothing.
    UnexpectedContinuation,
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Line(e) => e.fmt(f),
            Self::SectionTooLong { limit } => {
                write!(f, "header section longer than {limit} octets")
            }
            Self::TooManyFields { limit } => write!(f, "more than {limit} header fields"),
            Self::BadFieldName => f.write_str("invalid header field name"),
            Self::UnexpectedContinuation => f.write_str("folded line before any header field"),
        }
    }
}

impl core::error::Error for HeaderError {}

impl From<LineError> for HeaderError {
    fn from(e: LineError) -> Self {
        Self::Line(e)
    }
}

/// `ftext` of RFC 5322 section 3.6.8: printable US-ASCII except the colon.
fn is_ftext(b: u8) -> bool {
    matches!(b, 33..=57 | 59..=126)
}

fn is_wsp(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// One header field, as received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    raw: Vec<u8>,
    name_len: usize,
    colon: usize,
}

impl Field {
    fn start(line: &[u8]) -> Result<Self, HeaderError> {
        let colon = line
            .iter()
            .position(|&b| b == b':')
            .ok_or(HeaderError::BadFieldName)?;
        // RFC 5322 section 4.5.8 allows white space between the name and the colon.
        let name_len = line[..colon]
            .iter()
            .rposition(|&b| !is_wsp(b))
            .map_or(0, |i| i + 1);
        if name_len == 0 || !line[..name_len].iter().all(|&b| is_ftext(b)) {
            return Err(HeaderError::BadFieldName);
        }
        Ok(Self {
            raw: line.to_vec(),
            name_len,
            colon,
        })
    }

    /// The field name as it was written. Compare names ignoring case, or use [`is`](Self::is).
    #[must_use]
    pub fn name(&self) -> &str {
        // Only ftext, which is ASCII, gets this far.
        core::str::from_utf8(&self.raw[..self.name_len]).unwrap_or_default()
    }

    /// Whether the field has this name, ignoring ASCII case.
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.name().eq_ignore_ascii_case(name)
    }

    /// Every octet of the field, folding and final CRLF included.
    #[must_use]
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }

    /// What follows the colon, unfolded (RFC 5322 section 2.2.3): the CRLFs are removed and nothing else.
    #[must_use]
    pub fn unfolded(&self) -> Vec<u8> {
        // CR and LF only occur here as CRLF pairs; the reader refused every other use.
        self.raw[self.colon + 1..]
            .iter()
            .copied()
            .filter(|&b| b != b'\r' && b != b'\n')
            .collect()
    }

    /// The unfolded body without its leading and trailing white space.
    #[must_use]
    pub fn value(&self) -> Vec<u8> {
        let mut v = self.unfolded();
        let end = v.iter().rposition(|&b| !is_wsp(b)).map_or(0, |i| i + 1);
        v.truncate(end);
        let start = v.iter().position(|&b| !is_wsp(b)).unwrap_or(v.len());
        v.drain(..start);
        v
    }
}

/// A field name occurs more than once where the caller needed at most one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DuplicateField;

impl fmt::Display for DuplicateField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("header field occurs more than once")
    }
}

impl core::error::Error for DuplicateField {}

/// The fields of one header section, in the order received.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    fields: Vec<Field>,
}

impl Header {
    /// All fields in order.
    #[must_use]
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// Every field with this name, ignoring case.
    pub fn get_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Field> {
        self.fields.iter().filter(move |f| f.is(name))
    }

    /// The only field with this name, or `None`.
    ///
    /// # Errors
    ///
    /// [`DuplicateField`] when there are two or more, because two readers may not agree on which one counts.
    pub fn get_unique(&self, name: &str) -> Result<Option<&Field>, DuplicateField> {
        let mut found = self.fields.iter().filter(|f| f.is(name));
        let first = found.next();
        if found.next().is_some() {
            return Err(DuplicateField);
        }
        Ok(first)
    }
}

/// Reads a header section from octets delivered in any number of pieces.
///
/// ```
/// use mxkit_message::header::{HeaderReader, Limits};
///
/// let mut reader = HeaderReader::new(Limits::default());
/// reader.push(b"Subject: This\r\n is a te");
/// assert!(reader.poll().unwrap().is_none());
/// reader.push(b"st\r\n\r\nbody");
/// let header = reader.poll().unwrap().unwrap();
/// assert_eq!(header.fields()[0].value(), b"This is a test");
/// assert_eq!(reader.take_rest(), b"body");
/// ```
#[derive(Debug, Clone)]
pub struct HeaderReader {
    limits: Limits,
    lines: LineBuffer,
    header: Header,
    size: usize,
    done: bool,
    failed: Option<HeaderError>,
}

impl HeaderReader {
    /// A reader at the start of a header section.
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            lines: LineBuffer::new(),
            header: Header::default(),
            size: 0,
            done: false,
            failed: None,
        }
    }

    /// Add received octets. Call [`poll`](Self::poll) after each call, so that the buffer stays small.
    pub fn push(&mut self, data: &[u8]) {
        if self.failed.is_none() {
            self.lines.push(data);
        }
    }

    /// The header section, once its closing empty line has arrived; `None` while more octets are needed, and
    /// again after the header has been handed out.
    ///
    /// # Errors
    ///
    /// [`HeaderError`]. It is permanent: every later call returns it too.
    pub fn poll(&mut self) -> Result<Option<Header>, HeaderError> {
        if let Some(e) = self.failed {
            return Err(e);
        }
        if self.done {
            return Ok(None);
        }
        match self.advance() {
            Ok(true) => {
                self.done = true;
                Ok(Some(core::mem::take(&mut self.header)))
            }
            Ok(false) => Ok(None),
            Err(e) => {
                self.failed = Some(e);
                self.lines = LineBuffer::new();
                self.header = Header::default();
                Err(e)
            }
        }
    }

    /// The octets after the empty line, which are the start of the body. Empty until the section is complete.
    #[must_use]
    pub fn take_rest(&mut self) -> Vec<u8> {
        if self.done {
            self.lines.take(usize::MAX)
        } else {
            Vec::new()
        }
    }

    fn advance(&mut self) -> Result<bool, HeaderError> {
        while let Some(mut line) = self.lines.next_line(self.limits.max_line)? {
            self.count(line.len() + 2)?;
            if line.is_empty() {
                return Ok(true);
            }
            line.extend_from_slice(b"\r\n");
            self.add_line(&line)?;
        }
        // An unfinished line already counts against the section.
        if self.size.saturating_add(self.lines.len()) > self.limits.max_section {
            return Err(HeaderError::SectionTooLong {
                limit: self.limits.max_section,
            });
        }
        Ok(false)
    }

    fn count(&mut self, octets: usize) -> Result<(), HeaderError> {
        self.size = self.size.saturating_add(octets);
        if self.size > self.limits.max_section {
            return Err(HeaderError::SectionTooLong {
                limit: self.limits.max_section,
            });
        }
        Ok(())
    }

    fn add_line(&mut self, line: &[u8]) -> Result<(), HeaderError> {
        if line.first().is_some_and(|&b| is_wsp(b)) {
            let field = self
                .header
                .fields
                .last_mut()
                .ok_or(HeaderError::UnexpectedContinuation)?;
            field.raw.extend_from_slice(line);
        } else {
            if self.header.fields.len() >= self.limits.max_fields {
                return Err(HeaderError::TooManyFields {
                    limit: self.limits.max_fields,
                });
            }
            self.header.fields.push(Field::start(line)?);
        }
        Ok(())
    }
}

/// Parse the header section at the start of a complete message or body part, returning it and the body.
///
/// The body is what follows the empty line. When there is no empty line, all of `input` is header section and
/// the body is empty; a last line without CRLF is then accepted, since a multipart delimiter takes the CRLF
/// before it. Use [`HeaderReader`] for input that is still arriving.
///
/// # Errors
///
/// [`HeaderError`].
pub fn parse<'a>(input: &'a [u8], limits: &Limits) -> Result<(Header, &'a [u8]), HeaderError> {
    let mut reader = HeaderReader::new(*limits);
    let mut used = 0;
    for chunk in input.split_inclusive(|&b| b == b'\n') {
        used += chunk.len();
        // A longer chunk is refused as too long whatever follows, so there is no need to copy it all.
        reader.push(&chunk[..chunk.len().min(limits.max_line.saturating_add(1))]);
        if let Some(header) = reader.poll()? {
            return Ok((header, &input[used..]));
        }
    }
    let last = reader.lines.take(usize::MAX);
    if !last.is_empty() {
        if last.ends_with(b"\r") {
            return Err(HeaderError::Line(LineError::BareCr));
        }
        reader.count(last.len())?;
        reader.add_line(&last)?;
    }
    Ok((reader.header, &[]))
}

/// What text a written field body may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    /// US-ASCII only, as RFC 5322 requires. Put other text into encoded words first.
    Ascii,
    /// UTF-8 as well, for messages sent with `SMTPUTF8` (RFC 6532).
    Utf8,
}

/// Why a field could not be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteError {
    /// The name is empty or holds an octet a field name may not.
    Name,
    /// The body holds CR, LF, NUL or another control character other than tab.
    ForbiddenCharacter,
    /// The body holds non-ASCII text and [`Text::Ascii`] was asked for.
    NonAscii,
    /// A stretch without white space cannot fit in a line of 998 octets.
    LineTooLong,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Name => "invalid header field name",
            Self::ForbiddenCharacter => "control character in header field body",
            Self::NonAscii => "non-ASCII text in header field body",
            Self::LineTooLong => "header field body cannot be folded within 998 octets",
        })
    }
}

impl core::error::Error for WriteError {}

/// Append `Name: value` and CRLF to `out`, folding before existing white space (RFC 5322 section 2.2.3).
///
/// Lines are kept to 78 characters where the white space allows it, or 76 when the value holds encoded words
/// (RFC 2047 section 2). No line is made of white space alone. Unfolding what was written gives a space followed
/// by `value`. Folding looks only at white space, so give a structured value in the shape it should fold.
///
/// # Errors
///
/// [`WriteError`]; `out` is then unchanged.
pub fn write_field(
    out: &mut Vec<u8>,
    name: &str,
    value: &str,
    text: Text,
) -> Result<(), WriteError> {
    if name.is_empty() || !name.bytes().all(is_ftext) {
        return Err(WriteError::Name);
    }
    // The name and its colon are on one line whatever follows.
    if name.len() >= MAX_WRITTEN_LINE {
        return Err(WriteError::LineTooLong);
    }
    if value.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f) {
        return Err(WriteError::ForbiddenCharacter);
    }
    if text == Text::Ascii && !value.is_ascii() {
        return Err(WriteError::NonAscii);
    }
    let width = if value.contains("=?") { 76 } else { 78 };

    let mut body = Vec::with_capacity(value.len() + 1);
    if !value.is_empty() {
        body.push(b' ');
        body.extend_from_slice(value.as_bytes());
    }

    let mut field = Vec::with_capacity(name.len() + body.len() + 8);
    field.extend_from_slice(name.as_bytes());
    field.push(b':');
    let (mut octets, mut chars) = (field.len(), field.len());
    let mut rest = &body[..];
    while !rest.is_empty() {
        // One piece: a run of white space and the run of other octets after it.
        let space = rest.iter().take_while(|&&b| is_wsp(b)).count();
        let word = rest[space..].iter().take_while(|&&b| !is_wsp(b)).count();
        let (piece, tail) = rest.split_at(space + word);
        rest = tail;
        let piece_chars = piece.iter().filter(|&&b| b & 0xc0 != 0x80).count();
        if word > 0 && space > 0 && chars + piece_chars > width {
            field.extend_from_slice(b"\r\n");
            (octets, chars) = (0, 0);
        }
        field.extend_from_slice(piece);
        octets += piece.len();
        chars += piece_chars;
        if octets > MAX_WRITTEN_LINE {
            return Err(WriteError::LineTooLong);
        }
    }
    if octets > MAX_WRITTEN_LINE {
        return Err(WriteError::LineTooLong);
    }
    field.extend_from_slice(b"\r\n");
    out.append(&mut field);
    Ok(())
}
