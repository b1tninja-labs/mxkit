//! Building a whole message (RFC 5322 with MIME) and the envelope that sends it.
//!
//! A [`Draft`] holds the addresses, the subject, a plain text body, an HTML body, attachments, the parts the
//! HTML refers to by `Content-ID`, the identifiers of the messages replied to and any further header fields.
//! [`Draft::build`] writes the message and returns it with an [`Envelope`]: the sender and every recipient, `Bcc`
//! included, for the transport to use. There is no `Bcc` field in the message.
//!
//! This crate has no clock and no random source: the date, the message identifier and the boundary seed come from
//! the caller.
//!
//! # What is written
//!
//! * `text` and `html` together are a `multipart/alternative`, plain text first. Inline parts wrap the HTML in a
//!   `multipart/related`. Attachments wrap the whole in a `multipart/mixed`. A single part stands alone.
//! * Lines end with CRLF. In `text` and `html` a lone LF is a line break too and is written as CRLF; a CR on its
//!   own and NUL are refused.
//! * A text body is `7bit` when it is printable US-ASCII in lines of at most 78 characters with no white space
//!   at their ends, and otherwise the shorter of quoted-printable and base64. Attachments and inline parts are
//!   base64. The message is therefore US-ASCII, apart from header fields holding a non-ASCII address.
//! * A message of a single text part ends with CRLF, which is added when the text does not end with a line break.
//! * Non-ASCII names and subjects become encoded words (RFC 2047), non-ASCII file names extended parameters
//!   (RFC 2231).
//!
//! # Replies
//!
//! [`Thread::reply_to`] derives `In-Reply-To` and `References` from the header of the message being answered
//! (RFC 5322 section 3.6.4):
//!
//! ```
//! # use mxkit::message::address::AddrSpec;
//! # use mxkit::message::builder::{Contact, Draft, Thread};
//! # use mxkit::message::date::DateTime;
//! use mxkit::message::header::{Limits, parse};
//!
//! let parent = b"Message-ID: <2@example.net>\r\nReferences: <1@example.org>\r\n\r\n";
//! let (header, _) = parse(parent, &Limits::default()).unwrap();
//! let thread = Thread::reply_to(&header);
//! assert_eq!(thread.in_reply_to, ["2@example.net"]);
//! assert_eq!(thread.references, ["1@example.org", "2@example.net"]);
//!
//! # let from = Contact::new(None, AddrSpec::new("ada", "example.org").unwrap());
//! # let date = DateTime::from_unix_seconds(1_798_448_400, 0).unwrap();
//! let mut draft = Draft::new(from, date, "3@example.org", 1);
//! # draft.to.push(Contact::new(None, AddrSpec::new("bob", "example.net").unwrap()));
//! draft.set_thread(&thread);
//! # draft.build().unwrap();
//! ```
//!
//! # Further header fields
//!
//! [`Draft::extra_fields`] takes fields such as `List-Unsubscribe` (RFC 2369 section 3.2). A value is written as
//! given, folded at its white space, so it has to be US-ASCII already: encode other text first, as the syntax of
//! that field allows. Refused are CR, LF, NUL and other controls, a name that is not a field name, a stretch that
//! cannot be folded within 998 octets, and every name this module writes itself, `Bcc` and all of `Content-*`
//! included.
//!
//! # Sending
//!
//! The [`Envelope`] is plain data: give its sender and recipients to the transport with the message as the
//! content. The transport does the dot-stuffing. When [`Envelope::smtputf8`] is set, the server has to offer
//! `SMTPUTF8`.
//!
//! ```
//! use mxkit::message::address::AddrSpec;
//! use mxkit::message::builder::{Attachment, Contact, Draft};
//! use mxkit::message::date::DateTime;
//!
//! let from = Contact::new(Some("Ada"), AddrSpec::new("ada", "example.org").unwrap());
//! let date = DateTime::from_unix_seconds(1_798_448_400, 0).unwrap();
//! // The identifier and the seed come from the caller's own entropy.
//! let mut draft = Draft::new(from, date, "20261228.a1b2c3@example.org", 0x5eed);
//! draft.to.push(Contact::new(None, AddrSpec::new("bob", "example.net").unwrap()));
//! draft.bcc.push(Contact::new(None, AddrSpec::new("eve", "example.net").unwrap()));
//! draft.subject = "Grüße";
//! draft.text = Some("See the attachment.\n");
//! draft.attachments.push(Attachment {
//!     name: "notes.txt",
//!     media_type: "text/plain",
//!     data: b"notes",
//! });
//!
//! let built = draft.build().unwrap();
//! assert_eq!(built.envelope.recipients.len(), 2);
//! assert!(!built.message.windows(3).any(|w| w == b"eve"));
//! ```

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use crate::message::address::{AddrSpec, MailboxError, write_mailbox};
use crate::message::charset::Charset;
use crate::message::date::DateTime;
use crate::message::encoded_word;
use crate::message::header::{self, Header, write_field};
use crate::message::id::{MessageId, parse_message_id, parse_message_ids};
use crate::message::mime::{self, compose_content_type, compose_disposition};
use crate::message::multipart;
use crate::message::structured::{self, ListLimits};
use crate::message::transfer::{QpMode, encode_base64, encode_quoted_printable};

