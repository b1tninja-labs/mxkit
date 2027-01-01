//! ANONYMOUS against RFC 4505.

use mxkit::sasl::{AnonymousClient, ClientMechanism, Error, MAX_FIELD, anonymous_trace};

#[test]
fn anonymous() {
    // The example of RFC 4505 section 4.
    let mut client = AnonymousClient::new("sirhc").unwrap();
    assert_eq!(client.name(), "ANONYMOUS");
    let first = client.initial_response().unwrap().unwrap();
    assert_eq!(first.as_bytes(), b"sirhc");
    client.success(None).unwrap();
    assert_eq!(anonymous_trace(b"sirhc"), Ok(Some("sirhc")));

    // Without an initial response, the empty challenge is answered; an empty trace is allowed.
    let mut client = AnonymousClient::new("").unwrap();
    assert_eq!(client.respond(b"").unwrap().as_bytes(), b"");
    assert_eq!(client.respond(b"").unwrap_err(), Error::Unexpected);
    assert_eq!(anonymous_trace(b""), Ok(None));

    let longest = "\u{e9}".repeat(255);
    for trace in [
        "a token with spaces",
        "sirhc@example.com",
        "\"a @ b\"@example.com",
        "x@[192.0.2.1]",
        &longest,
    ] {
        assert!(AnonymousClient::new(trace).is_ok(), "{trace}");
        assert_eq!(anonymous_trace(trace.as_bytes()), Ok(Some(trace)));
    }
}

#[test]
fn anonymous_refuses_what_the_trace_profile_prohibits() {
    // One from each prohibited table of RFC 3454 the profile names, then right-to-left text.
    for c in [
        '\0',
        '\r',
        '\n',
        '\t',
        '\x7f',
        '\u{85}',
        '\u{2028}',
        '\u{200d}',
        '\u{e000}',
        '\u{f0000}',
        '\u{fdd0}',
        '\u{fffe}',
        '\u{10ffff}',
        '\u{fffd}',
        '\u{202e}',
        '\u{340}',
        '\u{e0001}',
        '\u{e0041}',
        '\u{5d0}',
        '\u{627}',
    ] {
        let trace = format!("a{c}b");
        assert_eq!(
            AnonymousClient::new(&trace).unwrap_err(),
            Error::Value("trace"),
            "{c:?}"
        );
        assert_eq!(
            anonymous_trace(trace.as_bytes()),
            Err(Error::Value("trace"))
        );
    }
    for trace in [
        "@", "a@", "@b", "a@b@c", "a b@c", "a@b c", "\"a@b", "a@[b", "\u{e9}@b",
    ] {
        assert!(
            matches!(AnonymousClient::new(trace), Err(Error::Syntax(_))),
            "{trace}"
        );
    }
    let long = Err(Error::TooLong("trace"));
    assert_eq!(anonymous_trace("x".repeat(256).as_bytes()), long);
    assert_eq!(anonymous_trace(&vec![b'x'; MAX_FIELD + 1]), long);
    assert!(AnonymousClient::new(&"x".repeat(256)).is_err());
    assert_eq!(anonymous_trace(b"\xff"), Err(Error::Syntax("not UTF-8")));
    // A trace may name a person; Debug does not show it.
    let client = AnonymousClient::new("sirhc@example.com").unwrap();
    assert!(!format!("{client:?}").contains("sirhc"));
}
