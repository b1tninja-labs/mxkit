//! Mailbox and address lists against RFC 5322 section 3.4 and section 4.4, with RFC 6854.

use mxkit::message::address::{Address, Mailbox, parse_address, parse_address_list};
use mxkit::message::encoded_word::Problem;
use mxkit::message::structured::{ListLimits, StructuredError};

fn list(body: &str) -> Vec<Address> {
    parse_address_list(body.as_bytes(), &ListLimits::default()).expect(body)
}

fn show(mailbox: &Mailbox) -> (Option<&str>, String) {
    (
        mailbox.display_name.as_ref().map(|t| t.text.as_str()),
        mailbox.address.to_string(),
    )
}

/// Each mailbox of a list, group members included.
fn flat(body: &str) -> Vec<(Option<String>, String)> {
    list(body)
        .iter()
        .flat_map(Address::mailboxes)
        .map(|m| (show(m).0.map(String::from), show(m).1))
        .collect()
}

fn named(name: &str, address: &str) -> (Option<String>, String) {
    (Some(name.into()), address.into())
}

fn bare(address: &str) -> (Option<String>, String) {
    (None, address.into())
}

#[test]
fn address_lists() {
    // Appendix A.1.2 of RFC 5322.
    assert_eq!(
        flat(r#""Joe Q. Public" <john.q.public@example.com>"#),
        [named("Joe Q. Public", "john.q.public@example.com")]
    );
    assert_eq!(
        flat("Mary Smith <mary@x.test>, jdoe@example.org, Who? <one@y.test>"),
        [
            named("Mary Smith", "mary@x.test"),
            bare("jdoe@example.org"),
            named("Who?", "one@y.test")
        ]
    );
    assert_eq!(
        flat(r#"<boss@nil.test>, "Giant; \"Big\" Box" <sysservices@example.net>"#),
        [
            bare("boss@nil.test"),
            named(r#"Giant; "Big" Box"#, "sysservices@example.net")
        ]
    );

    // Appendix A.1.3: groups, one of them empty.
    let groups = list("A Group:Ed Jones <c@a.test>,joe@where.test,John <jdoe@one.test>;");
    let [Address::Group { name, mailboxes }] = &groups[..] else {
        panic!("{groups:?}");
    };
    assert_eq!(name.text, "A Group");
    assert_eq!(mailboxes.len(), 3);
    let empty = list("Undisclosed recipients:;, a@b.test");
    assert_eq!(empty[0].mailboxes(), []);
    assert_eq!(empty.len(), 2);

    // Appendix A.5: comments and folding everywhere.
    assert_eq!(
        flat("Pete(A nice \\) chap) <pete(his account)@silly.test(his host)>"),
        [named("Pete", "pete@silly.test")]
    );
    let odd = "A Group(Some people)\t:Chris Jones <c@(Chris's host.)public.example>, \
               joe@example.org,  John <jdoe@one.test> (my dear friend); (the end of the group)";
    assert_eq!(
        flat(odd),
        [
            named("Chris Jones", "c@public.example"),
            bare("joe@example.org"),
            named("John", "jdoe@one.test")
        ]
    );
    assert_eq!(
        flat("(Empty list)(start)Hidden recipients  :(nobody(that I know))  ;"),
        []
    );

    // Appendix A.6.1 and section 4.4: routes, dots in names, white space around dots, null members.
    assert_eq!(
        flat("Joe Q. Public <@machine.tld,,@b.test:john.q.public@example.com>"),
        [named("Joe Q. Public", "john.q.public@example.com")]
    );
    assert_eq!(
        flat(", ,Mary <mary@x.test> ,, jdoe@example  . org,"),
        [named("Mary", "mary@x.test"), bare("jdoe@example.org")]
    );
    assert_eq!(flat("g: ,, a@b, ,;"), [bare("a@b")]);

    // Quoted local parts and domain literals keep their meaning when written again.
    let quoted = list(r#""a \"b\" c".d@example.test, "plain"@[ 192.0.2.1 ]"#);
    let addresses: Vec<_> = quoted.iter().map(|a| &a.mailboxes()[0].address).collect();
    assert_eq!(addresses[0].local_part(), r#"a "b" c.d"#);
    assert_eq!(addresses[0].to_string(), r#""a \"b\" c.d"@example.test"#);
    assert_eq!(addresses[1].to_string(), "plain@[192.0.2.1]");
    assert_eq!(
        list(&addresses[0].to_string())[0].mailboxes()[0].address,
        *addresses[0]
    );

    // RFC 6532: UTF-8 in every part. RFC 6854: a group in Sender.
    assert_eq!(
        flat("Zo\u{eb} <zo\u{eb}@b\u{fc}cher.test>"),
        [named("Zo\u{eb}", "zo\u{eb}@b\u{fc}cher.test")]
    );
    let limits = ListLimits::default();
    let sender = parse_address(b"Managing Partners:ben@example.com;", &limits).unwrap();
    assert!(matches!(sender, Address::Group { .. }));
    assert_eq!(
        parse_address(b"a@b, c@d", &limits),
        Err(StructuredError::Syntax)
    );
    for nothing in ["", "  ", " , (c), "] {
        assert_eq!(list(nothing), [], "{nothing:?}");
    }
}

#[test]
fn display_names_decode_encoded_words() {
    assert_eq!(
        flat("=?ISO-8859-1?Q?Keld_J=F8rn?= Simonsen <keld@dkuug.dk>"),
        [named("Keld J\u{f8}rn Simonsen", "keld@dkuug.dk")]
    );
    assert_eq!(
        flat("=?utf-8?q?J.?= =?utf-8?q?_Doe?= <j@x.test>"),
        [named("J. Doe", "j@x.test")]
    );
    // Inside a quoted string it is not an encoded word.
    assert_eq!(
        flat(r#""=?utf-8?q?x?=" <j@x.test>"#),
        [named("=?utf-8?q?x?=", "j@x.test")]
    );
    // A decoded name is text: what looks like an address in it changes nothing.
    assert_eq!(
        flat("=?utf-8?q?a=40evil.test=3E?= <real@x.test>"),
        [named("a@evil.test>", "real@x.test")]
    );
    let unknown = list("=?koi8-r?q?x?= <j@x.test>");
    let name = unknown[0].mailboxes()[0].display_name.as_ref().unwrap();
    assert_eq!(name.text, "=?koi8-r?q?x?=");
    assert_eq!(name.problems, [Problem::UnknownCharset("koi8-r".into())]);
}

#[test]
fn refuses_broken_addresses() {
    let limits = ListLimits::default();
    for body in [
        "a",
        "a@",
        "@b",
        "a@b c@d",
        "a b@c",
        "a..b@c",
        ".a@c",
        "a.@c",
        "a@b.",
        "a@.b",
        "<a@b",
        "a@b>",
        "<>",
        "Name <>",
        "g: a@b",
        "g: h: a@b;;",
        ": a@b;",
        "a@b; c@d",
        "a@[b",
        "a@[b[c]",
        "a@[b\\]c]",
        "\"a@b",
        "(a@b",
        "a@b)",
        "<@x:>",
        "<@x a@b>",
        "a@b <c@d>",
        "\\a@b",
    ] {
        assert_eq!(
            parse_address_list(body.as_bytes(), &limits),
            Err(StructuredError::Syntax),
            "{body:?}"
        );
    }
    for body in [
        "a@b\r\nBcc: x@y",
        "a@b\n",
        "\"a\rb\"@c",
        "a(\0)@b",
        "\"\x1b[2J\" <a@b>",
        "\u{85}@b",
    ] {
        assert_eq!(
            parse_address_list(body.as_bytes(), &limits),
            Err(StructuredError::ControlCharacter),
            "{body:?}"
        );
    }
    assert_eq!(
        parse_address_list(b"J\xf6rg <a@b>", &limits),
        Err(StructuredError::Encoding)
    );
}

#[test]
fn address_lists_are_bounded() {
    let limits = ListLimits {
        max_octets: 32,
        max_entries: 3,
    };
    let parse = |body: &str| parse_address_list(body.as_bytes(), &limits);
    assert_eq!(parse("a@b,c@d,e@f").map(|l| l.len()), Ok(3));
    let many = Err(StructuredError::TooMany { limit: 3 });
    assert_eq!(parse("a@b,c@d,e@f,g@h"), many);
    // Group members count with their group.
    assert_eq!(parse("g:a@b,c@d,e@f;"), many);
    assert_eq!(parse("a:;,b:;,c:;,d:;"), many);
    assert_eq!(
        parse(&" ".repeat(33)),
        Err(StructuredError::TooLong { limit: 32 })
    );
    // Deep comments take no stack.
    let deep = format!("{}{}a@b", "(".repeat(30_000), ")".repeat(30_000));
    assert_eq!(list(&deep).len(), 1);
}
