//! Mailbox and address lists (RFC 5322 section 3.4), with the obsolete forms of section 4.4 and group syntax
//! wherever RFC 6854 allows it, `From` and `Sender` included.
//!
//! An address that was read holds no control character, so its text form is safe to write into a header line.
//! It is not checked against RFC 5321: a protocol crate decides what it will deliver to.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write as _};

use crate::encoded_word::{self, Text};
use crate::structured::{self, Kind, ListLimits, StructuredError, Token};

/// `local-part@domain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddrSpec {
    local: String,
    domain: String,
}

impl AddrSpec {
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
