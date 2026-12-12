//! Multipart bodies (RFC 2046 section 5.1) and the entity tree of a message.
//!
//! A delimiter is `--boundary` at the start of a line, then only white space, or `--` and white space. A line
//! that starts with `--boundary` and goes on differently is refused, as is `--boundary` after a bare CR or LF:
//! section 5.1 forbids such content in a part, and readers disagree about where those parts end.

use alloc::vec::Vec;
use core::fmt;

use crate::header::{self, DuplicateField, Header, HeaderError, Limits};
use crate::mime::{ContentType, MimeError};
use crate::transfer::{Decoded, TransferEncoding, UnknownEncoding};

/// No limit a caller sets lets [`Entity::parse`] recurse deeper than this.
pub const DEPTH_CEILING: usize = 64;

/// Whether `value` is a `boundary` of RFC 2046 section 5.1.1: 1 to 70 of the listed characters, the last not a
/// space.
pub(crate) fn is_boundary(value: &[u8]) -> bool {
    matches!(value.len(), 1..=70)
        && value.last() != Some(&b' ')
        && value
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b"'()+_,-./:=? ".contains(&b))
}

/// Why a body or a message could not be taken apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultipartError {
    /// The boundary parameter is absent or not one the grammar allows.
    Boundary,
    /// The body holds no delimiter line.
    NoDelimiter,
    /// A line could be read as a delimiter by one reader and as content by another.
    AmbiguousDelimiter,
    /// More parts than the limit.
    TooManyParts {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// Multiparts nested deeper than the limit.
    TooDeep {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// A header section was refused.
    Header(HeaderError),
    /// `Content-Type` or `Content-Transfer-Encoding` occurs twice in one header section.
    DuplicateField,
    /// The `Content-Transfer-Encoding` field is not a token.
    TransferField(MimeError),
    /// A multipart is labelled quoted-printable or base64, which RFC 2045 section 6.4 forbids.
    EncodedMultipart,
}

impl fmt::Display for MultipartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boundary => f.write_str("missing or invalid multipart boundary"),
            Self::NoDelimiter => f.write_str("no boundary delimiter line"),
            Self::AmbiguousDelimiter => f.write_str("ambiguous boundary delimiter line"),
            Self::TooManyParts { limit } => write!(f, "more than {limit} parts"),
            Self::TooDeep { limit } => write!(f, "multiparts nested deeper than {limit}"),
            Self::Header(e) => e.fmt(f),
            Self::DuplicateField => DuplicateField.fmt(f),
            Self::TransferField(e) => e.fmt(f),
            Self::EncodedMultipart => f.write_str("transfer encoding on a multipart"),
        }
    }
}

impl core::error::Error for MultipartError {}

impl From<HeaderError> for MultipartError {
    fn from(e: HeaderError) -> Self {
        Self::Header(e)
    }
}

impl From<DuplicateField> for MultipartError {
    fn from(_: DuplicateField) -> Self {
        Self::DuplicateField
    }
}

/// A multipart body taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Multipart<'a> {
    /// What came before the first delimiter. It is to be ignored (RFC 2046 section 5.1.1).
    pub preamble: &'a [u8],
    /// The body parts. The CRLF before a delimiter belongs to the delimiter, not to the part.
    pub parts: Vec<&'a [u8]>,
    /// What came after the closing delimiter, to be ignored too.
    pub epilogue: &'a [u8],
    /// Whether the closing delimiter was there. Without it the body was truncated and the last part may be.
    pub closed: bool,
}

/// Split a multipart body at its delimiter lines.
///
/// # Errors
///
/// [`MultipartError::Boundary`], [`NoDelimiter`](MultipartError::NoDelimiter),
/// [`AmbiguousDelimiter`](MultipartError::AmbiguousDelimiter) or
/// [`TooManyParts`](MultipartError::TooManyParts).
pub fn split<'a>(
    body: &'a [u8],
    boundary: &str,
    max_parts: usize,
) -> Result<Multipart<'a>, MultipartError> {
    if !is_boundary(boundary.as_bytes()) {
        return Err(MultipartError::Boundary);
    }
    let mut dashes = Vec::with_capacity(boundary.len() + 2);
    dashes.extend_from_slice(b"--");
    dashes.extend_from_slice(boundary.as_bytes());

    let mut found = Multipart {
        preamble: &[],
        parts: Vec::new(),
        epilogue: &[],
        closed: false,
    };
    // Where the part being read starts, once a delimiter has been seen.
    let mut start = None;
    let mut at = 0;
    while at < body.len() {
        if !body[at..].starts_with(&dashes) {
            at += 1;
            continue;
        }
        let before = &body[..at];
        if !(before.is_empty() || before.ends_with(b"\r\n")) {
            if before.ends_with(b"\n") || before.ends_with(b"\r") {
                return Err(MultipartError::AmbiguousDelimiter);
            }
            at += 1;
            continue;
        }
        let mut after = at + dashes.len();
        let close = body[after..].starts_with(b"--");
        if close {
            after += 2;
        }
        while matches!(body.get(after), Some(b' ' | b'\t')) {
            after += 1;
        }
        if body[after..].starts_with(b"\r\n") {
            after += 2;
        } else if after < body.len() {
            return Err(MultipartError::AmbiguousDelimiter);
        }
        let end = at.saturating_sub(2);
        match start {
            None => found.preamble = &body[..end],
            Some(from) => push_part(&mut found.parts, &body[from..end.max(from)], max_parts)?,
        }
        start = Some(after);
        at = after;
        if close {
            found.closed = true;
            found.epilogue = &body[after..];
            return Ok(found);
        }
    }
    let from = start.ok_or(MultipartError::NoDelimiter)?;
    if from < body.len() {
        push_part(&mut found.parts, &body[from..], max_parts)?;
    }
    Ok(found)
}

