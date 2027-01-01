//! How often each field may occur: the table of RFC 5322 section 3.6, with the resent fields of section 3.6.6
//! and the group syntax of RFC 6854.
//!
//! The check is for a message a caller is about to send, or wants to judge. It is no part of parsing: section
//! 4.5 asks a receiver to accept repeated fields.

use alloc::vec::Vec;

use crate::message::address::{Address, parse_address_list};
use crate::message::header::Header;
use crate::message::structured::ListLimits;

/// The fields that may occur once at most, and whether they must occur.
const ONCE: [(&str, bool); 11] = [
    ("Date", true),
    ("From", true),
    ("Sender", false),
    ("Reply-To", false),
    ("To", false),
    ("Cc", false),
    ("Bcc", false),
    ("Message-ID", false),
    ("In-Reply-To", false),
    ("References", false),
    ("Subject", false),
];

/// The fields of a resent block.
const RESENT: [&str; 7] = [
    "Resent-Date",
    "Resent-From",
    "Resent-Sender",
    "Resent-To",
    "Resent-Cc",
    "Resent-Bcc",
    "Resent-Message-ID",
];

/// One way a header section breaks the limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Occurrence {
    /// A field that must be there is not.
    Missing(&'static str),
    /// A field that may occur once occurs more often.
    Repeated {
        /// The field.
        name: &'static str,
        /// How many times it occurs.
        count: usize,
    },
    /// `From` names more than one mailbox and there is no `Sender`.
    SenderRequired,
}

/// Every limit `header` breaks; empty when it breaks none.
///
/// Resent fields may repeat, one of each per resending. Since blocks cannot be told apart reliably, all that is
/// checked for them is that a message with any has a `Resent-Date` and a `Resent-From`. A `From` that cannot be
/// parsed is not reported here.
#[must_use]
pub fn check_occurrences(header: &Header) -> Vec<Occurrence> {
    let mut found = Vec::new();
    for (name, required) in ONCE {
        let count = header.get_all(name).count();
        if count == 0 && required {
            found.push(Occurrence::Missing(name));
        } else if count > 1 {
            found.push(Occurrence::Repeated { name, count });
        }
    }
    if header
        .fields()
        .iter()
        .any(|f| RESENT.iter().any(|r| f.is(r)))
    {
        for name in ["Resent-Date", "Resent-From"] {
            if header.get_all(name).next().is_none() {
                found.push(Occurrence::Missing(name));
            }
        }
    }
    let several = header.get_all("From").any(|field| {
        parse_address_list(&field.value(), &ListLimits::default()).is_ok_and(|list| {
            list.iter()
                .map(Address::mailboxes)
                .map(<[_]>::len)
                .sum::<usize>()
                > 1
        })
    });
    if several && header.get_all("Sender").next().is_none() {
        found.push(Occurrence::SenderRequired);
    }
    found
}
