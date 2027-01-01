//! Building messages, read back with this crate's own parser.

use std::fmt::Write as _;

use mxkit::message::address::{AddrSpec, MailboxError, parse_address_list};
use mxkit::message::builder::{
    Attachment, BuildError, Built, Contact, Draft, ExtraField, Inline, MAX_CONTACTS, MAX_CONTENT,
    MAX_EXTRA_FIELDS, MAX_EXTRA_OCTETS, MAX_FILE_NAME, MAX_ID, MAX_PARTS, MAX_REFERENCE_ID,
    MAX_REFERENCES, MAX_SUBJECT, Thread,
};
use mxkit::message::date::{DateTime, parse_date_time};
use mxkit::message::encoded_word::decode_unstructured;
use mxkit::message::header::{Field, Limits, WriteError, parse};
use mxkit::message::id::{parse_message_id, parse_message_ids};
use mxkit::message::mime::{Disposition, DispositionType};
use mxkit::message::multipart::{Entity, EntityLimits};
use mxkit::message::occurrence::check_occurrences;
use mxkit::message::structured::ListLimits;

fn address(text: &str) -> AddrSpec {
    let (local, domain) = text.rsplit_once('@').unwrap();
    AddrSpec::new(local, domain).unwrap()
}

fn contact<'a>(name: Option<&'a str>, text: &str) -> Contact<'a> {
    Contact::new(name, address(text))
}

fn draft<'a>() -> Draft<'a> {
    let date = DateTime::new(2026, 12, 28, 9, 5, 0, 60).unwrap();
    let mut draft = Draft::new(
        contact(Some("Ada"), "ada@example.org"),
        date,
        "1.a@example.org",
        0x1234,
    );
    draft.to.push(contact(None, "bob@example.net"));
    draft
}

fn value(entity: &Entity<'_>, name: &str) -> Vec<u8> {
    entity.header.get_unique(name).unwrap().unwrap().value()
}

fn has(entity: &Entity<'_>, name: &str) -> bool {
    entity.header.get_all(name).next().is_some()
}

fn read(built: &Built) -> Entity<'_> {
    Entity::parse(&built.message, &EntityLimits::default()).unwrap()
}

fn decoded(entity: &Entity<'_>) -> Vec<u8> {
    let decoded = entity.decoded_body().unwrap();
    assert!(!decoded.damaged);
    decoded.data
}

fn disposition(entity: &Entity<'_>) -> Disposition {
    Disposition::parse(&value(entity, "Content-Disposition")).unwrap()
}

/// CRLF only, no NUL, US-ASCII when asked for, and no line over `width`.
fn check_lines(message: &[u8], width: usize) {
    assert!(message.ends_with(b"\r\n"));
    for line in message.split_inclusive(|&b| b == b'\n') {
        let line = line
            .strip_suffix(b"\r\n")
            .expect("every line ends with CRLF");
        assert!(!line.iter().any(|&b| matches!(b, b'\r' | b'\n' | 0)));
        assert!(line.is_ascii());
        assert!(line.len() <= width, "{}", String::from_utf8_lossy(line));
    }
}

