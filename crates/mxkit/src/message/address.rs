//! Mailbox and address lists (RFC 5322 section 3.4), with the obsolete forms of section 4.4 and group syntax
//! wherever RFC 6854 allows it, `From` and `Sender` included.
//!
//! An address that was read holds no control character, so its text form is safe to write into a header line.
//! It is not checked against RFC 5321: a protocol crate decides what it will deliver to.
//!
//! To write a header that names a person, use [`write_mailbox`], never `format!("{name} <{address}>")`: a name
//! such as `x <a@evil.example>, ` would add an address.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write as _};

use crate::message::charset::Charset;
use crate::message::encoded_word::{self, Text};
use crate::message::structured::{self, Kind, ListLimits, StructuredError, Token};

/// `local-part@domain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddrSpec {
    local: String,
    domain: String,
}

impl AddrSpec {
    /// An address from its two parts, as they are meant: no quotes around the local part.
    ///
    /// Only what [`write_mailbox`] will write is accepted.
    ///
    /// ```
    /// use mxkit::message::address::AddrSpec;
    ///
    /// let address = AddrSpec::new("a b", "example.org").unwrap();
    /// assert_eq!(address.to_string(), "\"a b\"@example.org");
    /// assert!(AddrSpec::new("a", "example.org>, <b@example.net").is_err());
    /// ```
    ///
    /// # Errors
    ///
    /// [`MailboxError`].
    pub fn new(local_part: &str, domain: &str) -> Result<Self, MailboxError> {
        let address = Self {
            local: String::from(local_part),
            domain: String::from(domain),
        };
        address.check_writable()?;
        Ok(address)
    }

    /// What a parser accepted is not all fit to be written again for other readers.
    fn check_writable(&self) -> Result<(), MailboxError> {
        if self.local.len().saturating_add(self.domain.len()) > MAX_ADDRESS {
            return Err(MailboxError::TooLong { limit: MAX_ADDRESS });
        }
        if self.local.chars().chain(self.domain.chars()).any(forbidden) {
            return Err(MailboxError::ForbiddenCharacter);
        }
        let literal = self
            .domain
            .strip_prefix('[')
            .and_then(|d| d.strip_suffix(']'))
            .is_some_and(|d| {
                !d.is_empty()
                    && d.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".:-".contains(&b))
            });
        // An encoded word has no place in an address (RFC 2047 section 5), but some readers decode one there.
        if self.local.contains("=?")
            || self.domain.contains("=?")
            || !(literal || structured::is_dot_atom(&self.domain))
        {
            return Err(MailboxError::Address);
        }
        Ok(())
    }

    /// The local part as it is meant: without quotes, quoted pairs or comments.
    #[must_use]
    pub fn local_part(&self) -> &str {
        &self.local
    }

    /// The domain, or a domain literal with its brackets.
    #[must_use]
    pub fn domain(&self) -> &str {
        &self.domain
    }
}

/// The form to write: the local part quoted only when it is not a dot-atom.
impl fmt::Display for AddrSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if structured::is_dot_atom(&self.local) {
            f.write_str(&self.local)?;
        } else {
            f.write_char('"')?;
            for c in self.local.chars() {
                if c == '"' || c == '\\' {
                    f.write_char('\\')?;
                }
                f.write_char(c)?;
            }
            f.write_char('"')?;
        }
        f.write_char('@')?;
        f.write_str(&self.domain)
    }
}

/// Longest display name [`write_phrase`] takes, in octets.
pub const MAX_DISPLAY_NAME: usize = 4096;

/// Longest address that is written, local part and domain together, in octets. It fits a line however it has to
/// be quoted. RFC 5321 sets lower limits for delivery; those are a protocol crate's to apply.
pub const MAX_ADDRESS: usize = 480;

/// The longest stretch without white space left unencoded, as for an encoded word.
const MAX_STRETCH: usize = 75;

