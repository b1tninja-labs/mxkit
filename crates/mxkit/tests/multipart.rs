//! Multipart splitting and the entity tree.

use mxkit::message::header::{Text, write_field};
use mxkit::message::mime::compose_content_type;
use mxkit::message::multipart::{
    ComposeError, DEPTH_CEILING, Entity, EntityLimits, MultipartError, compose, split,
};

/// The example of RFC 2046 section 5.1.1, shortened.
const SIMPLE: &[u8] = b"From: Nathaniel Borenstein <nsb@bellcore.com>\r\n\
To: Ned Freed <ned@innosoft.com>\r\n\
Subject: Sample message\r\n\
MIME-Version: 1.0\r\n\
Content-type: multipart/mixed; boundary=\"simple boundary\"\r\n\
\r\n\
This is the preamble.\r\n\
\r\n\
--simple boundary\r\n\
\r\n\
This is implicitly typed plain US-ASCII text.\r\n\
It does NOT end with a linebreak.\r\n\
--simple boundary\r\n\
Content-type: text/plain; charset=us-ascii\r\n\
\r\n\
This is explicitly typed plain US-ASCII text.\r\n\
It DOES end with a linebreak.\r\n\
\r\n\
--simple boundary--\r\n\
\r\n\
This is the epilogue.\r\n";

#[test]
fn rfc_2046_simple_example() {
    let message = Entity::parse(SIMPLE, &EntityLimits::default()).unwrap();
    assert!(message.closed);
    let [first, second] = &message.parts[..] else {
        panic!("two parts")
    };
    assert_eq!(first.header.fields().len(), 0);
    assert_eq!(first.content_type.essence(), "text/plain");
    assert_eq!(
        first.body,
        b"This is implicitly typed plain US-ASCII text.\r\nIt does NOT end with a linebreak."
    );
    assert!(second.body.ends_with(b"linebreak.\r\n"));
    let split = split(message.body, "simple boundary", 10).unwrap();
    assert_eq!(split.preamble, b"This is the preamble.\r\n");
    assert_eq!(split.epilogue, b"\r\nThis is the epilogue.\r\n");
}

#[test]
fn delimiter_forms() {
    let parts = |body: &'static [u8]| split(body, "b", 10).map(|m| (m.parts, m.closed));
    assert_eq!(
        parts(b"--b \t\r\nx\r\n--b-- \t"),
        Ok((vec![&b"x"[..]], true))
    );
    assert_eq!(
        parts(b"--b\r\n--b\r\n\r\n--b--"),
        Ok((vec![&b""[..], b""], true))
    );
    assert_eq!(parts(b"--b--"), Ok((vec![], true)));
    // Truncated.
    assert_eq!(
        parts(b"--b\r\nx\r\n--b\r\ny\r\n"),
        Ok((vec![&b"x"[..], b"y\r\n"], false))
    );
    assert_eq!(parts(b"--b"), Ok((vec![], false)));
    // In the middle of a line it is content.
    assert_eq!(
        parts(b"--b\r\na --b\r\n--b--"),
        Ok((vec![&b"a --b"[..]], true))
    );
}

#[test]
fn ambiguous_delimiters_are_refused() {
    for body in [
        &b"--b\r\nx\r\n--bogus\r\n--b--"[..],
        b"--b\r\nx\r\n--b-inner\r\n--b--",
        b"--b\r\nx\r\n--b--x\r\n",
        b"--b\r\nx\n--b--\r\n",
        b"--b\r\nx\r--b--\r\n",
        b"--b\nx\r\n--b--\r\n",
        b"--b\rx\r\n--b--\r\n",
    ] {
        assert_eq!(
            split(body, "b", 10),
            Err(MultipartError::AmbiguousDelimiter),
            "{body:?}"
        );
    }
}

#[test]
fn split_refuses_bad_boundaries_and_counts() {
    assert_eq!(split(b"text", "b", 10), Err(MultipartError::NoDelimiter));
    assert_eq!(split(b"", "b", 10), Err(MultipartError::NoDelimiter));
    let long = "x".repeat(71);
    for boundary in ["", "a ", "a\r\nb", &long] {
        assert_eq!(
            split(b"--\r\n", boundary, 10),
            Err(MultipartError::Boundary)
        );
    }
    let body = "--b\r\n\r\n".repeat(4) + "--b--";
    assert_eq!(split(body.as_bytes(), "b", 4).unwrap().parts.len(), 4);
    assert_eq!(
        split(body.as_bytes(), "b", 3),
        Err(MultipartError::TooManyParts { limit: 3 })
    );
}