/// Most addresses in `To`, `Cc`, `Bcc` and `Reply-To` together.
pub const MAX_CONTACTS: usize = 1000;
/// Most attachments and inline parts together.
pub const MAX_PARTS: usize = 256;
/// Most octets of text, HTML, attachment and inline data together, before encoding.
pub const MAX_CONTENT: usize = 64 * 1024 * 1024;
/// Longest subject, in octets.
pub const MAX_SUBJECT: usize = 4096;
/// Longest file name of an attachment or inline part, in octets.
pub const MAX_FILE_NAME: usize = 1024;
/// Longest message identifier or content identifier, without angle brackets, in octets.
pub const MAX_ID: usize = 250;
/// Longest identifier in [`Draft::in_reply_to`] or [`Draft::references`], in octets: what still fits on a line of
/// 998 with its brackets. These identifiers were made by others, so [`MAX_ID`] does not apply.
pub const MAX_REFERENCE_ID: usize = 995;
/// Most identifiers in each of `In-Reply-To` and `References`.
pub const MAX_REFERENCES: usize = 100;
/// Most [`Draft::extra_fields`].
pub const MAX_EXTRA_FIELDS: usize = 100;
/// Most octets of the names and values of the extra fields together.
pub const MAX_EXTRA_OCTETS: usize = 64 * 1024;

/// The names this module writes, or must never write (`Bcc`). `Content-*` is refused besides.
const RESERVED: [&str; 12] = [
    "Date",
    "From",
    "Sender",
    "Reply-To",
    "To",
    "Cc",
    "Bcc",
    "Subject",
    "Message-ID",
    "In-Reply-To",
    "References",
    "MIME-Version",
];

/// The longest line a text body may have and still be written as it is.
const MAX_PLAIN_LINE: usize = 78;

/// A person to name in a field: an address, with a display name or without.
#[derive(Clone)]
pub struct Contact<'a> {
    /// The name shown with the address, as text: nothing in it is syntax.
    pub name: Option<&'a str>,
    /// The address.
    pub address: AddrSpec,
}

impl<'a> Contact<'a> {
    /// A contact from its two parts.
    #[must_use]
    pub fn new(name: Option<&'a str>, address: AddrSpec) -> Self {
        Self { name, address }
    }
}

impl fmt::Debug for Contact<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Contact").finish_non_exhaustive()
    }
}

/// A file sent with the message.
#[derive(Clone, Copy)]
pub struct Attachment<'a> {
    /// The file name offered to the reader.
    pub name: &'a str,
    /// `type/subtype`, without parameters. `multipart` and `message` types are refused, because their bodies may
    /// not be base64 (RFC 2045 section 6.4): send a message as `application/octet-stream`.
    pub media_type: &'a str,
    /// The content.
    pub data: &'a [u8],
}

impl fmt::Debug for Attachment<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attachment")
            .field("length", &self.data.len())
            .finish_non_exhaustive()
    }
}

/// A part the HTML body shows, such as an image, referred to as `cid:` and its identifier (RFC 2392).
#[derive(Clone, Copy)]
pub struct Inline<'a> {
    /// `left@right`, without angle brackets: two dot-atoms in US-ASCII, unique in the world (RFC 2045 section
    /// 7). Characters a URL may not hold, `%` among them, have to be percent-encoded in the `cid:` URL.
    pub content_id: &'a str,
    /// `type/subtype`, as for [`Attachment::media_type`].
    pub media_type: &'a str,
    /// A file name, if the part should have one.
    pub name: Option<&'a str>,
    /// The content.
    pub data: &'a [u8],
}

impl fmt::Debug for Inline<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inline")
            .field("length", &self.data.len())
            .finish_non_exhaustive()
    }
}

/// A header field chosen by the caller. See [`Draft::extra_fields`]. `Debug` shows neither part.
#[derive(Clone, Copy)]
pub struct ExtraField<'a> {
    /// The field name, without the colon: printable US-ASCII with no space or colon (RFC 5322 section 3.6.8).
    pub name: &'a str,
    /// The field body, without the space after the colon and without folding: US-ASCII, spaces and tabs.
    pub value: &'a str,
}