/// Why a phrase or a mailbox was not written. No variant carries any of the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MailboxError {
    /// CR, LF, NUL or another control character (tab is allowed), a line or paragraph separator, or a character
    /// that embeds, overrides or isolates a text direction.
    ForbiddenCharacter,
    /// The name or the address is longer than the limit.
    TooLong {
        /// The limit that was exceeded, in octets.
        limit: usize,
    },
    /// The address cannot be written: its domain is neither a dot-atom nor an address literal of letters,
    /// digits, `.`, `:` and `-`, or one of its parts holds `=?`.
    Address,
}

impl fmt::Display for MailboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForbiddenCharacter => f.write_str("forbidden character in a mailbox"),
            Self::TooLong { limit } => write!(f, "mailbox part longer than {limit} octets"),
            Self::Address => f.write_str("address cannot be written"),
        }
    }
}

impl core::error::Error for MailboxError {}

/// Controls but tab, the separators U+2028 and U+2029, and the directional formatting characters that reorder
/// the text around them.
fn forbidden(c: char) -> bool {
    (c.is_control() && c != '\t') || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Write `name` as a `phrase` (RFC 5322 section 3.2.5), for a display name or a group name. Nothing in it is
/// syntax to a reader: the result is one of
///
/// * the name itself, when it is atoms separated by single spaces;
/// * a quoted string with `"` and `\` quoted, when it is other printable US-ASCII;
/// * encoded words in UTF-8 (RFC 2047 section 5, rule 3), when it holds anything else, holds `=?`, which some
///   readers decode even inside quotes, or has a stretch of more than 75 octets without white space.
///
/// The result is US-ASCII and holds no CR or LF. [`write_field`](crate::message::header::write_field) folds it at its
/// white space, and [`decode_phrase`](crate::message::encoded_word::decode_phrase) gives `name` back.
///
/// The name remains a claim by whoever supplied it: it may read like an address. The characters that reorder
/// text are refused, but right-to-left letters are not, so a program that shows a name next to an address
/// should isolate the two.
///
/// # Errors
///
/// [`MailboxError::ForbiddenCharacter`] or [`MailboxError::TooLong`]; nothing is removed or replaced.
pub fn write_phrase(name: &str) -> Result<String, MailboxError> {
    if name.len() > MAX_DISPLAY_NAME {
        return Err(MailboxError::TooLong {
            limit: MAX_DISPLAY_NAME,
        });
    }
    if name.chars().any(forbidden) {
        return Err(MailboxError::ForbiddenCharacter);
    }
    let printable = name
        .bytes()
        .all(|b| b == b'\t' || (b' '..=b'~').contains(&b));
    let fits = name.split([' ', '\t']).all(|w| w.len() <= MAX_STRETCH);
    if !printable || !fits || name.contains("=?") {
        // UTF-8 holds every character, and controls are refused above, so this does not fail.
        return encoded_word::encode_all(name, Charset::Utf8)
            .map_err(|_| MailboxError::ForbiddenCharacter);
    }
    let atoms = name
        .split(' ')
        .all(|word| !word.is_empty() && word.bytes().all(structured::is_atext));
    if atoms {
        return Ok(String::from(name));
    }
    let mut out = String::with_capacity(name.len() + 2);
    out.push('"');
    for c in name.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    Ok(out)
}

/// Write one mailbox (RFC 5322 section 3.4): `phrase <address>`, or the address alone when there is no name or
/// an empty one. Whatever the name holds, the result reads as this one mailbox, or nothing is written.
///
/// The result is a field body for [`write_field`](crate::message::header::write_field), and may be joined to others with
/// `, `. It is US-ASCII unless the address is not; such an address needs
/// [`Text::Utf8`](crate::message::header::Text::Utf8).
///
/// ```
/// use mxkit::message::address::{AddrSpec, write_mailbox};
///
/// let address = AddrSpec::new("ada", "example.org").unwrap();
/// let body = write_mailbox(Some("x <a@evil.example>, "), &address).unwrap();
/// assert_eq!(body, "\"x <a@evil.example>, \" <ada@example.org>");
/// ```
///
/// # Errors
///
/// [`MailboxError`]. An address that was read from a message may be one that is not written again.
pub fn write_mailbox(
    display_name: Option<&str>,
    address: &AddrSpec,
) -> Result<String, MailboxError> {
    address.check_writable()?;
    let mut out = String::new();
    // Writing to a String does not fail.
    match display_name {
        Some(name) if !name.is_empty() => {
            out = write_phrase(name)?;
            let _ = write!(out, " <{address}>");
        }
        _ => {
            let _ = write!(out, "{address}");
        }
    }
    Ok(out)
}

/// One mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mailbox {
    /// The name in front of the angle brackets, its encoded words decoded. It is text to show, not syntax:
    /// it may hold `<`, `@` or a comma, and it proves nothing about the address.
    pub display_name: Option<Text>,
    /// The address.
    pub address: AddrSpec,
}

