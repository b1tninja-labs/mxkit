//! The occurrence limits of the table in RFC 5322 section 3.6.

use mxkit::message::header::{Limits, parse};
use mxkit::message::occurrence::{Occurrence, check_occurrences};

fn check(section: &str) -> Vec<Occurrence> {
    let (header, _) = parse(section.as_bytes(), &Limits::default()).unwrap();
    check_occurrences(&header)
}

const MINIMAL: &str = "Date: Fri, 21 Nov 1997 09:55:06 -0600\r\nFrom: a@b.test\r\n";

#[test]
fn field_occurrence_limits() {
    assert_eq!(check(MINIMAL), []);
    assert_eq!(
        check("Subject: x\r\n"),
        [Occurrence::Missing("Date"), Occurrence::Missing("From")]
    );
    for name in [
        "Date",
        "From",
        "Sender",
        "Reply-To",
        "To",
        "Cc",
        "Bcc",
        "Message-ID",
        "In-Reply-To",
        "References",
        "Subject",
    ] {
        let twice = format!("{MINIMAL}{name}: a@b\r\n{}: a@b\r\n", name.to_uppercase());
        let count = if matches!(name, "Date" | "From") {
            3
        } else {
            2
        };
        assert_eq!(
            check(&twice),
            [Occurrence::Repeated { name, count }],
            "{name}"
        );
    }
    // Trace, comments, keywords and other fields may repeat.
    let many = "Received: x\r\nReceived: y\r\nComments: a\r\nComments: b\r\nKeywords: k\r\n\
                Keywords: l\r\nX-A: 1\r\nX-A: 2\r\n";
    assert_eq!(check(&format!("{many}{MINIMAL}")), []);

    // Resent fields repeat, but need a date and an originator.
    let resent = "Resent-Date: x\r\nResent-From: a@b\r\nResent-Date: y\r\nResent-From: c@d\r\n";
    assert_eq!(check(&format!("{resent}{MINIMAL}")), []);
    assert_eq!(
        check(&format!("Resent-To: a@b\r\n{MINIMAL}")),
        [
            Occurrence::Missing("Resent-Date"),
            Occurrence::Missing("Resent-From")
        ]
    );

    // More than one author needs a Sender, in a group too.
    let date = "Date: x\r\n";
    for from in ["a@b, c@d", "Committee: a@b, c@d;"] {
        let without = format!("{date}From: {from}\r\n");
        assert_eq!(check(&without), [Occurrence::SenderRequired], "{from}");
        assert_eq!(check(&format!("{without}Sender: a@b\r\n")), []);
    }
    assert_eq!(check(&format!("{date}From: Committee: a@b;\r\n")), []);
}
