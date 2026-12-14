//! CRAM-MD5, client side.

use mxkit_core::base64;
use mxkit_sasl::{ClientMechanism, CramMd5Client, Error};

const CHALLENGE: &[u8] = b"<1896.697170952@postoffice.reston.mci.net>";

fn client() -> CramMd5Client {
    CramMd5Client::new("tim", "tanstaaftanstaaf").unwrap()
}

#[test]
fn cram_md5_client() {
    // RFC 2195 section 2.
    let mut c = client();
    assert_eq!(c.name(), "CRAM-MD5");
    assert!(c.initial_response().unwrap().is_none());
    let challenge =
        base64::decode(b"PDE4OTYuNjk3MTcwOTUyQHBvc3RvZmZpY2UucmVzdG9uLm1jaS5uZXQ+").unwrap();
    assert_eq!(challenge, CHALLENGE);
    let response = c.respond(&challenge).unwrap();
    assert_eq!(response.as_bytes(), b"tim b913a602c7eda7a495b4e6e7334d3890");
    assert_eq!(
        base64::encode(response.as_bytes()),
        "dGltIGI5MTNhNjAyYzdlZGE3YTQ5NWI0ZTZlNzMzNGQzODkw"
    );
    c.success(None).unwrap();

    // One challenge only, and success only after it, with no data.
    let mut c = client();
    c.respond(CHALLENGE).unwrap();
    assert_eq!(c.respond(CHALLENGE).err(), Some(Error::Unexpected));
    assert_eq!(c.success(None), Err(Error::Unexpected));
    let mut c = client();
    assert_eq!(c.success(None), Err(Error::Unexpected));
    assert!(c.respond(CHALLENGE).is_err());
    assert!(c.initial_response().is_err());
    let mut c = client();
    c.respond(CHALLENGE).unwrap();
    assert_eq!(c.success(Some(b"x")), Err(Error::Unexpected));

    // Only a msg-id is keyed, so a server cannot have arbitrary text signed; a refusal ends the exchange.
    for bad in [
        &b""[..],
        b"<>",
        b"<nothing>",
        b"1896@host",
        b"<1896@host",
        b"<a b@host>",
        b"<a@host>\r\n",
        b"<a@ho>st>",
        b"<a@h\0st>",
        b"<a@h\xffst>",
    ] {
        let mut c = client();
        assert!(matches!(c.respond(bad), Err(Error::Syntax(_))), "{bad:?}");
        assert!(c.respond(CHALLENGE).is_err());
    }
    let long = |n: usize| format!("<{}@h>", "a".repeat(n - 4)).into_bytes();
    assert!(client().respond(&long(998)).is_ok());
    assert_eq!(
        client().respond(&long(999)).err(),
        Some(Error::TooLong("challenge"))
    );

    for bad in ["", "a\0b", "a\rb", "a\nb"] {
        assert!(CramMd5Client::new(bad, "p").is_err());
        assert!(CramMd5Client::new("u", bad).is_err());
    }
    assert!(CramMd5Client::new("u", &"a".repeat(1025)).is_err());

    let mut c = client();
    assert!(!format!("{c:?}").contains("tanstaaf"));
    let response = c.respond(CHALLENGE).unwrap();
    assert!(!format!("{c:?} {response:?}").contains("b913a602"));
}
