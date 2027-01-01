//! Message identifiers: `Message-ID`, `In-Reply-To` and `References` (RFC 5322 sections 3.6.4 and 4.5.4).

use alloc::vec::Vec;
use core::fmt;

use crate::message::address::{AddrSpec, Parser};
use crate::message::structured::{self, Kind, ListLimits, StructuredError};

/// One `msg-id`, without its angle brackets.
///
/// The obsolete forms allow quotes, white space and comments inside an identifier that mean nothing, so two
/// spellings of one identifier compare equal here and are written the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageId(AddrSpec);

impl MessageId {
    /// What is left of the `@`.
    #[must_use]
    pub fn id_left(&self) -> &str {
        self.0.local_part()
    }

    /// What is right of the `@`.
    #[must_use]
    pub fn id_right(&self) -> &str {
        self.0.domain()
    }
}

/// `id-left@id-right`; write it between angle brackets.
impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The rest of `<id-left@id-right>` once the `<` has been taken.
fn close(parser: &mut Parser<'_, '_>) -> Result<MessageId, StructuredError> {
    let id = parser.addr_spec()?;
    if parser.eat(b'>') {
        Ok(MessageId(id))
    } else {
        Err(StructuredError::Syntax)
    }
}

/// Parse the body of a `Message-ID` or `Resent-Message-ID` field: exactly one identifier.
///
/// # Errors
///
/// [`StructuredError`].
pub fn parse_message_id(body: &[u8], limits: &ListLimits) -> Result<MessageId, StructuredError> {
    let text = structured::text(body, limits.max_octets)?;
    let tokens = structured::tokenize(text)?;
    let mut parser = Parser::new(text, &tokens, limits.max_entries);
    if !parser.eat(b'<') {
        return Err(StructuredError::Syntax);
    }
    let id = close(&mut parser)?;
    if parser.done() {
        Ok(id)
    } else {
        Err(StructuredError::Syntax)
    }
}

/// Parse the body of an `In-Reply-To` or `References` field. The phrases the obsolete syntax mixed in are
/// ignored (section 4.5.4), so the result may be empty.
///
/// # Errors
///
/// [`StructuredError`]; also for a comma, which the grammar allows in neither field.
pub fn parse_message_ids(
    body: &[u8],
    limits: &ListLimits,
) -> Result<Vec<MessageId>, StructuredError> {
    let text = structured::text(body, limits.max_octets)?;
    let tokens = structured::tokenize(text)?;
    let mut parser = Parser::new(text, &tokens, limits.max_entries);
    let mut ids = Vec::new();
    while !parser.done() {
        if parser.eat(b'<') {
            if ids.len() >= limits.max_entries {
                return Err(StructuredError::TooMany {
                    limit: limits.max_entries,
                });
            }
            ids.push(close(&mut parser)?);
        } else if matches!(
            parser.peek(),
            Some(Kind::Atom(_) | Kind::Quoted(_) | Kind::Dot)
        ) {
            parser.at += 1;
        } else {
            return Err(StructuredError::Syntax);
        }
    }
    Ok(ids)
}
