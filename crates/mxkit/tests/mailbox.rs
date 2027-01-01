//! Writing a display name and a mailbox so that a reader finds exactly the one address given.

use mxkit::message::address::{
    AddrSpec, Address, MAX_ADDRESS, MAX_DISPLAY_NAME, MailboxError, parse_address_list,
    write_mailbox, write_phrase,
};
use mxkit::message::encoded_word::decode_phrase;
use mxkit::message::header::{Limits, Text, parse, write_field};
use mxkit::message::structured::ListLimits;

/// What a generated name is put together from: everything a phrase gives a meaning to, and what only looks so.
const PIECES: &[&str] = &[
    "a",
    "Ada",
    " ",
    "  ",
    "\t",
    "\"",
    "\\",
    "\\\"",
    "(",
    ")",
    "<",
    ">",
    "[",
    "]",
    ":",
    ";",
    "@",
    ",",
    ".",
    "a@evil.example",
    "x <a@evil.example>, ",
    "\" <a@evil.example>, \"",
    "=",
    "?",
    "=?",
    "?=",
    "=?utf-8?q?=3Ca=40evil=2Eexample=3E=2C?=",
    "=?utf-8?B?PGFAZXZpbC5leGFtcGxlPiw=?=",
    "_",
    "=2C",
    "\u{e9}",
    "\u{430}",
    "\u{5d0}",
    "\u{ff0c}",
    "\u{ff1c}",
    "\u{200f}",
    "\u{a0}",
    "\u{3000}",
    "\u{1f600}",
    "\u{feff}",
    "wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww",
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }
}

fn names() -> impl Iterator<Item = String> {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let generated = (0..4000).map(move |i| {
        let pieces = 1 + rng.below(if i % 20 == 0 { 60 } else { 8 });
        (0..pieces)
            .map(|_| PIECES[rng.below(PIECES.len())])
            .collect::<String>()
    });
    PIECES
        .iter()
        .map(ToString::to_string)
        .chain((0x20..0x7f).map(|b: u8| format!("a{}b", char::from(b))))
        .chain([
            "w".repeat(MAX_DISPLAY_NAME),
            "\u{e9}".repeat(MAX_DISPLAY_NAME / 2),
            "\\".repeat(MAX_DISPLAY_NAME),
            "a ".repeat(MAX_DISPLAY_NAME / 2),
            " ".repeat(300),
        ])
        .chain(generated)
}

fn addresses() -> Vec<AddrSpec> {
    [
        ("ada", "example.org"),
        ("a b,<c@d>;\"\\", "example.org"),
        ("", "example.org"),
        ("first.last+tag", "[192.0.2.1]"),
        ("a", "[IPv6:2001:db8::1]"),
    ]
    .into_iter()
    .map(|(local, domain)| AddrSpec::new(local, domain).unwrap())
    .collect()
}

/// The body holds the one mailbox, with this name.
fn check(body: &[u8], name: &str, address: &AddrSpec) {
    let list = parse_address_list(body, &ListLimits::default()).unwrap();
    assert_eq!(list.len(), 1, "{name:?}");
    let Address::Mailbox(mailbox) = &list[0] else {
        panic!("{name:?} made a group");
    };
    assert_eq!(&mailbox.address, address, "{name:?}");
    match &mailbox.display_name {
        None => assert_eq!(name, ""),
        Some(text) => {
            assert_eq!(text.text, name);
            assert_eq!(text.problems, [], "{name:?}");
        }
    }
}

#[test]
fn any_name_reads_back_as_one_mailbox() {
    let addresses = addresses();
    for (i, name) in names().enumerate() {
        let address = &addresses[i % addresses.len()];
        let body = write_mailbox(Some(&name), address).unwrap();
        assert!(body.is_ascii() && !body.contains(['\r', '\n', '\0']));
        check(body.as_bytes(), &name, address);

        // And after folding into a header field and unfolding again.
        let mut field = Vec::new();
        write_field(&mut field, "From", &body, Text::Ascii).unwrap();
        field.extend_from_slice(b"\r\n");
        let (header, _) = parse(&field, &Limits::default()).unwrap();
        assert_eq!(header.fields().len(), 1, "{name:?}");
        check(&header.fields()[0].value(), &name, address);

        // A list of two stays a list of two.
        let two = format!("{body}, {body}");
        let list = parse_address_list(two.as_bytes(), &ListLimits::default()).unwrap();
        assert_eq!(list.len(), 2, "{name:?}");
    }
}

/// A reader that does not know encoded words, or decodes too early, must still find no syntax in the phrase.
#[test]
fn a_phrase_shows_no_specials_outside_quotes() {
    for name in names() {
        let phrase = write_phrase(&name).unwrap();
        if let Some(inner) = phrase.strip_prefix('"') {
            let inner = inner.strip_suffix('"').unwrap();
            let mut octets = inner.bytes();
            while let Some(b) = octets.next() {
                assert_ne!(b, b'"', "{name:?}");
                if b == b'\\' {
                    assert!(matches!(octets.next(), Some(b'"' | b'\\')), "{name:?}");
                }
            }
            assert!(!inner.contains("=?"), "{name:?}");
        } else {
            assert!(
                !phrase.contains([
                    '(', ')', '<', '>', '[', ']', ':', ';', '@', '\\', ',', '.', '"'
                ]),
                "{name:?} gave {phrase:?}"
            );
        }
        let decoded = decode_phrase(phrase.as_bytes());
        if !name.is_empty() {
            assert_eq!(decoded.unwrap().text, name);
        }
    }
}

