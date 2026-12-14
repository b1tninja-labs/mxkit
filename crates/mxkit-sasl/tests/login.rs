//! LOGIN, client side.

use mxkit_core::base64;
use mxkit_sasl::{ClientMechanism, Error, LoginClient};

fn client() -> LoginClient {
    LoginClient::new("tim", "tanstaaftanstaaf").unwrap()
}

#[test]
fn login_client() {
    // The exchange of draft-murchison-sasl-login-00, whose challenges end in a NUL.
    let mut c = client();
    assert_eq!(c.name(), "LOGIN");
    // The server speaks first.
    assert!(c.initial_response().unwrap().is_none());
    let name = c
        .respond(&base64::decode(b"VXNlciBOYW1lAA==").unwrap())
        .unwrap();
    assert_eq!(name.as_bytes(), b"tim");
    let password = c
        .respond(&base64::decode(b"UGFzc3dvcmQA").unwrap())
        .unwrap();
    assert_eq!(
        base64::encode(password.as_bytes()),
        "dGFuc3RhYWZ0YW5zdGFhZg=="
    );
    c.success(None).unwrap();

    // What the challenges say is ignored, however long or odd.
    let mut c = client();
    assert_eq!(c.respond(b"").unwrap().as_bytes(), b"tim");
    assert_eq!(
        c.respond(&vec![0xff; 100_000]).unwrap().as_bytes(),
        b"tanstaaftanstaaf"
    );
    c.success(Some(b"")).unwrap();

    // A third challenge, an early success and success data fail, and the failure lasts.
    let mut c = client();
    c.respond(b"").unwrap();
    c.respond(b"").unwrap();
    assert_eq!(c.respond(b"").err(), Some(Error::Unexpected));
    assert_eq!(c.success(None), Err(Error::Unexpected));
    for answered in 0..2 {
        let mut c = client();
        for _ in 0..answered {
            c.respond(b"").unwrap();
        }
        assert_eq!(c.success(None), Err(Error::Unexpected));
        assert!(c.respond(b"").is_err());
        assert!(c.initial_response().is_err());
    }
    let mut c = client();
    c.respond(b"").unwrap();
    c.respond(b"").unwrap();
    assert_eq!(c.success(Some(b"x")), Err(Error::Unexpected));
    let mut c = client();
    c.respond(b"").unwrap();
    assert!(c.initial_response().is_err());
    assert!(c.respond(b"").is_err());

    // Nothing that could start a new line or command is taken.
    for bad in ["", "a\0b", "a\rb", "a\nb"] {
        assert_eq!(
            LoginClient::new(bad, "p").err(),
            Some(Error::Value("user name"))
        );
        assert_eq!(
            LoginClient::new("u", bad).err(),
            Some(Error::Value("password"))
        );
    }
    // The name is under 64 characters, counted as characters.
    assert!(LoginClient::new(&"\u{e9}".repeat(63), "p").is_ok());
    assert_eq!(
        LoginClient::new(&"a".repeat(64), "p").err(),
        Some(Error::TooLong("user name"))
    );
    assert_eq!(
        LoginClient::new("u", &"a".repeat(1025)).err(),
        Some(Error::TooLong("password"))
    );

    let mut c = client();
    assert!(!format!("{c:?}").contains("tanstaaf"));
    let name = c.respond(b"").unwrap();
    assert!(!format!("{c:?} {name:?}").contains("tanstaaf"));
}