impl fmt::Debug for ExtraField<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExtraField").finish_non_exhaustive()
    }
}

/// What `In-Reply-To` and `References` of a reply hold, without angle brackets. `Debug` shows counts only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Thread {
    /// The identifier of the message replied to.
    pub in_reply_to: Vec<String>,
    /// The identifiers of the conversation, oldest first.
    pub references: Vec<String>,
}

impl fmt::Debug for Thread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Thread")
            .field("in_reply_to", &self.in_reply_to.len())
            .field("references", &self.references.len())
            .finish()
    }
}

impl Thread {
    /// Derive both fields for a reply to the message with this header, as RFC 5322 section 3.6.4 says:
    /// `In-Reply-To` is its `Message-ID`; `References` is its `References`, or with none its `In-Reply-To` if that
    /// holds exactly one identifier, followed by its `Message-ID`.
    ///
    /// The header is someone else's, so nothing in it makes this fail. A field that occurs twice or cannot be
    /// parsed counts for nothing, and an identifier the builder would refuse (not US-ASCII, a quoted left side,
    /// longer than [`MAX_REFERENCE_ID`]) is left out. A conversation too long for one field keeps its first
    /// identifier and the newest ones. A field larger than a header section may be by default
    /// ([`header::Limits::max_section`]) counts for nothing.
    #[must_use]
    pub fn reply_to(parent: &Header) -> Self {
        let id = match parent.get_unique("Message-ID") {
            Ok(Some(field)) => parse_message_id(&field.value(), &ListLimits::default())
                .ok()
                .and_then(|id| usable(&id)),
            _ => None,
        };
        let mut references: Vec<String> = match parent.get_unique("References") {
            Ok(Some(field)) => identifiers(&field.value())
                .iter()
                .filter_map(usable)
                .collect(),
            Ok(None) => match parent.get_unique("In-Reply-To") {
                Ok(Some(field)) => match identifiers(&field.value()).as_slice() {
                    [only] => usable(only).into_iter().collect(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            },
            Err(_) => Vec::new(),
        };
        references.extend(id.clone());
        // Each identifier costs its brackets and a space besides.
        let mut octets: usize = references.iter().map(|r| r.len() + 3).sum();
        let mut dropped = 0;
        while references.len() - dropped > MAX_REFERENCES
            || octets > ListLimits::default().max_octets
        {
            octets -= references[1 + dropped].len() + 3;
            dropped += 1;
        }
        if dropped > 0 {
            references.drain(1..=dropped);
        }
        Self {
            in_reply_to: id.into_iter().collect(),
            references,
        }
    }
}

/// The identifiers of an `In-Reply-To` or `References` body, none if it cannot be parsed.
fn identifiers(body: &[u8]) -> Vec<MessageId> {
    let mut limits = ListLimits::default();
    // More than one field written here may hold, so a long conversation is shortened afterwards rather than
    // dropped: the bound is what a header section may hold by default.
    limits.max_octets = header::Limits::default().max_section;
    limits.max_entries = limits.max_octets;
    parse_message_ids(body, &limits).unwrap_or_default()
}

/// The identifier as this module writes it, if it does.
fn usable(id: &MessageId) -> Option<String> {
    let text = id.to_string();
    check_reference(&text).map(|()| text)
}

/// A message to be built. Fill in the public fields after [`Draft::new`]. `Debug` shows counts only.
#[derive(Clone)]
pub struct Draft<'a> {
    /// The author, also the envelope sender unless there is a [`sender`](Self::sender).
    pub from: Contact<'a>,
    /// The `Sender`: who transmits the message when that is not the author (RFC 5322 section 3.6.2). It becomes
    /// the envelope sender. One with the address of `from` is not written, as that section asks.
    pub sender: Option<Contact<'a>>,
    /// `To`.
    pub to: Vec<Contact<'a>>,
    /// `Cc`.
    pub cc: Vec<Contact<'a>>,
    /// Recipients who are in the envelope and in no header field.
    pub bcc: Vec<Contact<'a>>,
    /// `Reply-To`. These are not recipients.
    pub reply_to: Vec<Contact<'a>>,
    /// The subject, as text. Empty writes no `Subject` field.
    pub subject: &'a str,
    /// The plain text body.
    pub text: Option<&'a str>,
    /// The HTML body.
    pub html: Option<&'a str>,
    /// Attached files, in order.
    pub attachments: Vec<Attachment<'a>>,
    /// Parts the HTML refers to. They need an HTML body.
    pub inline: Vec<Inline<'a>>,
    /// The `Date` field.
    pub date: DateTime,
    /// The `Message-ID`, `left@right` without angle brackets, two dot-atoms in US-ASCII. The caller makes it
    /// unique (RFC 5322 section 3.6.4).
    pub message_id: &'a str,
    /// `In-Reply-To`: identifiers of the messages replied to, `left@right` without angle brackets. `left` is a
    /// dot-atom, `right` a dot-atom or a literal in brackets, US-ASCII. Empty writes no field.
    pub in_reply_to: Vec<&'a str>,
    /// `References`, oldest first, in the same form. Empty writes no field.
    pub references: Vec<&'a str>,
    /// Further header fields, written in order after those of the message. A name may be given more than once.
    pub extra_fields: Vec<ExtraField<'a>>,
    /// Goes into the multipart boundaries. Any number will do: the boundaries hold `=_`, which no body written
    /// here holds at the start of a line, whatever the seed. A random one keeps messages from looking alike.
    pub boundary_seed: u64,
}

impl<'a> Draft<'a> {
    /// A draft with no recipient, subject, body or attachment yet.
    #[must_use]
    pub fn new(from: Contact<'a>, date: DateTime, message_id: &'a str, boundary_seed: u64) -> Self {
        Self {
            from,
            sender: None,
            to: Vec::new(),
            cc: Vec::new(),
            bcc: Vec::new(),
            reply_to: Vec::new(),
            subject: "",
            text: None,
            html: None,
            attachments: Vec::new(),
            inline: Vec::new(),
            date,
            message_id,
            in_reply_to: Vec::new(),
            references: Vec::new(),
            extra_fields: Vec::new(),
            boundary_seed,
        }
    }

