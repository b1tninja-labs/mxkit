//! Multipart bodies (RFC 2046 section 5.1) and the entity tree of a message.
//!
//! A delimiter is `--boundary` at the start of a line, then only white space, or `--` and white space. A line
//! that starts with `--boundary` and goes on differently is refused, as is `--boundary` after a bare CR or LF:
//! section 5.1 forbids such content in a part, and readers disagree about where those parts end.

use alloc::vec::Vec;
use core::fmt;

use crate::message::header::{self, DuplicateField, Header, HeaderError, Limits};
use crate::message::mime::{ContentType, MimeError};
use crate::message::transfer::{Decoded, TransferEncoding, UnknownEncoding};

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
    /// A multipart, or a `message/rfc822` being walked into, is labelled quoted-printable or base64, which
    /// RFC 2045 section 6.4 forbids.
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
            Self::EncodedMultipart => f.write_str("transfer encoding on a composite type"),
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

/// Why a multipart body could not be composed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ComposeError {
    /// The boundary is not one the grammar allows.
    Boundary,
    /// There is no part; the grammar asks for at least one.
    NoParts,
    /// A part holds `--boundary` at the start of a line.
    BoundaryInPart {
        /// Which part, from 0.
        part: usize,
    },
}

impl fmt::Display for ComposeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boundary => f.write_str("invalid multipart boundary"),
            Self::NoParts => f.write_str("a multipart needs a part"),
            Self::BoundaryInPart { part } => write!(f, "part {part} holds the boundary"),
        }
    }
}

impl core::error::Error for ComposeError {}

/// Compose a multipart body from complete parts, each its header section, an empty line and its body.
///
/// The body has no preamble, epilogue or transport padding, and ends with the closing delimiter and CRLF.
/// [`split`] returns the parts exactly as given. `boundary` comes from the caller, who makes it unlikely to
/// occur: this crate has no random source, and refuses rather than changes it when a part holds it. Label the
/// result with it, for instance with [`compose_content_type`](crate::message::mime::compose_content_type). The parts'
/// own line ends and line lengths are not checked.
///
/// # Errors
///
/// [`ComposeError`].
pub fn compose(parts: &[&[u8]], boundary: &str) -> Result<Vec<u8>, ComposeError> {
    if !is_boundary(boundary.as_bytes()) {
        return Err(ComposeError::Boundary);
    }
    if parts.is_empty() {
        return Err(ComposeError::NoParts);
    }
    let mut dashes = Vec::with_capacity(boundary.len() + 2);
    dashes.extend_from_slice(b"--");
    dashes.extend_from_slice(boundary.as_bytes());

    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        // A bare CR or LF counts as a line start too: [`split`] refuses a delimiter after one.
        let held = (0..part.len()).any(|at| {
            (at == 0 || matches!(part[at - 1], b'\r' | b'\n')) && part[at..].starts_with(&dashes)
        });
        if held {
            return Err(ComposeError::BoundaryInPart { part: i });
        }
        out.extend_from_slice(&dashes);
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(part);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(&dashes);
    out.extend_from_slice(b"--\r\n");
    Ok(out)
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
    /// How many multiparts and encapsulated messages may enclose one another, at most [`DEPTH_CEILING`].
    pub max_depth: usize,
    /// How many body parts and encapsulated messages the whole tree may hold.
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
/// [`parse`](Self::parse) leaves an encapsulated message as a body;
/// [`parse_with_messages`](Self::parse_with_messages) walks into it.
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
    /// The parts, when this is a multipart; for an encapsulated message that was walked into, the message.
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
        let mut walk = Walk {
            limits,
            messages: false,
            parts: 0,
        };
        walk.entity(octets, ContentType::text_plain(), 0)
    }

    /// As [`parse`](Self::parse), and walk into `message/rfc822` and `message/global` as well: such an entity
    /// gets the encapsulated message as its only part. Each counts against [`EntityLimits::max_depth`] and
    /// [`EntityLimits::max_parts`] like a multipart and a part.
    ///
    /// A `message/global` body in quoted-printable or base64, which RFC 6532 section 3.7 allows, stays a body,
    /// since decoded octets cannot be borrowed: decode it with [`decoded_body`](Self::decoded_body) and parse
    /// the result, with a smaller depth.
    ///
    /// # Errors
    ///
    /// [`MultipartError`].
    pub fn parse_with_messages(
        octets: &'a [u8],
        limits: &EntityLimits,
    ) -> Result<Self, MultipartError> {
        let mut walk = Walk {
            limits,
            messages: true,
            parts: 0,
        };
        walk.entity(octets, ContentType::text_plain(), 0)
    }

    /// The body with its transfer encoding undone.
    ///
    /// # Errors
    ///
    /// [`UnknownEncoding`].
    pub fn decoded_body(&self) -> Result<Decoded, UnknownEncoding> {
        self.encoding.decode(self.body)
    }
}