#[test]
fn a_full_message_reads_back() {
    let name = "Zoë Åström, the <boss@evil.example>";
    let subject = "Grüße aus Köln — ".repeat(8) + "end";
    let plain_text =
        "Héllo,\nsecond line with trailing space \n.\nFrom here\n--=_m_0000000000001234\n";
    let html = "<p>H\u{e9}llo <img src=\"cid:logo.1@example.org\"></p>\r\n";
    let file = "r\u{e9}sum\u{e9} - ".repeat(12) + "\"final\".pdf";
    let binary: Vec<u8> = (0..=255).cycle().take(5000).collect();
    let mut d = draft();
    d.from = contact(Some(name), "ada@example.org");
    d.to.push(contact(Some(name), "\"c d\"@example.net"));
    d.cc.push(contact(Some("Carl"), "carl@example.com"));
    d.reply_to.push(contact(None, "reply@example.org"));
    d.subject = &subject;
    d.text = Some(plain_text);
    d.html = Some(html);
    d.inline.push(Inline {
        content_id: "logo.1@example.org",
        media_type: "image/png",
        name: Some("logo.png"),
        data: &binary,
    });
    d.attachments.push(Attachment {
        name: &file,
        media_type: "application/pdf",
        data: &binary,
    });
    d.attachments.push(Attachment {
        name: "plain name with spaces that is rather long but still fits.txt",
        media_type: "text/plain",
        data: b"a\nb\r\n\0",
    });
    let built = d.build().unwrap();
    check_lines(&built.message, 78);

    let root = read(&built);
    assert_eq!(check_occurrences(&root.header), []);
    assert_eq!(value(&root, "MIME-Version"), b"1.0");
    let date = parse_date_time(&value(&root, "Date")).unwrap();
    assert_eq!(date, d.date);
    let id = parse_message_id(&value(&root, "Message-ID"), &ListLimits::default()).unwrap();
    assert_eq!(id.to_string(), "1.a@example.org");
    assert_eq!(decode_unstructured(&value(&root, "Subject")).text, subject);
    for (field, expected) in [("From", &[&d.from][..]), ("Reply-To", &[&d.reply_to[0]])]
        .into_iter()
        .chain([("To", &[&d.to[0], &d.to[1]][..]), ("Cc", &[&d.cc[0]])])
    {
        let list = parse_address_list(&value(&root, field), &ListLimits::default()).unwrap();
        assert_eq!(list.len(), expected.len(), "{field}");
        for (read, written) in list.iter().zip(expected) {
            let mailbox = &read.mailboxes()[0];
            assert_eq!(mailbox.address, written.address);
            let name = mailbox.display_name.as_ref().map(|n| n.text.as_str());
            assert_eq!(name, written.name);
        }
    }

    assert_eq!(root.content_type.essence(), "multipart/mixed");
    assert_eq!(root.parts.len(), 3);
    let alternative = &root.parts[0];
    assert_eq!(alternative.content_type.essence(), "multipart/alternative");
    let plain = &alternative.parts[0];
    assert_eq!(plain.content_type.essence(), "text/plain");
    assert_eq!(
        decoded(plain),
        plain_text.replace('\n', "\r\n").into_bytes()
    );
    let related = &alternative.parts[1];
    assert_eq!(related.content_type.essence(), "multipart/related");
    let root_type = related.content_type.parameters.get("type").unwrap();
    assert_eq!(root_type.value, b"text/html");
    assert_eq!(related.parts[0].content_type.essence(), "text/html");
    assert_eq!(decoded(&related.parts[0]), html.as_bytes());
    let image = &related.parts[1];
    assert_eq!(value(image, "Content-ID"), b"<logo.1@example.org>");
    assert_eq!(disposition(image).kind, DispositionType::Inline);
    assert_eq!(disposition(image).file_name().unwrap(), "logo.png");
    assert_eq!(decoded(image), binary);

    let pdf = &root.parts[1];
    assert_eq!(pdf.content_type.essence(), "application/pdf");
    assert_eq!(disposition(pdf).kind, DispositionType::Attachment);
    assert_eq!(disposition(pdf).file_name().unwrap(), file);
    assert_eq!(decoded(pdf), binary);
    let txt = &root.parts[2];
    assert_eq!(disposition(txt).file_name().unwrap(), d.attachments[1].name);
    assert_eq!(decoded(txt), b"a\nb\r\n\0");
}

