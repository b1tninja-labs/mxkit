//! Building messages, read back with this crate's own parser.

use std::fmt::Write as _;

use mxkit_message::address::{AddrSpec, MailboxError, parse_address_list};
use mxkit_message::builder::{
    Attachment, BuildError, Built, Contact, Draft, Inline, MAX_CONTACTS, MAX_CONTENT,
    MAX_FILE_NAME, MAX_ID, MAX_PARTS, MAX_SUBJECT,
};
use mxkit_message::date::{DateTime, parse_date_time};
use mxkit_message::encoded_word::decode_unstructured;
use mxkit_message::header::{Limits, parse};
use mxkit_message::id::parse_message_id;
use mxkit_message::mime::{Disposition, DispositionType};
use mxkit_message::multipart::{Entity, EntityLimits};
use mxkit_message::occurrence::check_occurrences;
use mxkit_message::structured::ListLimits;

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
    let mut shown = format!("{d:?} {:?} {:?} {:?}", d.from, d.attachments, d.inline);
    d.html = Some("private");
    let built = d.build().unwrap();
    write!(shown, "{built:?} {:?}", built.envelope).unwrap();
    for hidden in ["private", "secret", "Hidden", "ada", "bob", "112, 114"] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
}