    /// Put both lists of a [`Thread`] into [`in_reply_to`](Self::in_reply_to) and
    /// [`references`](Self::references), replacing what they held.
    pub fn set_thread(&mut self, thread: &'a Thread) {
        self.in_reply_to = thread.in_reply_to.iter().map(String::as_str).collect();
        self.references = thread.references.iter().map(String::as_str).collect();
    }

    /// Write the message and its envelope. With neither `text` nor `html` the body is an empty text.
    ///
    /// # Errors
    ///
    /// [`BuildError`]. Nothing is removed or replaced to make a value fit.
    pub fn build(&self) -> Result<Built, BuildError> {
        self.check_sizes()?;
        let envelope = self.envelope()?;
        let text = if header_is_ascii(self) {
            header::Text::Ascii
        } else {
            header::Text::Utf8
        };

        let mut message = Vec::new();
        let mut field = |name: &str, value: &str| write_field(&mut message, name, value, text);
        field("Date", &self.date.to_string())?;
        field("From", &mailboxes(core::slice::from_ref(&self.from))?)?;
        if let Some(sender) = &self.sender {
            // Checked even when it is not written.
            let value = mailboxes(core::slice::from_ref(sender))?;
            if self.transmitter().is_some() {
                field("Sender", &value)?;
            }
        }
        for (name, list) in [
            ("Reply-To", &self.reply_to),
            ("To", &self.to),
            ("Cc", &self.cc),
        ] {
            if !list.is_empty() {
                field(name, &mailboxes(list)?)?;
            }
        }
        // Bcc is checked like the others and written nowhere.
        for contact in &self.bcc {
            write_mailbox(contact.name, &contact.address)?;
        }
        if !self.subject.is_empty() {
            let subject = encoded_word::encode(self.subject, Charset::Utf8)
                .map_err(|_| BuildError::Subject)?;
            field("Subject", &subject)?;
        }
        check_id(self.message_id).ok_or(BuildError::MessageId)?;
        field("Message-ID", &format!("<{}>", self.message_id))?;
        for (name, ids) in [
            ("In-Reply-To", &self.in_reply_to),
            ("References", &self.references),
        ] {
            if !ids.is_empty() {
                field(name, &id_list(ids)?)?;
            }
        }
        for extra in &self.extra_fields {
            if is_reserved(extra.name) {
                return Err(BuildError::ReservedFieldName);
            }
            // US-ASCII whatever the rest of the header holds.
            write_field(&mut message, extra.name, extra.value, header::Text::Ascii)?;
        }
        write_field(&mut message, "MIME-Version", "1.0", text)?;

        let body = self.body()?;
        message.extend_from_slice(&body.header);
        message.extend_from_slice(b"\r\n");
        message.extend_from_slice(&body.body);
        if !message.ends_with(b"\r\n") {
            message.extend_from_slice(b"\r\n");
        }
        Ok(Built { message, envelope })
    }