#[test]
fn each_body_shape() {
    let file = Attachment {
        name: "a.bin",
        media_type: "application/octet-stream",
        data: b"",
    };
    let shape = |d: &Draft<'_>| {
        fn walk(e: &Entity<'_>) -> String {
            let inner: Vec<String> = e.parts.iter().map(walk).collect();
            if inner.is_empty() {
                e.content_type.essence()
            } else {
                format!("{}({})", e.content_type.sub, inner.join(" "))
            }
        }
        let built = d.build().unwrap();
        check_lines(&built.message, 78);
        walk(&read(&built))
    };

    let mut d = draft();
    assert_eq!(shape(&d), "text/plain");
    d.attachments.push(file);
    assert_eq!(shape(&d), "mixed(application/octet-stream)");
    d.text = Some("t");
    assert_eq!(shape(&d), "mixed(text/plain application/octet-stream)");
    d.attachments.clear();
    d.html = Some("<p>h</p>");
    assert_eq!(shape(&d), "alternative(text/plain text/html)");
    d.text = None;
    assert_eq!(shape(&d), "text/html");
    d.inline.push(Inline {
        content_id: "i@x",
        media_type: "image/gif",
        name: None,
        data: b"GIF",
    });
    assert_eq!(shape(&d), "related(text/html image/gif)");
}

#[test]
fn bcc_is_in_the_envelope_and_not_in_the_message() {
    let mut d = draft();
    d.to.push(contact(None, "Bob@example.net"));
    d.cc.push(contact(None, "bob@EXAMPLE.net"));
    d.bcc
        .push(contact(Some("Hidden Person"), "secret@example.com"));
    d.reply_to.push(contact(None, "reply@example.org"));
    let built = d.build().unwrap();
    assert_eq!(built.envelope.sender, address("ada@example.org"));
    // The local part is case sensitive, so two of the three spellings are one recipient.
    assert_eq!(
        built.envelope.recipients,
        [
            address("bob@example.net"),
            address("Bob@example.net"),
            address("secret@example.com"),
        ]
    );
    assert!(!built.envelope.smtputf8);
    let message = String::from_utf8(built.message.clone()).unwrap();
    for hidden in ["secret", "Hidden", "Bcc", "bcc", "example.com"] {
        assert!(!message.contains(hidden), "{hidden}");
    }

    // Only blind recipients: no destination field at all.
    d.to.clear();
    d.cc.clear();
    let built = d.build().unwrap();
    assert!(!has(&read(&built), "To"));
    assert_eq!(built.envelope.recipients, [address("secret@example.com")]);
    d.bcc.clear();
    assert_eq!(d.build(), Err(BuildError::NoRecipients));
}

#[test]
fn text_takes_the_encoding_it_needs() {
    let encoding = |text: &str| {
        let mut d = draft();
        d.text = Some(text);
        let built = d.build().unwrap();
        check_lines(&built.message, 78);
        let entity = read(&built);
        let mut expected = text.replace("\r\n", "\n").replace('\n', "\r\n");
        if !expected.ends_with("\r\n") && entity.encoding.is_identity() {
            expected.push_str("\r\n");
        }
        let mut got = decoded(&entity);
        // A message ends with CRLF; an encoded body that did not gets one.
        if !expected.ends_with("\r\n") && got.ends_with(b"\r\n") {
            got.truncate(got.len() - 2);
        }
        assert_eq!(got, expected.into_bytes(), "{text:?}");
        String::from_utf8(value(&entity, "Content-Transfer-Encoding")).unwrap()
    };
    assert_eq!(encoding("plain\ntext\r\n"), "7bit");
    assert_eq!(encoding(&"x".repeat(78)), "7bit");
    assert_eq!(encoding(&"x".repeat(79)), "quoted-printable");
    assert_eq!(encoding(&"x".repeat(5000)), "quoted-printable");
    assert_eq!(encoding("space at the end \nx"), "quoted-printable");
    assert_eq!(
        encoding("caf\u{e9} and more plain text"),
        "quoted-printable"
    );
    assert_eq!(encoding("a\x1bb and more plain text"), "quoted-printable");
    assert_eq!(encoding("--=_looks like a boundary"), "quoted-printable");
    assert_eq!(encoding(&"\u{65e5}\u{672c}".repeat(100)), "base64");
}

