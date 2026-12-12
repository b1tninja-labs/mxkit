//! Reading header sections.

use mailkit_core::LineError;
use mailkit_message::header::{HeaderError, HeaderReader, Limits, parse};

/// The example of RFC 5322 section 2.2.3 and a body.
const FOLDED: &[u8] =
    b"Subject: This\r\n is a test\r\nTo :\ta@example.org \r\n\r\nbody\nwith a bare LF";

#[test]
fn unfolds_and_preserves_octets() {
    let (header, body) = parse(FOLDED, &Limits::default()).unwrap();
    let [subject, to] = header.fields() else {
        panic!("two fields")
    };
    assert_eq!(subject.name(), "Subject");
    assert_eq!(subject.unfolded(), b" This is a test");
    assert_eq!(subject.value(), b"This is a test");
    assert_eq!(subject.raw(), b"Subject: This\r\n is a test\r\n");
    assert!(to.is("to"));
    assert_eq!(to.value(), b"a@example.org");
    assert_eq!(body, b"body\nwith a bare LF");

    let mut section: Vec<u8> = header
        .fields()
        .iter()
        .flat_map(|f| f.raw().to_vec())
        .collect();
    section.extend_from_slice(b"\r\n");
    section.extend_from_slice(body);
    assert_eq!(section, FOLDED);
}

#[test]
fn split_at_every_offset() {
    let whole = parse(FOLDED, &Limits::default()).unwrap();
    for cut in 0..=FOLDED.len() {
        let mut reader = HeaderReader::new(Limits::default());
        let mut got = None;
        for piece in [&FOLDED[..cut], &FOLDED[cut..]] {
            reader.push(piece);
            if let Some(h) = reader.poll().unwrap() {
                got = Some(h);
            }
        }
        assert_eq!(got.as_ref(), Some(&whole.0), "cut at {cut}");
    }
}

#[test]
fn one_octet_at_a_time() {
    let mut reader = HeaderReader::new(Limits::default());
    let mut header = None;
    let mut body = Vec::new();
    for &b in FOLDED {
        reader.push(&[b]);
        if let Some(h) = reader.poll().unwrap() {
            header = Some(h);
        }
        body.extend(reader.take_rest());
    }
    assert_eq!(
        header.unwrap(),
        parse(FOLDED, &Limits::default()).unwrap().0
    );
    assert_eq!(body, b"body\nwith a bare LF");
}

#[test]
fn whitespace_only_folded_line_is_not_the_end() {
    let (header, body) = parse(b"A: x\r\n \r\n y\r\n\r\nz", &Limits::default()).unwrap();
    assert_eq!(header.fields()[0].value(), b"x  y");
    assert_eq!(body, b"z");
}

#[test]
fn section_without_blank_line() {
    let (header, body) = parse(b"A: 1\r\nB: 2", &Limits::default()).unwrap();
    assert_eq!(header.fields()[1].value(), b"2");
    assert_eq!(header.fields()[1].raw(), b"B: 2");
    assert_eq!(body, b"");
    let mut reader = HeaderReader::new(Limits::default());
    reader.push(b"A: 1\r\nB: 2");
    assert_eq!(reader.poll().unwrap(), None);
}

#[test]
fn utf8_values_are_kept() {
    let input = "Subject: Gr\u{fc}\u{df}e\r\n\r\n".as_bytes();
    let (header, _) = parse(input, &Limits::default()).unwrap();
    assert_eq!(header.fields()[0].value(), "Gr\u{fc}\u{df}e".as_bytes());
}

#[test]
fn refuses_bare_cr_and_lf() {
    let limits = Limits::default();
    for (input, error) in [
        (&b"A: 1\nB: 2\r\n\r\n"[..], LineError::BareLf),
        (b"A: 1\rB: 2\r\n\r\n", LineError::BareCr),
        (b"A: 1\r\n\n", LineError::BareLf),
        (b"A: 1\r", LineError::BareCr),
        (b"A: 1\n", LineError::BareLf),
    ] {
        assert_eq!(
            parse(input, &limits),
            Err(HeaderError::Line(error)),
            "{input:?}"
        );
    }
}

#[test]
fn refuses_bad_field_lines() {
    let limits = Limits::default();
    for input in [
        &b"no colon\r\n\r\n"[..],
        b": empty name\r\n\r\n",
        b"sp ace: x\r\n\r\n",
        b"From someone Sat Jan 3 01:05:34 1996\r\n\r\n",
        "S\u{fc}bject: x\r\n\r\n".as_bytes(),
        b"A\0: x\r\n\r\n",
    ] {
        assert_eq!(
            parse(input, &limits),
            Err(HeaderError::BadFieldName),
            "{input:?}"
        );
    }
    assert_eq!(
        parse(b" folded first\r\n\r\n", &limits),
        Err(HeaderError::UnexpectedContinuation)
    );
}

#[test]
fn limits_are_enforced() {
    let limits = Limits {
        max_line: 20,
        max_section: 60,
        max_fields: 2,
    };
    let too_long = Err(HeaderError::Line(LineError::TooLong { limit: 20 }));
    // 18 octets and a CRLF fit; one more does not.
    assert!(parse(b"A: 456789012345678\r\n\r\n", &limits).is_ok());
    assert_eq!(parse(b"A: 4567890123456789\r\n\r\n", &limits), too_long);
    assert_eq!(parse(&vec![b'a'; 100_000], &limits), too_long);
    assert_eq!(
        parse(b"A: 1\r\nB: 2\r\nC: 3\r\n\r\n", &limits),
        Err(HeaderError::TooManyFields { limit: 2 })
    );
    let folded =
        b"A: 1\r\n 234567890\r\n 234567890\r\n 234567890\r\n 234567890\r\n 234567890\r\n\r\n";
    assert_eq!(
        parse(folded, &limits),
        Err(HeaderError::SectionTooLong { limit: 60 })
    );
}

#[test]
fn an_endless_section_is_stopped_while_arriving() {
    let limits = Limits {
        max_section: 1000,
        ..Limits::default()
    };
    let too_long = HeaderError::SectionTooLong { limit: 1000 };
    let mut reader = HeaderReader::new(limits);
    reader.push(b"A: 1\r\n");
    let failed = (0..10_000).find_map(|_| {
        reader.push(b" x");
        reader.poll().err()
    });
    assert_eq!(failed, Some(too_long));
    reader.push(b"\r\n\r\n");
    assert_eq!(reader.poll(), Err(too_long));
}

#[test]
fn unique_fields() {
    let (header, _) = parse(b"A: 1\r\na: 2\r\nB: 3\r\n", &Limits::default()).unwrap();
    assert!(header.get_unique("A").is_err());
    assert_eq!(header.get_unique("b").unwrap().unwrap().value(), b"3");
    assert_eq!(header.get_unique("C"), Ok(None));
    assert_eq!(header.get_all("a").count(), 2);
}