    fn check_sizes(&self) -> Result<(), BuildError> {
        let contacts = [&self.to, &self.cc, &self.bcc, &self.reply_to]
            .iter()
            .fold(0usize, |n, list| n.saturating_add(list.len()));
        if contacts > MAX_CONTACTS {
            return Err(BuildError::TooManyContacts {
                limit: MAX_CONTACTS,
            });
        }
        if self.attachments.len().saturating_add(self.inline.len()) > MAX_PARTS {
            return Err(BuildError::TooManyParts { limit: MAX_PARTS });
        }
        if self.subject.len() > MAX_SUBJECT {
            return Err(BuildError::Subject);
        }
        if self.in_reply_to.len() > MAX_REFERENCES || self.references.len() > MAX_REFERENCES {
            return Err(BuildError::TooManyReferences {
                limit: MAX_REFERENCES,
            });
        }
        if self.extra_fields.len() > MAX_EXTRA_FIELDS {
            return Err(BuildError::TooManyExtraFields {
                limit: MAX_EXTRA_FIELDS,
            });
        }
        let extra = self
            .extra_fields
            .iter()
            .flat_map(|e| [e.name.len(), e.value.len()])
            .fold(0usize, usize::saturating_add);
        if extra > MAX_EXTRA_OCTETS {
            return Err(BuildError::ExtraFieldsTooLarge {
                limit: MAX_EXTRA_OCTETS,
            });
        }
        let content = [self.text, self.html]
            .iter()
            .flatten()
            .map(|t| t.len())
            .chain(self.attachments.iter().map(|a| a.data.len()))
            .chain(self.inline.iter().map(|i| i.data.len()))
            .fold(0usize, usize::saturating_add);
        if content > MAX_CONTENT {
            return Err(BuildError::TooLarge { limit: MAX_CONTENT });
        }
        if !self.inline.is_empty() && self.html.is_none() {
            return Err(BuildError::InlineWithoutHtml);
        }
        Ok(())
    }

    fn envelope(&self) -> Result<Envelope, BuildError> {
        let mut recipients: Vec<AddrSpec> = Vec::new();
        for contact in self.to.iter().chain(&self.cc).chain(&self.bcc) {
            let address = &contact.address;
            // The local part is case sensitive, the domain is not.
            let listed = recipients.iter().any(|r| {
                r.local_part() == address.local_part()
                    && r.domain().eq_ignore_ascii_case(address.domain())
            });
            if !listed {
                recipients.push(address.clone());
            }
        }
        if recipients.is_empty() {
            return Err(BuildError::NoRecipients);
        }
        let sender = self.transmitter().unwrap_or(&self.from).address.clone();
        let smtputf8 =
            !is_ascii(&sender) || !recipients.iter().all(is_ascii) || !header_is_ascii(self);
        Ok(Envelope {
            sender,
            recipients,
            smtputf8,
        })
    }

    /// The `sender`, when it is someone other than the author.
    fn transmitter(&self) -> Option<&Contact<'a>> {
        self.sender.as_ref().filter(|s| {
            s.address.local_part() != self.from.address.local_part()
                || !s
                    .address
                    .domain()
                    .eq_ignore_ascii_case(self.from.address.domain())
        })
    }

    /// The body as one entity: its own header fields and content.
    fn body(&self) -> Result<Part, BuildError> {
        let plain = self.text.map(|t| text_part("text/plain", t)).transpose()?;
        let html = match self.html {
            None => None,
            Some(html) => {
                let html = text_part("text/html", html)?;
                Some(if self.inline.is_empty() {
                    html
                } else {
                    let mut parts = alloc::vec![html];
                    let mut seen: Vec<&str> = Vec::with_capacity(self.inline.len());
                    for inline in &self.inline {
                        if seen.contains(&inline.content_id) {
                            return Err(BuildError::DuplicateContentId);
                        }
                        seen.push(inline.content_id);
                        parts.push(inline_part(inline)?);
                    }
                    self.multipart("related", 'r', &[("type", "text/html")], &parts)?
                })
            }
        };
        let content = match (plain, html) {
            (Some(plain), Some(html)) => self.multipart("alternative", 'a', &[], &[plain, html])?,
            (Some(part), None) | (None, Some(part)) => part,
            (None, None) => text_part("text/plain", "")?,
        };
        if self.attachments.is_empty() {
            return Ok(content);
        }
        // With no body given, the attachments are all there is.
        let mut parts = Vec::with_capacity(self.attachments.len() + 1);
        if self.text.is_some() || self.html.is_some() {
            parts.push(content);
        }
        for attachment in &self.attachments {
            parts.push(file_part(
                attachment.media_type,
                "attachment",
                Some(attachment.name),
                None,
                attachment.data,
            )?);
        }
        self.multipart("mixed", 'm', &[], &parts)
    }

