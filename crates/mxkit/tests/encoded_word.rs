//! Encoded words.

use mxkit::message::charset::Charset;
use mxkit::message::encoded_word::{
    EncodeError, Problem, Text, decode_comment, decode_phrase, decode_unstructured, encode,
    parse_word,
};
use mxkit::message::header::{Limits, Text as FieldText, parse, write_field};
use mxkit::message::structured::StructuredError;

fn clean(value: &str) -> String {
    let Text { text, problems } = decode_unstructured(value.as_bytes());
    assert_eq!(problems, [], "{value}");
    text
}

#[test]
fn rfc_2047_examples() {
    // Section 8, the Subject field.
    assert_eq!(
        clean("=?ISO-8859-1?B?SWYgeW91IGNhbiByZWFkIHRoaXMgeW8=?="),
        "If you can read this yo"
    );
    assert_eq!(clean("=?US-ASCII?Q?Keith_Moore?="), "Keith Moore");
    assert_eq!(
        clean("=?ISO-8859-1?Q?Keld_J=F8rn_Simonsen?="),
        "Keld J\u{f8}rn Simonsen"
    );
    assert_eq!(clean("=?ISO-8859-1?Q?a?= b"), "a b");
    assert_eq!(clean("=?ISO-8859-1?Q?a?= =?ISO-8859-1?Q?b?="), "ab");
    assert_eq!(clean("=?ISO-8859-1?Q?a?=  \t =?iso-8859-1?q?b?="), "ab");
    assert_eq!(clean("=?ISO-8859-1?Q?a_b?="), "a b");
    assert_eq!(clean("=?ISO-8859-1?Q?a?= =?UTF-8?Q?_b?="), "a b");
    // RFC 2231 section 5.
    assert_eq!(clean("=?US-ASCII*EN?Q?Keith_Moore?="), "Keith Moore");
    let word = parse_word(b"=?US-ASCII*EN?Q?Keith_Moore?=")
        .unwrap()
        .unwrap();
    assert_eq!(word.language.as_deref(), Some("EN"));
}

#[test]
fn a_word_needs_white_space_around_it() {
    for value in [
        "a=?utf-8?q?x?=",
        "=?utf-8?q?x?=b",
        "(=?utf-8?q?x?=)",
        "=?utf-8?q?a b?=",
        "=??=",
        "=?a.b?q?x?=",
    ] {
        assert_eq!(clean(value), value);
    }
}

#[test]
fn what_cannot_be_decoded_stays_and_is_reported() {
    for (value, problem) in [
        (
            "=?ISO-8859-2?B?dSB1bmRl?=",
            Problem::UnknownCharset("ISO-8859-2".into()),
        ),
        ("=?utf-8?x?abc?=", Problem::UnknownEncoding),
        ("=?utf-8?q?=4?=", Problem::Malformed),
        ("=?utf-8?q?=ZZ?=", Problem::Malformed),
        ("=?utf-8?b?ab-d?=", Problem::Malformed),
        ("=?utf-8?b?YQ?=", Problem::Malformed),
        ("=?utf-8?q?=C3?=", Problem::Malformed),
        ("=?us-ascii?q?=E9?=", Problem::Malformed),
        ("=?utf-8?q??=", Problem::Malformed),
        ("=?utf-8?q?a=0D=0ABcc:_x?=", Problem::ControlCharacter),
        ("=?utf-8?q?=00?=", Problem::ControlCharacter),
    ] {
        let decoded = decode_unstructured(value.as_bytes());
        assert_eq!(decoded.text, value);
        assert_eq!(decoded.problems, [problem], "{value}");
    }
    let long = format!("=?utf-8?q?{}?=", "a".repeat(64));
    assert_eq!(
        decode_unstructured(long.as_bytes()).problems,
        [Problem::Overlong]
    );
    let mixed = decode_unstructured(b"=?utf-8?q?a?= =?koi8-r?q?b?= =?utf-8?q?c?= \xff");
    assert_eq!(mixed.text, "a =?koi8-r?q?b?= c \u{fffd}");
    assert_eq!(mixed.problems.len(), 2);
}

#[test]
fn plain_text_is_not_encoded() {
    let text = "Re: hello, world (really)?";
    assert_eq!(encode(text, Charset::Utf8).unwrap(), text);
}