fn push_part<'a>(
    parts: &mut Vec<&'a [u8]>,
    part: &'a [u8],
    limit: usize,
) -> Result<(), MultipartError> {
    if parts.len() >= limit {
        return Err(MultipartError::TooManyParts { limit });
    }
    parts.push(part);
    Ok(())
}

/// Bounds on [`Entity::parse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityLimits {
    /// For each header section.
    pub header: Limits,
    /// How many multiparts may enclose one another, at most [`DEPTH_CEILING`].
    pub max_depth: usize,
    /// How many body parts the whole tree may hold.
    pub max_parts: usize,
}

impl Default for EntityLimits {
    fn default() -> Self {
        Self {
            header: Limits::default(),
            max_depth: 16,
            max_parts: 1000,
        }
    }
}

/// A message or body part, with the parts of a multipart below it.
///
/// An encapsulated `message/rfc822` is left as a body; parse it again to look inside, counting the depth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity<'a> {
    /// The header section.
    pub header: Header,
    /// The media type in force: the field's, or the default when it is absent or invalid.
    pub content_type: ContentType,
    /// The `Content-Type` field was there and could not be parsed (RFC 2045 section 5.2).
    pub content_type_invalid: bool,
    /// The transfer encoding in force.
    pub encoding: TransferEncoding,
    /// The body as received, still encoded.
    pub body: &'a [u8],
    /// The parts, when this is a multipart.
    pub parts: Vec<Entity<'a>>,
    /// For a multipart, whether the closing delimiter was there; otherwise `true`.
    pub closed: bool,
}

impl<'a> Entity<'a> {
    /// Parse a complete message or body part.
    ///
    /// # Errors
    ///
    /// [`MultipartError`].
    pub fn parse(octets: &'a [u8], limits: &EntityLimits) -> Result<Self, MultipartError> {
        let mut parts = 0;
        Self::walk(octets, limits, ContentType::text_plain(), 0, &mut parts)
    }

    /// The body with its transfer encoding undone.
    ///
    /// # Errors
    ///
    /// [`UnknownEncoding`].
    pub fn decoded_body(&self) -> Result<Decoded, UnknownEncoding> {
        self.encoding.decode(self.body)
    }

    fn walk(
        octets: &'a [u8],
        limits: &EntityLimits,
        default: ContentType,
        depth: usize,
        count: &mut usize,
    ) -> Result<Self, MultipartError> {
        let (header, body) = header::parse(octets, &limits.header)?;
        let (content_type, content_type_invalid) = match header.get_unique("Content-Type")? {
            None => (default, false),
            Some(field) => match ContentType::parse(&field.value()) {
                Ok(parsed) => (parsed, false),
                Err(_) => (ContentType::text_plain(), true),
            },
        };
        let encoding = match header.get_unique("Content-Transfer-Encoding")? {
            None => TransferEncoding::default(),
            Some(field) => {
                TransferEncoding::parse(&field.value()).map_err(MultipartError::TransferField)?
            }
        };
        let mut entity = Self {
            header,
            content_type,
            content_type_invalid,
            encoding,
            body,
            parts: Vec::new(),
            closed: true,
        };
        // An unknown encoding makes the entity opaque (RFC 2045 section 6.4).
        if entity.content_type.main != "multipart"
            || matches!(entity.encoding, TransferEncoding::Other(_))
        {
            return Ok(entity);
        }
        if !entity.encoding.is_identity() {
            return Err(MultipartError::EncodedMultipart);
        }
        let max_depth = limits.max_depth.min(DEPTH_CEILING);
        if depth >= max_depth {
            return Err(MultipartError::TooDeep { limit: max_depth });
        }
        let boundary = entity
            .content_type
            .boundary()
            .ok_or(MultipartError::Boundary)?;
        let left = limits.max_parts - *count;
        let split = split(body, boundary, left).map_err(|e| match e {
            MultipartError::TooManyParts { .. } => MultipartError::TooManyParts {
                limit: limits.max_parts,
            },
            other => other,
        })?;
        *count += split.parts.len();
        entity.closed = split.closed;
        let digest = entity.content_type.sub == "digest";
        for part in split.parts {
            let default = if digest {
                ContentType::message_rfc822()
            } else {
                ContentType::text_plain()
            };
            entity
                .parts
                .push(Self::walk(part, limits, default, depth + 1, count)?);
        }
        Ok(entity)
    }
}