    fn multipart(
        &self,
        sub: &str,
        tag: char,
        parameters: &[(&str, &str)],
        parts: &[Part],
    ) -> Result<Part, BuildError> {
        // `=_` cannot occur in quoted-printable or base64, and a `7bit` body that holds `--=_` is not written as
        // `7bit`. The tag keeps the levels apart.
        let boundary = format!("=_{tag}_{:016x}", self.boundary_seed);
        let joined: Vec<Vec<u8>> = parts.iter().map(Part::entity).collect();
        let slices: Vec<&[u8]> = joined.iter().map(Vec::as_slice).collect();
        let body = multipart::compose(&slices, &boundary).map_err(|_| BuildError::Boundary)?;

        let mut all = alloc::vec![("boundary", boundary.as_str())];
        all.extend_from_slice(parameters);
        let mut header = Vec::new();
        let content_type = compose_content_type(&format!("multipart/{sub}"), &all)?;
        write_field(
            &mut header,
            "Content-Type",
            &content_type,
            header::Text::Ascii,
        )?;
        Ok(Part { header, body })
    }
}

impl fmt::Debug for Draft<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Draft")
            .field("to", &self.to.len())
            .field("cc", &self.cc.len())
            .field("bcc", &self.bcc.len())
            .field("attachments", &self.attachments.len())
            .field("inline", &self.inline.len())
            .field("references", &self.references.len())
            .field("extra_fields", &self.extra_fields.len())
            .finish_non_exhaustive()
    }
}

/// What a transport needs besides the message. `Debug` shows no address.
#[derive(Clone, PartialEq, Eq)]
pub struct Envelope {
    /// The reverse path: the address of `Sender`, or without one of `From`. Change it to have bounces go
    /// elsewhere.
    pub sender: AddrSpec,
    /// Everyone of `To`, `Cc` and `Bcc`, in that order, each address once.
    pub recipients: Vec<AddrSpec>,
    /// An address is not US-ASCII, so the transport needs `SMTPUTF8` (RFC 6531).
    pub smtputf8: bool,
}

impl fmt::Debug for Envelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Envelope")
            .field("recipients", &self.recipients.len())
            .field("smtputf8", &self.smtputf8)
            .finish_non_exhaustive()
    }
}

/// A built message. `Debug` shows its length only.
#[derive(Clone, PartialEq, Eq)]
pub struct Built {
    /// The message: header section, empty line and body, every line ending with CRLF. Not dot-stuffed.
    pub message: Vec<u8>,
    /// Who it is from and for.
    pub envelope: Envelope,
}

impl fmt::Debug for Built {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Built")
            .field("length", &self.message.len())
            .field("envelope", &self.envelope)
            .finish()
    }
}

