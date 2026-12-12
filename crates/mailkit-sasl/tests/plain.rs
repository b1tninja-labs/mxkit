//! PLAIN and EXTERNAL, both sides.

use mailkit_sasl::{
    ClientMechanism, Error, ExternalClient, MAX_FIELD, PlainClient, PlainRequest, external_authzid,
};

/// The two messages of RFC 4616 section 4.
#[test]
fn plain_rfc4616_examples() {
    let mut tim = PlainClient::new("", "tim", "tanstaaftanstaaf").unwrap();
    let first = tim.initial_response().unwrap().unwrap();
    assert_eq!(first.as_bytes(), b"\0tim\0tanstaaftanstaaf");
    tim.success(None).unwrap();

    let mut kurt = PlainClient::new("Ursel", "Kurt", "xipj3plmq").unwrap();
    // Without an initial response the server sends an empty challenge.
    let first = kurt.respond(b"").unwrap();
    assert_eq!(first.as_bytes(), b"Ursel\0Kurt\0xipj3plmq");

    let request = PlainRequest::parse(first.as_bytes()).unwrap();
    assert_eq!(request.authzid.as_deref(), Some("Ursel"));
    assert_eq!(request.authcid, "Kurt");
    assert_eq!(request.password.as_bytes(), b"xipj3plmq");
    let request = PlainRequest::parse(b"\0tim\0x").unwrap();
    assert_eq!(request.authzid, None);
}

#[test]
fn plain_client_refuses_injection_and_empty_values() {
    for bad in ["a\0b", "a\rb", "a\nb"] {
        assert!(matches!(
            PlainClient::new(bad, "u", "p"),
            Err(Error::Value(_))
        ));
        assert!(matches!(
            PlainClient::new("", bad, "p"),
            Err(Error::Value(_))
        ));
        assert!(matches!(
            PlainClient::new("", "u", bad),
            Err(Error::Value(_))
        ));
    }
    assert!(PlainClient::new("", "", "p").is_err());
    assert!(PlainClient::new("", "u", "").is_err());
    let long = "a".repeat(MAX_FIELD + 1);
    assert!(matches!(
        PlainClient::new("", &long, "p"),
        Err(Error::TooLong(_))
    ));
    // A server has to accept 255 octets; this one takes MAX_FIELD.
    let most = "a".repeat(MAX_FIELD);
    let mut client = PlainClient::new(&most, &most, &most).unwrap();
    let message = client.initial_response().unwrap().unwrap();
    assert!(PlainRequest::parse(message.as_bytes()).is_ok());
}

#[test]
fn plain_server_refuses_malformed_messages() {
    for bad in [
        &b""[..],
        b"tim",
        b"\0tim",
        b"\0tim\0pw\0",
        b"\0\0pw",
        b"\0tim\0",
        b"\0ti\r\nm\0pw",
        b"\0tim\0p\nw",
        b"\0\xff\0pw",
    ] {
        assert!(PlainRequest::parse(bad).is_err(), "{bad:?}");
    }
    let huge = vec![b'a'; 4 * MAX_FIELD];
    assert!(matches!(PlainRequest::parse(&huge), Err(Error::TooLong(_))));
}

#[test]
fn one_message_mechanisms_refuse_steps_out_of_turn() {
    let client = || PlainClient::new("", "u", "p").unwrap();
    let mut early = client();
    assert_eq!(early.success(None), Err(Error::Unexpected));
    assert!(early.initial_response().is_err());

    let mut challenged = client();
    assert_eq!(
        challenged.respond(b"Password:").unwrap_err(),
        Error::Unexpected
    );
    assert!(challenged.respond(b"").is_err());

    let mut twice = client();
    twice.initial_response().unwrap();
    assert_eq!(twice.respond(b"").unwrap_err(), Error::Unexpected);
    assert!(twice.success(None).is_err());

    let mut data = client();
    data.initial_response().unwrap();
    assert_eq!(data.success(Some(b"x")), Err(Error::Unexpected));

    let mut empty_data = client();
    empty_data.initial_response().unwrap();
    empty_data.success(Some(b"")).unwrap();
}

/// The two exchanges of RFC 4422 appendix A.2.
#[test]
fn external_rfc4422_examples() {
    let mut derived = ExternalClient::new("").unwrap();
    assert_eq!(derived.name(), "EXTERNAL");
    let first = derived.initial_response().unwrap().unwrap();
    assert_eq!(first.as_bytes(), b"");
    derived.success(None).unwrap();
    assert_eq!(external_authzid(b""), Ok(None));

    let mut fred = ExternalClient::new("fred@example.com").unwrap();
    assert_eq!(fred.respond(b"").unwrap().as_bytes(), b"fred@example.com");
    assert_eq!(
        external_authzid(b"fred@example.com"),
        Ok(Some("fred@example.com"))
    );

    for bad in ["a\0", "a\r\n"] {
        assert!(ExternalClient::new(bad).is_err());
        assert!(external_authzid(bad.as_bytes()).is_err());
    }
    assert!(external_authzid(b"\xc0\x80").is_err());
}

#[test]
fn debug_output_holds_no_password() {
    let mut client = PlainClient::new("", "tim", "hunter2hunter2").unwrap();
    let octets = format!("{:?}", b"hunter2");
    let octets = octets.trim_matches(['[', ']']);
    let leaks = |shown: &str| shown.contains("hunter2") || shown.contains(octets);
    assert!(!leaks(&format!("{client:?}")));
    let message = client.initial_response().unwrap().unwrap();
    assert!(!leaks(&format!("{message:?}")));
    let request = PlainRequest::parse(message.as_bytes()).unwrap();
    assert!(!leaks(&format!("{request:?}")));
}
