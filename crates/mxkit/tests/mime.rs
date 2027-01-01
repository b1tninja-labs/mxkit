//! `Content-Type`, `Content-Disposition` and parameters.

use std::fmt::Write;

use mxkit::message::header::{Limits, Text as FieldText, parse, write_field};
use mxkit::message::mime::{
    ContentType, Disposition, DispositionType, MAX_PARAMETERS, MimeError, TextError, WriteError,
    compose_content_type, compose_disposition,
};

fn parameter(body: &str, name: &str) -> Vec<u8> {
    ContentType::parse(body.as_bytes())
        .unwrap()
        .parameters
        .get(name)
        .unwrap()
        .value
        .clone()
}

#[test]
fn quoted_and_commented_forms_are_the_same() {
    // RFC 2045 section 5.1.
    for body in [
        "text/plain; charset=us-ascii (Plain text)",
        "text/plain; charset=\"us-ascii\"",
        "TEXT/Plain ;CharSet=us-ascii;",
        "(a (nested \\) comment)) text / plain ; ; charset = us-ascii",
    ] {
        let parsed = ContentType::parse(body.as_bytes()).unwrap();
        assert_eq!(parsed.essence(), "text/plain", "{body}");
        assert_eq!(parsed.parameters.get("charset").unwrap().value, b"us-ascii");
    }
    assert_eq!(parameter(r#"a/b; x="q\"u;o\\ted""#, "x"), br#"q"u;o\ted"#);
}

#[test]
fn joins_continuations() {
    // RFC 2231 section 3.
    let body = "message/external-body; access-type=URL; URL*0=\"ftp://\"; \
                URL*1=\"cs.utk.edu/pub/moore/bulk-mailer/bulk-mailer.tar\"";
    assert_eq!(
        parameter(body, "url"),
        b"ftp://cs.utk.edu/pub/moore/bulk-mailer/bulk-mailer.tar"
    );
    // The order of parameters means nothing.
    assert_eq!(parameter("a/b; n*1=two; n*0=one", "n"), b"onetwo");
}

#[test]
fn decodes_extended_values() {
    // RFC 2231 section 4.
    let body = "application/x-stuff; title*=us-ascii'en-us'This%20is%20%2A%2A%2Afun%2A%2A%2A";
    let parsed = ContentType::parse(body.as_bytes()).unwrap();
    let title = parsed.parameters.get("title").unwrap();
    assert_eq!(title.text().unwrap(), "This is ***fun***");
    assert_eq!(title.charset.as_deref(), Some("us-ascii"));
    assert_eq!(title.language.as_deref(), Some("en-us"));

    // RFC 2231 section 4.1, with the semicolons of erratum 590.
    let body = "application/x-stuff; title*0*=us-ascii'en'This%20is%20even%20more%20; \
                title*1*=%2A%2A%2Afun%2A%2A%2A%20; title*2=\"isn't it!\"";
    let parsed = ContentType::parse(body.as_bytes()).unwrap();
    assert_eq!(
        parsed.parameters.get("title").unwrap().text().unwrap(),
        "This is even more ***fun*** isn't it!"
    );

    let parsed = ContentType::parse(b"a/b; n*=iso-8859-1''%e9t%E9").unwrap();
    assert_eq!(
        parsed.parameters.get("n").unwrap().text().unwrap(),
        "\u{e9}t\u{e9}"
    );
    // A character split between two sections is joined before it is converted.
    let parsed = ContentType::parse(b"a/b; n*0*=utf-8''%C3; n*1*=%A9").unwrap();
    assert_eq!(
        parsed.parameters.get("n").unwrap().text().unwrap(),
        "\u{e9}"
    );
}

#[test]
fn unknown_charsets_are_reported_not_guessed() {
    let parsed = ContentType::parse(b"a/b; n*=koi8-r''%C1; m*=utf-8''%FF").unwrap();
    let n = parsed.parameters.get("n").unwrap();
    assert_eq!(n.text(), Err(TextError::UnknownCharset("koi8-r".into())));
    assert_eq!(n.value, b"\xc1");
    assert_eq!(
        parsed.parameters.get("m").unwrap().text(),
        Err(TextError::Invalid)
    );
}

#[test]
fn refuses_broken_parameters() {
    for (body, error) in [
        ("a/b; boundary=x; Boundary=y", MimeError::DuplicateParameter),
        ("a/b; n=x; n*=utf-8''y", MimeError::DuplicateParameter),
        ("a/b; n=x; n*0=y", MimeError::DuplicateParameter),
        ("a/b; n*0=x; n*2=y", MimeError::Continuation),
        ("a/b; n*0=x; n*0=y", MimeError::Continuation),
        ("a/b; n*1=x", MimeError::Continuation),
        ("a/b; n*01=x", MimeError::Continuation),
        ("a/b; n*99999999999=x", MimeError::Continuation),
        ("a/b; n*=x", MimeError::ExtendedValue),
        ("a/b; n*=utf-8'x", MimeError::ExtendedValue),
        ("a/b; n*=utf-8''%4", MimeError::ExtendedValue),
        ("a/b; n*=utf-8''%zz", MimeError::ExtendedValue),
        ("a/b; n*=\"utf-8''x\"", MimeError::ExtendedValue),
    ] {
        assert_eq!(ContentType::parse(body.as_bytes()), Err(error), "{body}");
    }
    for body in [
        "",
        "a",
        "a/",
        "/b",
        "a b",
        "a/b c=d",
        "a/b; c",
        "a/b; c=",
        "a/b; c=d e",
        "a/b; c=\"d",
        "a/b (open",
        "a/b; c=\"\\",
        "a/b; c=d\r\ne",
        "a/b; c=\"\0\"",
        "a/b; *=x",
        "a/b; n**=x",
    ] {
        assert_eq!(
            ContentType::parse(body.as_bytes()),
            Err(MimeError::Syntax),
            "{body:?}"
        );
    }
}

#[test]
fn parameter_count_is_bounded() {
    let mut body = String::from("a/b");
    for i in 0..MAX_PARAMETERS {
        write!(body, "; p{i}=1").unwrap();
    }
    assert!(ContentType::parse(body.as_bytes()).is_ok());
    body.push_str("; last=1");
    assert_eq!(
        ContentType::parse(body.as_bytes()),
        Err(MimeError::TooManyParameters)
    );
    let deep = format!("a/b {}{}", "(".repeat(100_000), ")".repeat(100_000));
    assert!(ContentType::parse(deep.as_bytes()).is_ok());
}

#[test]
fn boundary_must_follow_the_grammar() {
    let boundary = |body: &str| {
        ContentType::parse(body.as_bytes())
            .unwrap()
            .boundary()
            .map(String::from)
    };
    assert_eq!(
        boundary("multipart/mixed; boundary=\"gc0pJq0M:08jU534c0p\""),
        Some("gc0pJq0M:08jU534c0p".into())
    );
    assert_eq!(boundary("multipart/mixed; boundary=\"ends \""), None);
    assert_eq!(boundary("multipart/mixed; boundary=\"\""), None);
    assert_eq!(boundary("multipart/mixed; boundary=\"a!b\""), None);
    let long = "x".repeat(71);
    assert_eq!(boundary(&format!("multipart/mixed; boundary={long}")), None);
    assert!(boundary(&format!("multipart/mixed; boundary={}", &long[1..])).is_some());
}

#[test]
fn content_disposition() {
    // RFC 2183 section 3, without the stray semicolon of erratum 3847.
    let parsed = Disposition::parse(
        b"attachment; filename=genome.jpeg; modification-date=\"Wed, 12 Feb 1997 16:29:51 -0500\"",
    )
    .unwrap();
    assert_eq!(parsed.kind, DispositionType::Attachment);
    assert_eq!(parsed.file_name().unwrap(), "genome.jpeg");
    assert!(parsed.parameters.get("modification-date").is_some());
    assert_eq!(
        Disposition::parse(b"Inline").unwrap().kind,
        DispositionType::Inline
    );
    assert_eq!(
        Disposition::parse(b"x-new").unwrap().kind,
        DispositionType::Other("x-new".into())
    );
}

#[test]
fn file_names_lose_their_directories() {
    let name = |value: &str| {
        Disposition::parse(format!("attachment; filename*=utf-8''{value}").as_bytes())
            .unwrap()
            .file_name()
    };
    assert_eq!(name("..%2F..%2Fetc%2Fpasswd").as_deref(), Some("passwd"));
    assert_eq!(name("C%3A%5CWindows%5Ca.dll").as_deref(), Some("a.dll"));
    for unusable in ["..", ".", "dir%2F", "a%00b", "a%0D%0Ab", "%FF"] {
        assert_eq!(name(unusable), None, "{unusable}");
    }
}

#[test]
fn writing_parameters() {
    let written = |kind: &str, parameters: &[(&str, &str)]| {
        let body = compose_disposition(kind, parameters).unwrap();
        // It folds into lines of at most 78 characters and reads back as given.
        let mut field = Vec::new();
        write_field(&mut field, "Content-Disposition", &body, FieldText::Ascii).unwrap();
        let text = String::from_utf8(field.clone()).unwrap();
        assert!(text.split("\r\n").all(|line| line.len() <= 78), "{text}");
        let (header, _) = parse(&field, &Limits::default()).unwrap();
        let read = Disposition::parse(&header.fields()[0].value()).unwrap();
        for (name, value) in parameters {
            let got = read.parameters.get(name).expect(name).text().unwrap();
            assert_eq!(got, *value, "{text}");
        }
        assert_eq!(read.parameters.iter().count(), parameters.len());
        body
    };

    assert_eq!(
        written(
            "attachment",
            &[("filename", r#"a "b" \c.txt"#), ("size", "12")]
        ),
        r#"attachment; filename="a \"b\" \\c.txt"; size="12""#
    );
    assert_eq!(
        written("inline", &[("filename", "na\u{ef}ve.txt")]),
        "inline; filename*=UTF-8''na%C3%AFve.txt"
    );
    let long = "quarterly report ".repeat(9);
    let body = written("attachment", &[("filename", &long)]);
    assert!(
        body.starts_with("attachment; filename*0*=us-ascii''quarterly%20report%20"),
        "{body}"
    );
    assert!(body.contains("; filename*1*="), "{body}");
    // Characters are not split between sections, whatever their width.
    for c in ["x", " ", "\u{e9}", "\u{20ac}", "\u{1f600}"] {
        for n in [1, 17, 61, 62, 63, 64, 65, 200] {
            let value = c.repeat(n);
            let body = written("attachment", &[("filename", &value)]);
            for piece in body.split("; ").skip(1) {
                let escapes = piece.rsplit("''").next().unwrap();
                let decoded = escapes.matches('%').count();
                assert!(c.len() == 1 || decoded % c.len() == 0, "{piece}");
            }
        }
    }
    written(
        &"x".repeat(40),
        &[(&"n".repeat(40), &"\u{1f600}".repeat(50))],
    );
    written("attachment", &[("filename", "")]);
    assert_eq!(
        compose_content_type("multipart/mixed", &[("boundary", &"b".repeat(70))]).unwrap(),
        format!("multipart/mixed; boundary=\"{}\"", "b".repeat(70))
    );
}

#[test]
fn refuses_to_write_what_is_not_a_parameter() {
    for media_type in [
        "text",
        "text/",
        "/plain",
        "te xt/plain",
        "text/plain;a=b",
        "t\r\n/p",
    ] {
        assert_eq!(
            compose_content_type(media_type, &[]),
            Err(WriteError::Type),
            "{media_type:?}"
        );
    }
    assert_eq!(compose_disposition("a b", &[]), Err(WriteError::Type));
    let one = |name: &str, value: &str| compose_content_type("a/b", &[(name, value)]);
    for name in ["", "a b", "a*", "a'", "a=", "a\r\n", &"n".repeat(41)] {
        assert_eq!(one(name, "v"), Err(WriteError::Parameter), "{name:?}");
    }
    for boundary in ["", "a\"b", "ends ", &"b".repeat(71)] {
        assert_eq!(one("boundary", boundary), Err(WriteError::Parameter));
    }
    for value in ["a\r\nBcc: x@y", "\n", "\0", "a\tb", "\u{85}"] {
        assert_eq!(
            one("n", value),
            Err(WriteError::ControlCharacter),
            "{value:?}"
        );
    }
    assert_eq!(
        compose_content_type("a/b", &[("n", "1"), ("N", "2")]),
        Err(WriteError::DuplicateParameter)
    );
    // What is written can be read: no more pieces than the reader takes.
    assert_eq!(
        one("n", &"\u{e9}".repeat(100_000)),
        Err(WriteError::TooManyParameters)
    );
    let names: Vec<String> = (0..=MAX_PARAMETERS).map(|i| format!("p{i}")).collect();
    let many: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "v")).collect();
    assert_eq!(
        compose_content_type("a/b", &many),
        Err(WriteError::TooManyParameters)
    );
    let body = compose_content_type("a/b", &many[1..]).unwrap();
    assert!(ContentType::parse(body.as_bytes()).is_ok());
}

/// Many readers decode an encoded word inside a quoted value, against RFC 2047 section 5, and would read
/// another value than the one given. Written as an extended value it cannot be taken for one.
#[test]
fn a_value_that_looks_like_an_encoded_word_is_not_quoted() {
    let value = "=?utf-8?q?evil.exe?=";
    let body = compose_disposition("attachment", &[("filename", value)]).unwrap();
    assert!(!body.contains("=?"), "{body}");
    let read = Disposition::parse(body.as_bytes()).unwrap();
    let got = read.parameters.get("filename").unwrap().text().unwrap();
    assert_eq!(got, value);
}

/// Windows takes `C:name` for a path on another drive, and drops trailing dots and spaces from a name.
#[test]
fn file_names_are_not_drives_or_disguised_directories() {
    let name = |value: &str| {
        Disposition::parse(format!("attachment; filename*=utf-8''{value}").as_bytes())
            .unwrap()
            .file_name()
    };
    assert_eq!(name("C%3Aevil.dll").as_deref(), Some("evil.dll"));
    assert_eq!(name("C%3AD%3Aevil.dll").as_deref(), Some("evil.dll"));
    assert_eq!(name("12%3A00.txt").as_deref(), Some("12:00.txt"));
    for unusable in ["C%3A", "C%3A..", "..%20", "...", "%20", ".%20."] {
        assert_eq!(name(unusable), None, "{unusable}");
    }
}