/// Why a message was not built. No variant carries any of the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuildError {
    /// `To`, `Cc` and `Bcc` are all empty.
    NoRecipients,
    /// More addresses than [`MAX_CONTACTS`].
    TooManyContacts {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// One address field would be longer than the readers of this crate accept by default.
    AddressListTooLong {
        /// The limit that was exceeded, in octets.
        limit: usize,
    },
    /// More attachments and inline parts than [`MAX_PARTS`].
    TooManyParts {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// More content than [`MAX_CONTENT`].
    TooLarge {
        /// The limit that was exceeded, in octets.
        limit: usize,
    },
    /// A display name or address cannot be written.
    Mailbox(MailboxError),
    /// The subject holds CR, LF, NUL or another control character, or is longer than [`MAX_SUBJECT`].
    Subject,
    /// The message identifier is not `left@right` as [`Draft::message_id`] says.
    MessageId,
    /// An identifier of `In-Reply-To` or `References` is not as [`Draft::in_reply_to`] says.
    Reference,
    /// More identifiers in one of those fields than [`MAX_REFERENCES`].
    TooManyReferences {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// One of those fields would be longer than the readers of this crate accept by default.
    ReferencesTooLong {
        /// The limit that was exceeded, in octets.
        limit: usize,
    },
    /// An extra field has a name this module writes itself, `Bcc` or `Content-*`.
    ReservedFieldName,
    /// More extra fields than [`MAX_EXTRA_FIELDS`].
    TooManyExtraFields {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// The extra fields are larger than [`MAX_EXTRA_OCTETS`].
    ExtraFieldsTooLarge {
        /// The limit that was exceeded, in octets.
        limit: usize,
    },
    /// A content identifier is not `left@right` as [`Inline::content_id`] says.
    ContentId,
    /// Two inline parts have one content identifier.
    DuplicateContentId,
    /// A media type is not `type/subtype`, or is a `multipart` or `message` type.
    MediaType,
    /// A file name is empty, longer than [`MAX_FILE_NAME`] or holds a control character.
    FileName,
    /// The text or HTML body holds NUL, or a CR that no LF follows.
    Body,
    /// There are inline parts and no HTML body to show them.
    InlineWithoutHtml,
    /// A header field could not be written. For an extra field: a name that is no field name, a control
    /// character or non-ASCII text in the value, or a stretch too long to fold.
    Field(header::WriteError),
    /// A MIME field could not be written.
    Parameter(mime::WriteError),
    /// A part holds a boundary. The bodies written here cannot; it is reported rather than assumed.
    Boundary,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRecipients => f.write_str("a message needs a recipient"),
            Self::TooManyContacts { limit } => write!(f, "more than {limit} addresses"),
            Self::AddressListTooLong { limit } => {
                write!(f, "address field longer than {limit} octets")
            }
            Self::TooManyParts { limit } => write!(f, "more than {limit} parts"),
            Self::TooLarge { limit } => write!(f, "content larger than {limit} octets"),
            Self::Mailbox(e) => e.fmt(f),
            Self::Subject => f.write_str("subject has a control character or is too long"),
            Self::MessageId => f.write_str("invalid message identifier"),
            Self::Reference => f.write_str("invalid identifier of a referenced message"),
            Self::TooManyReferences { limit } => write!(f, "more than {limit} references"),
            Self::ReferencesTooLong { limit } => {
                write!(f, "reference field longer than {limit} octets")
            }
            Self::ReservedFieldName => f.write_str("extra field with a reserved name"),
            Self::TooManyExtraFields { limit } => write!(f, "more than {limit} extra fields"),
            Self::ExtraFieldsTooLarge { limit } => {
                write!(f, "extra fields larger than {limit} octets")
            }
            Self::ContentId => f.write_str("invalid content identifier"),
            Self::DuplicateContentId => f.write_str("content identifier given twice"),
            Self::MediaType => f.write_str("invalid media type for a part"),
            Self::FileName => f.write_str("invalid file name"),
            Self::Body => f.write_str("text body holds NUL or a bare CR"),
            Self::InlineWithoutHtml => f.write_str("inline parts need an HTML body"),
            Self::Field(e) => e.fmt(f),
            Self::Parameter(e) => e.fmt(f),
            Self::Boundary => f.write_str("a part holds the multipart boundary"),
        }
    }
}

impl core::error::Error for BuildError {}

impl From<MailboxError> for BuildError {
    fn from(e: MailboxError) -> Self {
        Self::Mailbox(e)
    }
}

impl From<header::WriteError> for BuildError {
    fn from(e: header::WriteError) -> Self {
        Self::Field(e)
    }
}

impl From<mime::WriteError> for BuildError {
    fn from(e: mime::WriteError) -> Self {
        Self::Parameter(e)
    }
}

/// An entity being put together: header fields, and the body they describe.
struct Part {
    header: Vec<u8>,
    body: Vec<u8>,
}

impl Part {
    fn entity(&self) -> Vec<u8> {
        [&self.header[..], b"\r\n", &self.body].concat()
    }
}

fn is_ascii(address: &AddrSpec) -> bool {
    address.local_part().is_ascii() && address.domain().is_ascii()
}

/// Whether every address written into a header field is US-ASCII; the names are encoded whatever they hold.
fn header_is_ascii(draft: &Draft<'_>) -> bool {
    core::iter::once(&draft.from)
        .chain(draft.transmitter())
        .chain(&draft.reply_to)
        .chain(&draft.to)
        .chain(&draft.cc)
        .all(|c| is_ascii(&c.address))
}

fn mailboxes(list: &[Contact<'_>]) -> Result<String, BuildError> {
    let limit = ListLimits::default().max_octets;
    let mut out = String::new();
    for contact in list {
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(&write_mailbox(contact.name, &contact.address)?);
        if out.len() > limit {
            return Err(BuildError::AddressListTooLong { limit });
        }
    }
    Ok(out)
}

/// `left@right`, both dot-atoms in US-ASCII: the `msg-id` of RFC 5322 section 3.6.4 without its obsolete forms
/// and without a literal on the right.
fn check_id(id: &str) -> Option<()> {
    let (left, right) = id.split_once('@')?;
    let ok = id.len() <= MAX_ID
        && id.is_ascii()
        && structured::is_dot_atom(left)
        && structured::is_dot_atom(right);
    ok.then_some(())
}

/// An identifier of a referenced message: the `msg-id` of RFC 5322 section 3.6.4 without its obsolete forms.
fn check_reference(id: &str) -> Option<()> {
    let (left, right) = id.split_once('@')?;
    // `no-fold-literal`: `dtext` is printable US-ASCII without brackets and backslash.
    let literal = right
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .is_some_and(|d| {
            d.bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'[' | b']' | b'\\'))
        });
    let ok = id.len() <= MAX_REFERENCE_ID
        && structured::is_dot_atom(left)
        && left.is_ascii()
        && (literal || (right.is_ascii() && structured::is_dot_atom(right)));
    ok.then_some(())
}