#[test]
fn non_ascii_addresses_need_smtputf8() {
    let built = draft().build().unwrap();
    assert!(!built.envelope.smtputf8);
    for blind in [false, true] {
        let mut d = draft();
        let other = contact(None, "j\u{f6}rg@example.org");
        if blind {
            d.bcc.push(other);
        } else {
            d.cc.push(other);
        }
        let built = d.build().unwrap();
        assert!(built.envelope.smtputf8);
        assert_eq!(built.message.is_ascii(), blind);
    }
    // `Reply-To` is no recipient, but the header still holds it.
    let mut d = draft();
    d.reply_to.push(contact(None, "j\u{f6}rg@example.org"));
    assert!(d.build().unwrap().envelope.smtputf8);
}

#[test]
fn line_breaks_and_nul_cannot_be_injected() {
    let refused = |change: &dyn Fn(&mut Draft<'static>)| {
        let mut d = draft();
        d.html = Some("<p></p>");
        change(&mut d);
        d.build().expect_err("refused")
    };
    for bad in ["a\rb", "a\nb", "a\0b", "a\r\nBcc: x@example.org"] {
        let bad: &'static str = bad;
        assert_eq!(refused(&|d| d.subject = bad), BuildError::Subject);
        let mailbox = BuildError::Mailbox(MailboxError::ForbiddenCharacter);
        assert_eq!(refused(&|d| d.from.name = Some(bad)), mailbox);
        assert_eq!(refused(&|d| d.to[0].name = Some(bad)), mailbox);
        assert_eq!(
            refused(&|d| d.bcc.push(contact(Some(bad), "x@example.org"))),
            mailbox
        );
        assert_eq!(refused(&|d| d.message_id = bad), BuildError::MessageId);
        let file = |name: &'static str, media_type: &'static str| Attachment {
            name,
            media_type,
            data: b"",
        };
        assert_eq!(
            refused(&|d| d.attachments.push(file(bad, "a/b"))),
            BuildError::FileName
        );
        assert_eq!(
            refused(&|d| d.attachments.push(file("n", bad))),
            BuildError::MediaType
        );
        let part = |content_id: &'static str, name: &'static str| Inline {
            content_id,
            media_type: "a/b",
            name: Some(name),
            data: b"",
        };
        assert_eq!(
            refused(&|d| d.inline.push(part(bad, "n"))),
            BuildError::ContentId
        );
        assert_eq!(
            refused(&|d| d.inline.push(part("i@x", bad))),
            BuildError::FileName
        );
    }
    for bad in ["a\rb", "a\0b", "a\r"] {
        assert_eq!(refused(&|d| d.text = Some(bad)), BuildError::Body);
        assert_eq!(refused(&|d| d.html = Some(bad)), BuildError::Body);
    }
}

#[test]
fn identifiers_and_media_types_are_checked() {
    for bad in [
        "", "a", "@b", "a@", "a b@c", "<a@b>", "a@b@c", "\u{e9}@b", "a@[1]",
    ] {
        let mut d = draft();
        d.message_id = bad;
        assert_eq!(d.build(), Err(BuildError::MessageId), "{bad:?}");
    }
    for bad in [
        "",
        "text",
        "a/b/c",
        "a/b; x=y",
        "multipart/mixed",
        "Message/RFC822",
    ] {
        let mut d = draft();
        d.attachments.push(Attachment {
            name: "n",
            media_type: bad,
            data: b"",
        });
        assert_eq!(d.build(), Err(BuildError::MediaType), "{bad:?}");
    }
    let part = Inline {
        content_id: "i@x",
        media_type: "image/gif",
        name: None,
        data: b"",
    };
    let mut d = draft();
    d.inline.push(part);
    assert_eq!(d.build(), Err(BuildError::InlineWithoutHtml));
    d.html = Some("h");
    d.inline.push(part);
    assert_eq!(d.build(), Err(BuildError::DuplicateContentId));
}