/// The state of one walk over an entity tree.
struct Walk<'l> {
    limits: &'l EntityLimits,
    /// Whether to walk into encapsulated messages.
    messages: bool,
    /// Parts and encapsulated messages counted so far.
    parts: usize,
}

impl Walk<'_> {
    fn deeper(&self, depth: usize) -> Result<usize, MultipartError> {
        let limit = self.limits.max_depth.min(DEPTH_CEILING);
        if depth >= limit {
            return Err(MultipartError::TooDeep { limit });
        }
        Ok(depth + 1)
    }

    fn entity<'a>(
        &mut self,
        octets: &'a [u8],
        default: ContentType,
        depth: usize,
    ) -> Result<Entity<'a>, MultipartError> {
        let (header, body) = header::parse(octets, &self.limits.header)?;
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
        let mut entity = Entity {
            header,
            content_type,
            content_type_invalid,
            encoding,
            body,
            parts: Vec::new(),
            closed: true,
        };
        // An unknown encoding makes the entity opaque (RFC 2045 section 6.4).
        if matches!(entity.encoding, TransferEncoding::Other(_)) {
            return Ok(entity);
        }
        match (
            entity.content_type.main.as_str(),
            entity.content_type.sub.as_str(),
        ) {
            ("multipart", _) => self.multipart(&mut entity, depth)?,
            ("message", "rfc822" | "global") if self.messages => {
                self.message(&mut entity, depth)?;
            }
            _ => {}
        }
        Ok(entity)
    }

    fn multipart(&mut self, entity: &mut Entity<'_>, depth: usize) -> Result<(), MultipartError> {
        if !entity.encoding.is_identity() {
            return Err(MultipartError::EncodedMultipart);
        }
        let inside = self.deeper(depth)?;
        let boundary = entity
            .content_type
            .boundary()
            .ok_or(MultipartError::Boundary)?;
        let max_parts = self.limits.max_parts;
        let split = split(entity.body, boundary, max_parts - self.parts).map_err(|e| match e {
            MultipartError::TooManyParts { .. } => {
                MultipartError::TooManyParts { limit: max_parts }
            }
            other => other,
        })?;
        self.parts += split.parts.len();
        entity.closed = split.closed;
        let digest = entity.content_type.sub == "digest";
        for part in split.parts {
            let default = if digest {
                ContentType::message_rfc822()
            } else {
                ContentType::text_plain()
            };
            entity.parts.push(self.entity(part, default, inside)?);
        }
        Ok(())
    }

    fn message(&mut self, entity: &mut Entity<'_>, depth: usize) -> Result<(), MultipartError> {
        if !entity.encoding.is_identity() {
            // RFC 6532 section 3.7 lets `message/global` be encoded.
            return if entity.content_type.sub == "global" {
                Ok(())
            } else {
                Err(MultipartError::EncodedMultipart)
            };
        }
        let inside = self.deeper(depth)?;
        if self.parts >= self.limits.max_parts {
            return Err(MultipartError::TooManyParts {
                limit: self.limits.max_parts,
            });
        }
        self.parts += 1;
        let message = self.entity(entity.body, ContentType::text_plain(), inside)?;
        entity.parts.push(message);
        Ok(())
    }
}