/// `<a> <b>`, which folds between identifiers.
fn id_list(ids: &[&str]) -> Result<String, BuildError> {
    let limit = ListLimits::default().max_octets;
    let mut out = String::new();
    for id in ids {
        check_reference(id).ok_or(BuildError::Reference)?;
        if !out.is_empty() {
            out.push(' ');
        }
        out.push('<');
        out.push_str(id);
        out.push('>');
        if out.len() > limit {
            return Err(BuildError::ReferencesTooLong { limit });
        }
    }
    Ok(out)
}

fn is_reserved(name: &str) -> bool {
    let content = name
        .get(..8)
        .is_some_and(|start| start.eq_ignore_ascii_case("Content-"));
    content || RESERVED.iter().any(|r| r.eq_ignore_ascii_case(name))
}

/// CRLF for every line break. A CR on its own and NUL are refused.
fn canonical(text: &str) -> Result<Vec<u8>, BuildError> {
    let octets = text.as_bytes();
    let mut out = Vec::with_capacity(octets.len());
    for (i, &b) in octets.iter().enumerate() {
        match b {
            0 => return Err(BuildError::Body),
            b'\r' if octets.get(i + 1) != Some(&b'\n') => return Err(BuildError::Body),
            b'\n' if !out.ends_with(b"\r") => out.extend_from_slice(b"\r\n"),
            _ => out.push(b),
        }
    }
    Ok(out)
}

/// Whether canonical text can go as it is, and hold nothing that reads as a boundary of this module.
fn fits_seven_bit(text: &[u8]) -> bool {
    text.split(|&b| b == b'\n').all(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        line.len() <= MAX_PLAIN_LINE
            && line
                .iter()
                .all(|&b| b == b'\t' || (b' '..=b'~').contains(&b))
            && !matches!(line.last(), Some(b' ' | b'\t'))
            && !line.starts_with(b"--=_")
    })
}

fn text_part(media_type: &str, text: &str) -> Result<Part, BuildError> {
    let text = canonical(text)?;
    let charset = if text.is_ascii() { "us-ascii" } else { "utf-8" };
    let (encoding, body) = if fits_seven_bit(&text) {
        ("7bit", text)
    } else {
        let quoted = encode_quoted_printable(&text, QpMode::Text);
        let base64 = encode_base64(&text);
        if quoted.len() <= base64.len() {
            ("quoted-printable", quoted)
        } else {
            ("base64", base64)
        }
    };
    let mut header = Vec::new();
    let content_type = compose_content_type(media_type, &[("charset", charset)])?;
    write_field(
        &mut header,
        "Content-Type",
        &content_type,
        header::Text::Ascii,
    )?;
    write_field(
        &mut header,
        "Content-Transfer-Encoding",
        encoding,
        header::Text::Ascii,
    )?;
    Ok(Part { header, body })
}

fn inline_part(inline: &Inline<'_>) -> Result<Part, BuildError> {
    check_id(inline.content_id).ok_or(BuildError::ContentId)?;
    file_part(
        inline.media_type,
        "inline",
        inline.name,
        Some(inline.content_id),
        inline.data,
    )
}

/// An attachment or inline part, in base64.
fn file_part(
    media_type: &str,
    disposition: &str,
    name: Option<&str>,
    content_id: Option<&str>,
    data: &[u8],
) -> Result<Part, BuildError> {
    let main = media_type.split('/').next().unwrap_or_default();
    if main.eq_ignore_ascii_case("multipart") || main.eq_ignore_ascii_case("message") {
        return Err(BuildError::MediaType);
    }
    let content_type = compose_content_type(media_type, &[]).map_err(|_| BuildError::MediaType)?;
    let parameters: Vec<(&str, &str)> = match name {
        None => Vec::new(),
        Some(name) if name.is_empty() || name.len() > MAX_FILE_NAME => {
            return Err(BuildError::FileName);
        }
        Some(name) => alloc::vec![("filename", name)],
    };
    let disposition =
        compose_disposition(disposition, &parameters).map_err(|_| BuildError::FileName)?;

    let mut header = Vec::new();
    let ascii = header::Text::Ascii;
    write_field(&mut header, "Content-Type", &content_type, ascii)?;
    write_field(&mut header, "Content-Transfer-Encoding", "base64", ascii)?;
    write_field(&mut header, "Content-Disposition", &disposition, ascii)?;
    if let Some(id) = content_id {
        write_field(&mut header, "Content-ID", &format!("<{id}>"), ascii)?;
    }
    Ok(Part {
        header,
        body: encode_base64(data),
    })
}