#[test]
fn sizes_and_counts_are_bounded() {
    let long_id = format!("{}@b", "a".repeat(MAX_ID - 1));
    let mut d = draft();
    d.message_id = &long_id;
    assert_eq!(d.build(), Err(BuildError::MessageId));
    d.message_id = &long_id[1..];
    d.build().unwrap();

    let subject = "s ".repeat(MAX_SUBJECT / 2);
    let mut d = draft();
    d.subject = &subject;
    check_lines(&d.build().unwrap().message, 998);
    let longer = subject.clone() + "s";
    d.subject = &longer;
    assert_eq!(d.build(), Err(BuildError::Subject));

    let name = "n".repeat(MAX_FILE_NAME + 1);
    let file = Attachment {
        name: &name[1..],
        media_type: "a/b",
        data: b"",
    };
    let mut d = draft();
    d.attachments = vec![file; MAX_PARTS];
    let built = d.build().unwrap();
    check_lines(&built.message, 78);
    assert_eq!(read(&built).parts.len(), MAX_PARTS);
    d.attachments.push(file);
    assert_eq!(
        d.build(),
        Err(BuildError::TooManyParts { limit: MAX_PARTS })
    );
    d.attachments = vec![Attachment {
        name: &name,
        ..file
    }];
    assert_eq!(d.build(), Err(BuildError::FileName));

    let data = vec![0; MAX_CONTENT];
    let mut d = draft();
    d.text = Some("x");
    d.attachments.push(Attachment {
        data: &data,
        ..file
    });
    assert_eq!(d.build(), Err(BuildError::TooLarge { limit: MAX_CONTENT }));

    let mut d = draft();
    d.to = vec![contact(None, "b@example.net"); MAX_CONTACTS];
    check_lines(&d.build().unwrap().message, 78);
    d.cc.push(contact(None, "b@example.net"));
    assert_eq!(
        d.build(),
        Err(BuildError::TooManyContacts {
            limit: MAX_CONTACTS
        })
    );

    // Long addresses fill a field before the count is reached.
    let long = format!("{}@example.net", "a".repeat(400));
    let mut d = draft();
    d.to = vec![contact(None, &long); 200];
    assert_eq!(
        d.build(),
        Err(BuildError::AddressListTooLong { limit: 64 * 1024 })
    );
    // `Bcc` is no field.
    d.bcc = core::mem::take(&mut d.to);
    let built = d.build().unwrap();
    parse(&built.message, &Limits::default()).unwrap();
}

#[test]
fn debug_output_holds_no_address_or_content() {
    let mut d = draft();
    d.bcc.push(contact(Some("Hidden"), "secret@example.com"));
    d.subject = "private";
    d.text = Some("private");
    d.attachments.push(Attachment {
        name: "private",
        media_type: "a/b",
        data: b"private",
    });
    d.inline.push(Inline {
        content_id: "private@x",
        media_type: "a/b",
        name: Some("private"),
        data: b"private",
    });
    d.sender = Some(contact(Some("Hidden"), "secret@example.com"));
    d.in_reply_to.push("private@x");
    d.references.push("private@x");
    d.extra_fields.push(extra("X-Private", "private"));
    let thread = Thread {
        in_reply_to: vec!["private@x".into()],
        references: vec!["private@x".into()],
    };
    let mut shown = format!("{d:?} {:?} {:?} {:?}", d.from, d.attachments, d.inline);
    write!(shown, "{thread:?} {:?} {:?}", d.sender, d.extra_fields).unwrap();
    d.html = Some("private");
    let built = d.build().unwrap();
    write!(shown, "{built:?} {:?}", built.envelope).unwrap();
    for hidden in [
        "private", "Private", "secret", "Hidden", "ada", "bob", "112, 114",
    ] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
}