/// A mailbox or a group of mailboxes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Address {
    /// One mailbox.
    Mailbox(Mailbox),
    /// `name: mailbox, mailbox;`, possibly with no member.
    Group {
        /// The group's display name.
        name: Text,
        /// The members.
        mailboxes: Vec<Mailbox>,
    },
}

impl Address {
    /// The mailbox, or the members of the group.
    #[must_use]
    pub fn mailboxes(&self) -> &[Mailbox] {
        match self {
            Self::Mailbox(mailbox) => core::slice::from_ref(mailbox),
            Self::Group { mailboxes, .. } => mailboxes,
        }
    }
}

/// Parse the body of a field that lists addresses: `From`, `To`, `Cc`, `Bcc`, `Reply-To` and their `Resent-`
/// forms.
///
/// The result is empty for a body of only white space, comments and commas, which `Bcc` may be and the others
/// may not: that is the caller's to check.
///
/// # Errors
///
/// [`StructuredError`].
pub fn parse_address_list(
    body: &[u8],
    limits: &ListLimits,
) -> Result<Vec<Address>, StructuredError> {
    let text = structured::text(body, limits.max_octets)?;
    let tokens = structured::tokenize(text)?;
    let mut parser = Parser::new(text, &tokens, limits.max_entries);
    let mut list = Vec::new();
    loop {
        while parser.eat(b',') {}
        if parser.done() {
            return Ok(list);
        }
        list.push(parser.address()?);
        if !parser.done() && !parser.eat(b',') {
            return Err(StructuredError::Syntax);
        }
    }
}

/// Parse a body that holds exactly one address, as `Sender` does.
///
/// # Errors
///
/// [`StructuredError`].
pub fn parse_address(body: &[u8], limits: &ListLimits) -> Result<Address, StructuredError> {
    let text = structured::text(body, limits.max_octets)?;
    let tokens = structured::tokenize(text)?;
    let mut parser = Parser::new(text, &tokens, limits.max_entries);
    let address = parser.address()?;
    if parser.done() {
        Ok(address)
    } else {
        Err(StructuredError::Syntax)
    }
}

pub(crate) struct Parser<'a, 't> {
    text: &'a str,
    tokens: &'t [Token<'a>],
    pub(crate) at: usize,
    entries: usize,
    max_entries: usize,
}

impl<'a, 't> Parser<'a, 't> {
    pub(crate) fn new(text: &'a str, tokens: &'t [Token<'a>], max_entries: usize) -> Self {
        Self {
            text,
            tokens,
            at: 0,
            entries: 0,
            max_entries,
        }
    }

    pub(crate) fn done(&self) -> bool {
        self.at >= self.tokens.len()
    }

    pub(crate) fn peek(&self) -> Option<&'t Kind<'a>> {
        self.tokens.get(self.at).map(|t| &t.kind)
    }

    pub(crate) fn eat(&mut self, special: u8) -> bool {
        let found = self.peek() == Some(&Kind::Special(special));
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, special: u8) -> Result<(), StructuredError> {
        if self.eat(special) {
            Ok(())
        } else {
            Err(StructuredError::Syntax)
        }
    }

    /// Step over atoms, quoted strings and dots, returning them.
    fn words(&mut self) -> &'t [Token<'a>] {
        let start = self.at;
        while matches!(
            self.peek(),
            Some(Kind::Atom(_) | Kind::Quoted(_) | Kind::Dot)
        ) {
            self.at += 1;
        }
        &self.tokens[start..self.at]
    }

