//! Message identifiers against RFC 5322 sections 3.6.4 and 4.5.4.

use mxkit::message::id::{parse_message_id, parse_message_ids};
use mxkit::message::structured::{ListLimits, StructuredError};

fn ids(body: &str) -> Vec<String> {
    parse_message_ids(body.as_bytes(), &ListLimits::default())
        .expect(body)
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn message_ids() {
    let limits = ListLimits::default();
    let one = parse_message_id(b" <1234@local.machine.example> (mine)", &limits).unwrap();
    assert_eq!(one.id_left(), "1234");
    assert_eq!(one.id_right(), "local.machine.example");
    // The obsolete spellings of an identifier are the same identifier.
    let old = parse_message_id(b"< \"1234\" @ local . machine(x).example >", &limits).unwrap();
    assert_eq!(old, one);
    assert_eq!(
        ids("<a.b@[192.0.2.1]> (two)\t<\"c d\"@e><f@g>"),
        ["a.b@[192.0.2.1]", "\"c d\"@e", "f@g"]
    );
    // Phrases are ignored.
    assert_eq!(
        ids("Your message of \"Fri, 21 Nov 1997\" from J. Doe <abc.123@silly.test>"),
        ["abc.123@silly.test"]
    );
    assert_eq!(ids(""), [""; 0]);
    assert_eq!(ids("yesterday's note"), [""; 0]);

    for body in [
        "",
        "a@b",
        "<a@b> <c@d>",
        "<a@b> x",
        "x <a@b>",
        "<a>",
        "<@b>",
        "<a@>",
        "<a@b",
        "<@r:a@b>",
    ] {
        assert_eq!(
            parse_message_id(body.as_bytes(), &limits),
            Err(StructuredError::Syntax),
            "{body:?}"
        );
    }
    for body in ["<a@b>, <c@d>", "a@b", "<a@b", "<>", "a>"] {
        assert_eq!(
            parse_message_ids(body.as_bytes(), &limits),
            Err(StructuredError::Syntax),
            "{body:?}"
        );
    }
    assert_eq!(
        parse_message_ids(b"<a@b>\n", &limits),
        Err(StructuredError::ControlCharacter)
    );
    let small = ListLimits {
        max_octets: 12,
        max_entries: 1,
    };
    assert_eq!(
        parse_message_ids(b"<a@b><c@d>", &small),
        Err(StructuredError::TooMany { limit: 1 })
    );
    assert_eq!(
        parse_message_id(b"<abcdef@ghijk>", &small),
        Err(StructuredError::TooLong { limit: 12 })
    );
}