#[test]
fn the_form_follows_the_name() {
    assert_eq!(write_phrase("Ada Lovelace").unwrap(), "Ada Lovelace");
    assert_eq!(write_phrase("J. Doe").unwrap(), "\"J. Doe\"");
    assert_eq!(write_phrase("Ada  L").unwrap(), "\"Ada  L\"");
    assert_eq!(write_phrase("").unwrap(), "\"\"");
    assert_eq!(write_phrase("Ren\u{e9}").unwrap(), "=?UTF-8?B?UmVuw6k=?=");
    // Some readers decode inside quotes, so what looks like a word is encoded, not quoted.
    let encoded = write_phrase("=?utf-8?q?x?=").unwrap();
    assert!(
        encoded.starts_with("=?UTF-8?") && !encoded.contains('"'),
        "{encoded}"
    );
    let address = AddrSpec::new("ada", "example.org").unwrap();
    assert_eq!(write_mailbox(None, &address).unwrap(), "ada@example.org");
    assert_eq!(
        write_mailbox(Some(""), &address).unwrap(),
        "ada@example.org"
    );
}

#[test]
fn encoded_names_keep_to_the_line_and_word_lengths() {
    let address = AddrSpec::new("ada", "example.org").unwrap();
    for name in ["\u{e9} ".repeat(200), "x".repeat(2000)] {
        let body = write_mailbox(Some(&name), &address).unwrap();
        assert!(
            body.split(' ')
                .filter(|w| w.starts_with("=?"))
                .all(|w| w.len() <= 75)
        );
        let mut field = Vec::new();
        write_field(&mut field, "Resent-Reply-To", &body, Text::Ascii).unwrap();
        let field = String::from_utf8(field).unwrap();
        assert!(field.split("\r\n").all(|line| line.len() <= 76), "{field}");
    }
}

#[test]
fn controls_and_reordering_characters_are_refused() {
    let address = AddrSpec::new("ada", "example.org").unwrap();
    let forbidden = (0..0x20)
        .filter(|&c| c != 9)
        .chain(0x7f..0xa0)
        .chain(0x2028..=0x202e)
        .chain(0x2066..=0x2069);
    for code in forbidden {
        let c = char::from_u32(code).unwrap();
        let name = format!("a{c}b");
        assert_eq!(
            write_mailbox(Some(&name), &address),
            Err(MailboxError::ForbiddenCharacter),
            "U+{code:04X}"
        );
        assert_eq!(
            AddrSpec::new(&name, "example.org"),
            Err(MailboxError::ForbiddenCharacter),
            "U+{code:04X}"
        );
        assert_eq!(
            AddrSpec::new("a", &name),
            Err(MailboxError::ForbiddenCharacter),
            "U+{code:04X}"
        );
    }
    for name in ["a\r\nBcc: x@evil.example", "a\0"] {
        assert_eq!(write_phrase(name), Err(MailboxError::ForbiddenCharacter));
    }
}

#[test]
fn over_long_input_is_refused() {
    assert_eq!(
        write_phrase(&"a".repeat(MAX_DISPLAY_NAME + 1)),
        Err(MailboxError::TooLong {
            limit: MAX_DISPLAY_NAME
        })
    );
    assert_eq!(
        AddrSpec::new(&"a".repeat(MAX_ADDRESS), "example.org"),
        Err(MailboxError::TooLong { limit: MAX_ADDRESS })
    );
    // The longest address still makes a line, quoted or not.
    for local in ["\\".repeat(MAX_ADDRESS - 1), "a".repeat(MAX_ADDRESS - 1)] {
        let address = AddrSpec::new(&local, "d").unwrap();
        let body = write_mailbox(Some("Ada"), &address).unwrap();
        let mut field = Vec::new();
        write_field(&mut field, "From", &body, Text::Ascii).unwrap();
    }
}

#[test]
fn an_address_that_readers_could_split_is_not_written() {
    for (local, domain) in [
        ("a", ""),
        ("a", "example.org>, <b@evil.example"),
        ("a", "example..org"),
        ("a", "exa mple.org"),
        ("a", "[]"),
        ("a", "[x>,<b@evil.example]"),
        ("a", "=?utf-8?q?x?="),
        ("=?utf-8?q?x?=", "example.org"),
    ] {
        assert_eq!(
            AddrSpec::new(local, domain),
            Err(MailboxError::Address),
            "{local:?} {domain:?}"
        );
    }
    // The reader accepts such a literal; the writer does not pass it on.
    let list = parse_address_list(b"<a@[x>,<b]>", &ListLimits::default()).unwrap();
    let address = &list[0].mailboxes()[0].address;
    assert_eq!(write_mailbox(None, address), Err(MailboxError::Address));
}