fn extra<'a>(name: &'a str, value: &'a str) -> ExtraField<'a> {
    ExtraField { name, value }
}

fn ids(entity: &Entity<'_>, name: &str) -> Vec<String> {
    parse_message_ids(&value(entity, name), &ListLimits::default())
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_reply_names_what_it_answers() {
    let long = format!("{}@[192.0.2.1]", "r".repeat(300));
    let mut d = draft();
    let built = d.build().unwrap();
    assert!(!has(&read(&built), "In-Reply-To"));
    assert!(!has(&read(&built), "References"));

    d.in_reply_to.push("2.b@example.net");
    d.references = vec!["1.a@example.net", &long, "2.b@example.net"];
    let built = d.build().unwrap();
    check_lines(&built.message, 998);
    let root = read(&built);
    assert_eq!(check_occurrences(&root.header), []);
    assert_eq!(value(&root, "In-Reply-To"), b"<2.b@example.net>");
    assert_eq!(ids(&root, "References"), d.references);

    // The longest identifier fits on a line of its own.
    let longest = format!("{}@b", "a".repeat(MAX_REFERENCE_ID - 2));
    let mut d = draft();
    d.in_reply_to = vec![&longest];
    check_lines(&d.build().unwrap().message, 998);
}

#[test]
fn referenced_identifiers_are_checked_and_bounded() {
    let longer = format!("{}@b", "a".repeat(MAX_REFERENCE_ID - 1));
    for bad in [
        "",
        "a",
        "@b",
        "a@",
        "a@b@c",
        "a b@c",
        "<a@b>",
        "a@b>\r\nBcc: x@y",
        "a\r@b",
        "a\0@b",
        "\"a b\"@c",
        "\u{e9}@b",
        "a@\u{e9}",
        "a@[b",
        "a@[b c]",
        "a@[b]c]",
        &longer,
    ] {
        let mut d = draft();
        d.in_reply_to.push(bad);
        assert_eq!(d.build(), Err(BuildError::Reference), "{bad:?}");
        d.in_reply_to.clear();
        d.references = vec!["ok@x", bad];
        assert_eq!(d.build(), Err(BuildError::Reference), "{bad:?}");
    }
    let limit = MAX_REFERENCES;
    let mut d = draft();
    d.references = vec!["a@b"; MAX_REFERENCES];
    d.in_reply_to = d.references.clone();
    check_lines(&d.build().unwrap().message, 78);
    d.references.push("a@b");
    assert_eq!(d.build(), Err(BuildError::TooManyReferences { limit }));
    d.references.pop();
    d.in_reply_to.push("a@b");
    assert_eq!(d.build(), Err(BuildError::TooManyReferences { limit }));

    let long = format!("{}@b", "a".repeat(900));
    let mut d = draft();
    d.references = vec![&long; 80];
    assert_eq!(
        d.build(),
        Err(BuildError::ReferencesTooLong { limit: 64 * 1024 })
    );
}

#[test]
fn a_thread_is_derived_from_the_parent() {
    let thread = |fields: &str| {
        let text = format!("{fields}\r\n");
        let (header, _) = parse(text.as_bytes(), &Limits::default()).unwrap();
        let thread = Thread::reply_to(&header);
        // Whatever was derived can be written.
        let mut d = draft();
        d.set_thread(&thread);
        d.build().unwrap();
        (thread.in_reply_to.join(" "), thread.references.join(" "))
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());

    assert_eq!(thread(""), pair("", ""));
    assert_eq!(thread("Message-ID: <3@x>\r\n"), pair("3@x", "3@x"));
    assert_eq!(
        thread(
            "Message-ID: <3@x>\r\nIn-Reply-To: <9@x>\r\nReferences: <1@x>\r\n <2@[192.0.2.1]>\r\n"
        ),
        pair("3@x", "1@x 2@[192.0.2.1] 3@x")
    );
    // Without `References`, a single `In-Reply-To` identifier stands in, and two do not.
    assert_eq!(
        thread("Message-ID: <3@x>\r\nIn-Reply-To: Ada's note <2@x>\r\n"),
        pair("3@x", "2@x 3@x")
    );
    assert_eq!(
        thread("Message-ID: <3@x>\r\nIn-Reply-To: <1@x> <2@x>\r\n"),
        pair("3@x", "3@x")
    );
    // No `Message-ID`, no `In-Reply-To`.
    assert_eq!(thread("References: <1@x> <2@x>\r\n"), pair("", "1@x 2@x"));
    // What cannot be trusted or written is left out.
    assert_eq!(
        thread("Message-ID: <3@x>\r\nMessage-ID: <4@x>\r\nReferences: <1@x>\r\n"),
        pair("", "1@x")
    );
    assert_eq!(
        thread(
            "Message-ID: junk\r\nReferences: <1@x> <\"a b\"@x> <\u{e9}@x> <2@x>\r\nIn-Reply-To: <9@x>\r\n"
        ),
        pair("", "1@x 2@x")
    );
    assert_eq!(
        thread("Message-ID: <3@x>\r\nReferences: <1@x>, <2@x>\r\nIn-Reply-To: <9@x>\r\n"),
        pair("3@x", "3@x")
    );
    assert_eq!(
        thread("Message-ID: <3@x>\r\nReferences: <1@x>\r\nReferences: <2@x>\r\n"),
        pair("3@x", "3@x")
    );

    // A long conversation keeps its root and the newest.
    let many = (0..1500).fold(String::new(), |all, n| all + &format!("\r\n <{n}@x>"));
    let (_, references) = thread(&format!("Message-ID: <new@x>\r\nReferences:{many}\r\n"));
    let references: Vec<&str> = references.split(' ').collect();
    assert_eq!(references.len(), MAX_REFERENCES);
    assert_eq!(references[..2], ["0@x", "1402@x"]);
    assert_eq!(references[MAX_REFERENCES - 2..], ["1499@x", "new@x"]);

    // So does one that is long in octets.
    let many = (0..80).fold(String::new(), |all, n| {
        all + &format!("\r\n <{n}.{}@x>", "a".repeat(900))
    });
    let (_, references) = thread(&format!("References:{many}\r\n"));
    let references: Vec<&str> = references.split(' ').collect();
    assert!(references.len() < 80);
    assert!(references[0].starts_with("0."));
    assert!(references.last().unwrap().starts_with("79."));
}

#[test]
fn a_sender_is_written_when_it_is_not_the_author() {
    let mut d = draft();
    d.sender = Some(contact(Some("Sec"), "secretary@example.org"));
    let built = d.build().unwrap();
    let root = read(&built);
    assert_eq!(check_occurrences(&root.header), []);
    let list = parse_address_list(&value(&root, "Sender"), &ListLimits::default()).unwrap();
    assert_eq!(
        list[0].mailboxes()[0].address,
        address("secretary@example.org")
    );
    assert_eq!(built.envelope.sender, address("secretary@example.org"));
    assert_eq!(built.envelope.recipients, [address("bob@example.net")]);

    d.sender = Some(contact(Some("Ada at work"), "ada@EXAMPLE.org"));
    let built = d.build().unwrap();
    assert!(!has(&read(&built), "Sender"));
    assert_eq!(built.envelope.sender, address("ada@example.org"));
    // Not written, and checked all the same.
    d.sender = Some(contact(Some("a\nb"), "ada@example.org"));
    assert_eq!(
        d.build(),
        Err(BuildError::Mailbox(MailboxError::ForbiddenCharacter))
    );

    d.sender = Some(contact(None, "j\u{f6}rg@example.org"));
    let built = d.build().unwrap();
    assert!(built.envelope.smtputf8);
    assert!(has(&read(&built), "Sender"));
}

#[test]
fn extra_fields_are_written_and_folded() {
    let unsubscribe = "<https://example.org/u?list=announce&member=0123456789abcdef>, \
                       <mailto:leave@example.org?subject=unsubscribe>";
    let unfoldable = "x".repeat(900);
    let mut d = draft();
    // A non-ASCII address makes the header UTF-8, not the extra values.
    d.cc.push(contact(None, "carl@example.org"));
    d.extra_fields = vec![
        extra("List-Unsubscribe", unsubscribe),
        extra("X-Trace", &unfoldable),
        extra("Comments", "one"),
        extra("Comments", "two\ttabbed"),
        extra("Contents", ""),
    ];
    let built = d.build().unwrap();
    check_lines(&built.message, 998);
    let root = read(&built);
    assert_eq!(value(&root, "List-Unsubscribe"), unsubscribe.as_bytes());
    assert_eq!(value(&root, "X-Trace"), unfoldable.as_bytes());
    let comments: Vec<Vec<u8>> = root.header.get_all("Comments").map(Field::value).collect();
    assert_eq!(comments, [&b"one"[..], b"two\ttabbed"]);
    assert!(has(&root, "Contents"));
    let raw = root.header.get_unique("List-Unsubscribe").unwrap().unwrap();
    for line in raw.raw().split_inclusive(|&b| b == b'\n') {
        assert!(line.len() <= 80);
    }
}

#[test]
fn extra_fields_cannot_inject_or_replace() {
    let refused = |name: &str, value: &str| {
        let mut d = draft();
        d.extra_fields.push(extra(name, value));
        d.build().expect_err("refused")
    };
    for name in [
        "Date",
        "From",
        "sender",
        "Reply-To",
        "TO",
        "Cc",
        "bCc",
        "Subject",
        "Message-Id",
        "In-Reply-To",
        "references",
        "MIME-Version",
        "Content-Type",
        "content-transfer-encoding",
        "CONTENT-ID",
        "Content-Anything",
    ] {
        assert_eq!(refused(name, "v"), BuildError::ReservedFieldName, "{name}");
    }
    let name = BuildError::Field(WriteError::Name);
    for bad in [
        "", "a b", "a:", "Bcc ", "Bcc: x@y", "a\r\nBcc", "a\n", "a\0", "\u{e9}",
    ] {
        assert_eq!(refused(bad, "v"), name, "{bad:?}");
    }
    let control = BuildError::Field(WriteError::ForbiddenCharacter);
    for bad in [
        "a\rb",
        "a\nb",
        "a\0b",
        "a\r\n b",
        "a\r\nBcc: x@example.org",
        "a\x7f",
        "a\x1b",
    ] {
        assert_eq!(refused("X-A", bad), control, "{bad:?}");
    }
    assert_eq!(
        refused("X-A", "caf\u{e9}"),
        BuildError::Field(WriteError::NonAscii)
    );
    let too_long = BuildError::Field(WriteError::LineTooLong);
    assert_eq!(refused("X-A", &"x".repeat(998)), too_long);
    assert_eq!(refused(&"n".repeat(998), ""), too_long);

    let mut d = draft();
    d.extra_fields = vec![extra("X-A", "v"); MAX_EXTRA_FIELDS];
    d.build().unwrap();
    d.extra_fields.push(extra("X-A", "v"));
    assert_eq!(
        d.build(),
        Err(BuildError::TooManyExtraFields {
            limit: MAX_EXTRA_FIELDS
        })
    );
    let big = "x ".repeat(MAX_EXTRA_OCTETS / 2);
    let mut d = draft();
    d.extra_fields = vec![extra("X-A", &big)];
    assert_eq!(
        d.build(),
        Err(BuildError::ExtraFieldsTooLarge {
            limit: MAX_EXTRA_OCTETS
        })
    );
}