    fn count(&mut self) -> Result<(), StructuredError> {
        self.entries += 1;
        if self.entries > self.max_entries {
            return Err(StructuredError::TooMany {
                limit: self.max_entries,
            });
        }
        Ok(())
    }

    fn address(&mut self) -> Result<Address, StructuredError> {
        self.count()?;
        let words = self.words();
        if !self.eat(b':') {
            return self.mailbox(words).map(Address::Mailbox);
        }
        let name = encoded_word::phrase(self.text, words)?;
        let mut mailboxes = Vec::new();
        loop {
            while self.eat(b',') {}
            if self.eat(b';') {
                return Ok(Address::Group { name, mailboxes });
            }
            self.count()?;
            let words = self.words();
            mailboxes.push(self.mailbox(words)?);
            if !matches!(self.peek(), Some(Kind::Special(b',' | b';'))) {
                return Err(StructuredError::Syntax);
            }
        }
    }

    /// The rest of a mailbox whose leading words are `words`.
    fn mailbox(&mut self, words: &[Token<'a>]) -> Result<Mailbox, StructuredError> {
        if self.eat(b'<') {
            let display_name = if words.is_empty() {
                None
            } else {
                Some(encoded_word::phrase(self.text, words)?)
            };
            self.route()?;
            let address = self.addr_spec()?;
            self.expect(b'>')?;
            Ok(Mailbox {
                display_name,
                address,
            })
        } else {
            self.expect(b'@')?;
            Ok(Mailbox {
                display_name: None,
                address: AddrSpec {
                    local: local_part(words)?,
                    domain: self.domain()?,
                },
            })
        }
    }

    /// An `obs-route`, which section 4.4 says to ignore.
    fn route(&mut self) -> Result<(), StructuredError> {
        if !matches!(self.peek(), Some(Kind::Special(b'@' | b','))) {
            return Ok(());
        }
        while self.eat(b',') {}
        self.expect(b'@')?;
        self.domain()?;
        while self.eat(b',') {
            if self.eat(b'@') {
                self.domain()?;
            }
        }
        self.expect(b':')
    }

    pub(crate) fn addr_spec(&mut self) -> Result<AddrSpec, StructuredError> {
        let words = self.words();
        self.expect(b'@')?;
        Ok(AddrSpec {
            local: local_part(words)?,
            domain: self.domain()?,
        })
    }

    fn domain(&mut self) -> Result<String, StructuredError> {
        match self.peek() {
            Some(Kind::Literal(literal)) => {
                self.at += 1;
                Ok(literal.clone())
            }
            Some(Kind::Atom(first)) => {
                self.at += 1;
                let mut domain = String::from(*first);
                while self.peek() == Some(&Kind::Dot) {
                    self.at += 1;
                    let Some(Kind::Atom(next)) = self.peek() else {
                        return Err(StructuredError::Syntax);
                    };
                    self.at += 1;
                    domain.push('.');
                    domain.push_str(next);
                }
                Ok(domain)
            }
            _ => Err(StructuredError::Syntax),
        }
    }
}

/// `word *("." word)`.
fn local_part(words: &[Token<'_>]) -> Result<String, StructuredError> {
    if words.len() % 2 == 0 {
        return Err(StructuredError::Syntax);
    }
    let mut out = String::new();
    for (i, token) in words.iter().enumerate() {
        match (&token.kind, i % 2) {
            (Kind::Atom(atom), 0) => out.push_str(atom),
            (Kind::Quoted(content), 0) => out.push_str(content),
            (Kind::Dot, 1) => out.push('.'),
            _ => return Err(StructuredError::Syntax),
        }
    }
    Ok(out)
}