#[test]
fn encodes_and_decodes_back() {
    for (text, charset) in [
        ("Gr\u{fc}\u{df}e aus K\u{f6}ln".to_string(), Charset::Utf8),
        (
            "\u{65e5}\u{672c}\u{8a9e}\u{1f600}".repeat(20),
            Charset::Utf8,
        ),
        ("a =?utf-8?q?looks_like?= one".into(), Charset::UsAscii),
        ("x".repeat(200), Charset::UsAscii),
        ("caf\u{e9} au lait, = ? _ \t ".repeat(8), Charset::Latin1),
    ] {
        let encoded = encode(&text, charset).unwrap();
        assert!(encoded.is_ascii());
        assert!(encoded.split(' ').all(|w| w.len() <= 75), "{encoded}");

        let mut field = Vec::new();
        write_field(&mut field, "Subject", &encoded, FieldText::Ascii).unwrap();
        // RFC 2047 section 2: a line holding encoded words is at most 76 characters.
        assert!(field.split(|&b| b == b'\n').all(|line| line.len() <= 77));
        field.extend_from_slice(b"\r\n");
        let (header, _) = parse(&field, &Limits::default()).unwrap();
        let decoded = decode_unstructured(&header.fields()[0].value());
        assert_eq!(decoded.problems, [], "{encoded}");
        assert_eq!(decoded.text, text);
    }
}

#[test]
fn encoding_refuses_controls_and_unrepresentable_text() {
    for text in ["a\r\nb", "a\nb", "a\0b", "\u{85}"] {
        assert_eq!(
            encode(text, Charset::Utf8),
            Err(EncodeError::ControlCharacter),
            "{text:?}"
        );
    }
    assert_eq!(
        encode("\u{e9}", Charset::UsAscii),
        Err(EncodeError::Unrepresentable)
    );
    assert_eq!(
        encode("\u{20ac}", Charset::Latin1),
        Err(EncodeError::Unrepresentable)
    );
}

#[test]
fn only_the_three_charsets_are_known() {
    assert_eq!(Charset::from_name("utf-8"), Some(Charset::Utf8));
    assert_eq!(Charset::from_name("Us-Ascii"), Some(Charset::UsAscii));
    assert_eq!(Charset::from_name("iso-8859-1"), Some(Charset::Latin1));
    for name in ["utf8", "latin1", "windows-1252", "ascii", ""] {
        assert_eq!(Charset::from_name(name), None, "{name}");
    }
    assert_eq!(Charset::UsAscii.decode(b"\x80"), None);
    assert_eq!(Charset::Utf8.decode(b"\xc0\xaf"), None);
    assert_eq!(Charset::Latin1.decode(b"\xe9").as_deref(), Some("\u{e9}"));
}

#[test]
fn encoded_words_in_phrases_and_comments() {
    // The examples of RFC 2047 section 8.
    let phrase = |body: &str| decode_phrase(body.as_bytes()).expect(body).text;
    assert_eq!(phrase("=?US-ASCII?Q?Keith_Moore?="), "Keith Moore");
    assert_eq!(
        phrase("=?ISO-8859-1?Q?Andr=E9?= Pirard"),
        "Andr\u{e9} Pirard"
    );
    let comment = |inside: &str| decode_comment(inside.as_bytes()).text;
    for (inside, shown) in [
        ("=?ISO-8859-1?Q?a?=", "a"),
        ("=?ISO-8859-1?Q?a?= b", "a b"),
        ("=?ISO-8859-1?Q?a?= =?ISO-8859-1?Q?b?=", "ab"),
        ("=?ISO-8859-1?Q?a?=  \t  =?ISO-8859-1?Q?b?=", "ab"),
        ("=?ISO-8859-1?Q?a_b?=", "a b"),
        ("=?ISO-8859-1?Q?a?= =?ISO-8859-1?Q?_b?=", "a b"),
        ("plain (=?utf-8?q?in?=) =?utf-8?q?out?=", "plain (in) out"),
        ("a \\( b \\\\ c", "a ( b \\ c"),
    ] {
        assert_eq!(comment(inside), shown, "{inside:?}");
    }
    // Erratum 504: no backslash in a word in a comment, so this one is ordinary text.
    let escaped = decode_comment(b"=?utf-8?q?a\\)?=");
    assert_eq!(escaped.text, "=?utf-8?q?a)?=");
    assert_eq!(escaped.problems, [Problem::Malformed]);

    // A phrase keeps its quoted strings and periods; comments and runs of space become one space.
    assert_eq!(phrase("John  Q.(x)Public"), "John Q. Public");
    assert_eq!(
        phrase("\"=?utf-8?q?no?=\"  =?utf-8?q?yes?="),
        "=?utf-8?q?no?= yes"
    );
    assert_eq!(phrase("(a) =?utf-8?q?b?= (c)"), "b");
    let control = decode_phrase(b"=?utf-8?q?a=1B?=").unwrap();
    assert_eq!(control.text, "=?utf-8?q?a=1B?=");
    assert_eq!(control.problems, [Problem::ControlCharacter]);
    for bad in ["", ".a", "a <b@c>", "a, b", "a\r\nb"] {
        assert!(decode_phrase(bad.as_bytes()).is_err(), "{bad:?}");
    }
    assert_eq!(
        decode_phrase(&vec![b'a'; 64 * 1024 + 1]),
        Err(StructuredError::TooLong { limit: 64 * 1024 })
    );
}