/// `depth` multiparts, one inside the other, around one leaf.
fn nested(depth: usize) -> Vec<u8> {
    let mut message = b"\r\nleaf".to_vec();
    for i in (0..depth).rev() {
        let mut outer = format!("Content-Type: multipart/mixed; boundary=b{i}.\r\n\r\n--b{i}.\r\n")
            .into_bytes();
        outer.extend_from_slice(&message);
        outer.extend_from_slice(format!("\r\n--b{i}.--").as_bytes());
        message = outer;
    }
    message
}

#[test]
fn depth_is_bounded() {
    let limits = EntityLimits {
        max_depth: 3,
        ..EntityLimits::default()
    };
    let message = nested(3);
    let entity = Entity::parse(&message, &limits).unwrap();
    assert_eq!(entity.parts[0].parts[0].parts[0].body, b"leaf");
    assert_eq!(
        Entity::parse(&nested(4), &limits),
        Err(MultipartError::TooDeep { limit: 3 })
    );
    let generous = EntityLimits {
        max_depth: usize::MAX,
        ..EntityLimits::default()
    };
    assert_eq!(
        Entity::parse(&nested(200), &generous),
        Err(MultipartError::TooDeep {
            limit: DEPTH_CEILING
        })
    );
}

#[test]
fn part_count_is_bounded_over_the_whole_tree() {
    let limits = EntityLimits {
        max_parts: 3,
        ..EntityLimits::default()
    };
    assert!(Entity::parse(&nested(3), &limits).is_ok());
    assert_eq!(
        Entity::parse(&nested(4), &limits),
        Err(MultipartError::TooManyParts { limit: 3 })
    );
}

fn entity_error(message: &str) -> MultipartError {
    Entity::parse(message.as_bytes(), &EntityLimits::default()).unwrap_err()
}

#[test]
fn refuses_what_two_readers_would_read_differently() {
    let body = "\r\n\r\n--b\r\n\r\nx\r\n--b--";
    let multi = "Content-Type: multipart/mixed; boundary=b";
    assert_eq!(
        entity_error(&format!("{multi}\r\nContent-Type: text/plain{body}")),
        MultipartError::DuplicateField
    );
    assert_eq!(
        entity_error(&format!(
            "{multi}\r\nContent-Transfer-Encoding: base64{body}"
        )),
        MultipartError::EncodedMultipart
    );
    assert_eq!(
        entity_error(&format!("Content-Type: multipart/mixed{body}")),
        MultipartError::Boundary
    );
    assert_eq!(
        entity_error(
            "Content-Transfer-Encoding: 7bit\r\ncontent-transfer-encoding: base64\r\n\r\n"
        ),
        MultipartError::DuplicateField
    );
}

#[test]
fn defaults() {
    let limits = EntityLimits::default();
    let invalid = Entity::parse(b"Content-Type: text\r\n\r\nx", &limits).unwrap();
    assert!(invalid.content_type_invalid);
    assert_eq!(invalid.content_type.essence(), "text/plain");

    let digest = Entity::parse(
        b"Content-Type: multipart/digest; boundary=b\r\n\r\n--b\r\n\r\nSubject: x\r\n--b--",
        &limits,
    )
    .unwrap();
    assert_eq!(digest.parts[0].content_type.essence(), "message/rfc822");

    // An unknown encoding makes even a multipart opaque.
    let opaque = Entity::parse(
        b"Content-Type: multipart/mixed; boundary=b\r\nContent-Transfer-Encoding: x-z\r\n\r\n?",
        &limits,
    )
    .unwrap();
    assert_eq!(opaque.parts.len(), 0);
    assert!(opaque.decoded_body().is_err());
}

#[test]
fn part_bodies_decode() {
    let message = b"Content-Type: multipart/mixed; boundary=\"=_x\"\r\n\r\n--=_x\r\n\
Content-Transfer-Encoding: base64\r\n\r\naGVsbG8=\r\n--=_x\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\r\ncaf=C3=A9\r\n--=_x--\r\n";
    let entity = Entity::parse(message, &EntityLimits::default()).unwrap();
    assert_eq!(entity.parts[0].decoded_body().unwrap().data, b"hello");
    assert_eq!(
        entity.parts[1].decoded_body().unwrap().data,
        "caf\u{e9}".as_bytes()
    );
}

