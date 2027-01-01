//! Writing header fields.

use mxkit::message::header::{Limits, Text, WriteError, parse, write_field};

fn written(name: &str, value: &str, text: Text) -> String {
    let mut out = Vec::new();
    write_field(&mut out, name, value, text).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn short_fields_are_one_line() {
    assert_eq!(
        written("Subject", "This is a test", Text::Ascii),
        "Subject: This is a test\r\n"
    );
    assert_eq!(written("X-Empty", "", Text::Ascii), "X-Empty:\r\n");
}

#[test]
fn folds_at_white_space_and_unfolds_back() {
    for value in [
        "word ".repeat(60),
        "  leading and  double  spaces ".repeat(9),
        format!("{}\t{}", "a".repeat(70), "b".repeat(70)),
        format!("x{}", " ".repeat(200)),
        format!("{}{}y", "x".repeat(70), " ".repeat(200)),
    ] {
        let out = written("Subject", &value, Text::Ascii);
        for line in out.strip_suffix("\r\n").unwrap().split("\r\n") {
            assert!(!line.trim().is_empty(), "white space only line in {out:?}");
        }
        let input = format!("{out}\r\n");
        let (header, _) = parse(input.as_bytes(), &Limits::default()).unwrap();
        assert_eq!(header.fields().len(), 1);
        assert_eq!(
            header.fields()[0].unfolded(),
            format!(" {value}").into_bytes()
        );
    }
}

#[test]
fn lines_stay_within_78_characters() {
    let out = written("To", &"someone@example.org, ".repeat(20), Text::Ascii);
    assert!(out.split("\r\n").all(|line| line.len() <= 78), "{out}");
    // A word that does not fit after the name goes on the next line.
    let word = "w".repeat(75);
    assert_eq!(
        written("Subject", &word, Text::Ascii),
        format!("Subject:\r\n {word}\r\n")
    );
}

#[test]
fn utf8_is_counted_in_characters_for_folding() {
    let word = "\u{e9}".repeat(30);
    let value = format!("{word} {word}");
    assert_eq!(
        written("Subject", &value, Text::Utf8),
        format!("Subject: {value}\r\n")
    );
    let mut out = Vec::new();
    assert_eq!(
        write_field(&mut out, "Subject", &value, Text::Ascii),
        Err(WriteError::NonAscii)
    );
    assert_eq!(out, b"");
}

#[test]
fn refuses_injection() {
    for value in [
        "a\r\nBcc: x@example.org",
        "a\rb",
        "a\nb",
        "a\0b",
        "a\r\n b",
        "\u{7f}",
        "\u{1b}[2J",
    ] {
        for text in [Text::Ascii, Text::Utf8] {
            let mut out = b"kept".to_vec();
            assert_eq!(
                write_field(&mut out, "Subject", value, text),
                Err(WriteError::ForbiddenCharacter),
                "{value:?}"
            );
            assert_eq!(out, b"kept");
        }
    }
    for name in ["", "a b", "a:", "a\r\nb", "a\0", "\u{e9}"] {
        let mut out = Vec::new();
        assert_eq!(
            write_field(&mut out, name, "v", Text::Utf8),
            Err(WriteError::Name),
            "{name:?}"
        );
        assert_eq!(out, b"");
    }
}

#[test]
fn refuses_what_cannot_fit_998_octets() {
    // A folded line of a space and 997 octets makes 998.
    assert!(write_field(&mut Vec::new(), "A", &"x".repeat(997), Text::Ascii).is_ok());
    let mut out = Vec::new();
    for value in [
        "x".repeat(998),
        "\u{e9}".repeat(499),
        format!("y {}", "x".repeat(998)),
    ] {
        assert_eq!(
            write_field(&mut out, "A", &value, Text::Utf8),
            Err(WriteError::LineTooLong)
        );
    }
    assert_eq!(out, b"");
}

#[test]
fn a_name_that_leaves_no_room_on_its_line_is_refused() {
    let mut out = Vec::new();
    let name = "X".repeat(998);
    for value in ["", "a"] {
        assert_eq!(
            write_field(&mut out, &name, value, Text::Ascii),
            Err(WriteError::LineTooLong)
        );
    }
    assert_eq!(out, b"");
    // With the colon, 998 octets: the value folds onto the next line.
    assert!(write_field(&mut out, &name[1..], "a", Text::Ascii).is_ok());
    assert!(out.split(|&b| b == b'\n').all(|line| line.len() <= 999));
}
