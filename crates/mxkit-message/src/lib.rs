//! Internet message format and MIME: header fields, parameters, encoded words, multipart and transfer encodings.
//!
//! Everything here is sans-I/O: the caller moves octets. The input is assumed hostile, so lines, sections, field
//! counts, parameters, parts and nesting depth are all bounded, a bare CR or LF in a header section is an error,
//! and nothing that a caller asks to write may hold CR, LF or NUL.
//!
//! * [`header`]: reading a header section (octets preserved) and writing fields with folding.
//! * [`mime`]: `Content-Type` and `Content-Disposition`, with parameter continuations and charsets.
//! * [`transfer`]: `Content-Transfer-Encoding`, quoted-printable and base64.
//! * [`encoded_word`]: the `=?charset?encoding?text?=` form in header text.
//! * [`builder`]: a whole message and its envelope from text, HTML, attachments and addresses.
//! * [`multipart`]: splitting a multipart body and walking an entity tree.
//! * [`address`]: mailbox and address lists, groups included, and writing one mailbox.
//! * [`date`]: date and time values, read and written.
//! * [`id`]: message identifiers.
//! * [`occurrence`]: how often each field may occur.
//! * [`structured`]: the error and limits the structured field parsers share.
//! * [`charset`]: the three charsets this crate decodes itself; anything else is reported, not guessed.
//!
//! ```
//! use mxkit_message::multipart::{Entity, EntityLimits};
//!
//! let message = b"Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\r\nhello\r\n--b--\r\n";
//! let entity = Entity::parse(message, &EntityLimits::default()).unwrap();
//! assert_eq!(entity.parts[0].body, b"hello");
//! assert_eq!(entity.parts[0].content_type.essence(), "text/plain");
//! ```

#![no_std]

extern crate alloc;

pub mod address;
pub mod builder;
pub mod charset;
pub mod date;
pub mod encoded_word;
pub mod header;
pub mod id;
pub mod mime;
pub mod multipart;
pub mod occurrence;
pub mod structured;
pub mod transfer;