#[test]
fn composing_multiparts() {
    let parts: [&[u8]; 4] = [
        b"\r\nhello",
        b"Content-Type: text/html\r\n\r\n<p>\r\n",
        b"",
        b"\r\nsays --b in mid-line\r\n -- b\r\n--\r",
    ];
    let body = compose(&parts, "b").unwrap();
    assert!(body.starts_with(b"--b\r\n\r\nhello\r\n--b\r\n"));
    assert!(body.ends_with(b"\r\n--b--\r\n"));
    let back = split(&body, "b", 4).unwrap();
    assert!(back.closed);
    assert_eq!(back.parts, parts);
    assert!(back.preamble.is_empty() && back.epilogue.is_empty());

    for held in [&b"--b"[..], b"--bx", b"\r\n\r\n--b--", b"x\n--b", b"x\r--b"] {
        assert_eq!(
            compose(&[b"\r\nok", held], "b"),
            Err(ComposeError::BoundaryInPart { part: 1 }),
            "{held:?}"
        );
    }
    for boundary in ["", "a\r\nb", "ends ", &"b".repeat(71)] {
        assert_eq!(compose(&parts, boundary), Err(ComposeError::Boundary));
    }
    assert_eq!(compose(&[], "b"), Err(ComposeError::NoParts));

    // A composed message is read as the tree it was made from.
    let content_type = compose_content_type("multipart/mixed", &[("boundary", "b")]).unwrap();
    let mut message = Vec::new();
    write_field(&mut message, "Content-Type", &content_type, Text::Ascii).unwrap();
    message.extend_from_slice(b"\r\n");
    message.extend_from_slice(&compose(&parts[..2], "b").unwrap());
    let entity = Entity::parse(&message, &EntityLimits::default()).unwrap();
    assert_eq!(entity.parts.len(), 2);
    assert_eq!(entity.parts[1].content_type.essence(), "text/html");
}

/// A message in a message, `depth` times over.
fn wrapped(kind: &str, depth: usize) -> Vec<u8> {
    let mut message = format!("Content-Type: message/{kind}\r\n\r\n").repeat(depth);
    message.push_str("Subject: inner\r\n\r\ntext");
    message.into_bytes()
}

#[test]
fn encapsulated_messages() {
    let limits = EntityLimits::default();
    for kind in ["rfc822", "global"] {
        let octets = wrapped(kind, 1);
        // `parse` leaves it as a body.
        assert_eq!(Entity::parse(&octets, &limits).unwrap().parts.len(), 0);
        let entity = Entity::parse_with_messages(&octets, &limits).unwrap();
        let [inner] = &entity.parts[..] else {
            panic!("{entity:?}");
        };
        assert_eq!(inner.header.fields()[0].value(), b"inner");
        assert_eq!(inner.body, b"text");
        assert_eq!(entity.body, b"Subject: inner\r\n\r\ntext");
    }

    // A digest holds messages by default, and a multipart inside one is walked too.
    let digest = b"Content-Type: multipart/digest; boundary=d\r\n\r\n\
--d\r\n\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\n\r\ndeep\r\n--m--\r\n\
--d--\r\n";
    let entity = Entity::parse_with_messages(digest, &limits).unwrap();
    assert_eq!(entity.parts[0].parts[0].parts[0].body, b"deep");

    // Depth: digest, message, multipart make three.
    let bounded = |max_depth, max_parts| {
        let limits = EntityLimits {
            max_depth,
            max_parts,
            ..EntityLimits::default()
        };
        Entity::parse_with_messages(digest, &limits)
    };
    assert!(bounded(3, 3).is_ok());
    assert_eq!(bounded(2, 3), Err(MultipartError::TooDeep { limit: 2 }));
    for max_parts in [0, 1, 2] {
        assert_eq!(
            bounded(3, max_parts),
            Err(MultipartError::TooManyParts { limit: max_parts })
        );
    }
    // The ceiling holds whatever the caller sets.
    let generous = EntityLimits {
        max_depth: usize::MAX,
        ..EntityLimits::default()
    };
    assert!(Entity::parse_with_messages(&wrapped("rfc822", DEPTH_CEILING), &generous).is_ok());
    assert_eq!(
        Entity::parse_with_messages(&wrapped("rfc822", DEPTH_CEILING + 1), &generous),
        Err(MultipartError::TooDeep {
            limit: DEPTH_CEILING
        })
    );

    // RFC 2045 section 6.4 forbids encoding message/rfc822; RFC 6532 section 3.7 allows it for global.
    let encoded = |kind: &str, encoding: &str| {
        format!(
            "Content-Type: message/{kind}\r\nContent-Transfer-Encoding: {encoding}\r\n\r\nQTogYg=="
        )
    };
    assert_eq!(
        Entity::parse_with_messages(encoded("rfc822", "base64").as_bytes(), &limits),
        Err(MultipartError::EncodedMultipart)
    );
    for text in [encoded("global", "base64"), encoded("rfc822", "x-unknown")] {
        let entity = Entity::parse_with_messages(text.as_bytes(), &limits).unwrap();
        assert!(entity.parts.is_empty(), "{text}");
    }
    // A broken header inside is an error, as in a part.
    assert!(
        Entity::parse_with_messages(b"Content-Type: message/rfc822\r\n\r\nno colon\r\n", &limits)
            .is_err()
    );
}
