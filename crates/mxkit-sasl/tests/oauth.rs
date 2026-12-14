//! OAUTHBEARER, both sides, against the exchanges of RFC 7628 section 4, and the XOAUTH2 client.

use mxkit_core::base64;
use mxkit_sasl::{
    ClientMechanism, Error, MAX_OAUTH_MESSAGE, OAuthBearerClient, OAuthRequest, XOAuth2Client,
    oauth_error_result,
};

const TOKEN: &str = "vF9dft4qmTc2Nvb3RlckBhbHRhdmlzdGEuY29tCg==";

#[test]
fn oauthbearer_client_matches_rfc7628() {
    // Section 4.1, IMAP on port 143 and SMTP on port 587.
    for (port, wire) in [
        (
            143,
            "bixhPXVzZXJAZXhhbXBsZS5jb20sAWhvc3Q9c2VydmVyLmV4YW1wbGUuY29tAXBvcnQ9MTQzAWF1dGg9QmVhcmVyI\
             HZGOWRmdDRxbVRjMk52YjNSbGNrQmhiSFJoZG1semRHRXVZMjl0Q2c9PQEB",
        ),
        (
            587,
            "bixhPXVzZXJAZXhhbXBsZS5jb20sAWhvc3Q9c2VydmVyLmV4YW1wbGUuY29tAXBvcnQ9NTg3AWF1dGg9QmVhcmVyI\
             HZGOWRmdDRxbVRjMk52YjNSbGNrQmhiSFJoZG1semRHRXVZMjl0Q2c9PQEB",
        ),
    ] {
        let mut client = OAuthBearerClient::new(
            TOKEN,
            "user@example.com",
            Some(("server.example.com", port)),
        )
        .unwrap();
        assert_eq!(client.name(), "OAUTHBEARER");
        let first = client.initial_response().unwrap().unwrap();
        assert_eq!(base64::encode(first.as_bytes()), wire);
        client.success(None).unwrap();
    }
}

/// Section 4.3: a discovery request, the error result, and the dummy response.
#[test]
fn oauthbearer_error_result_gets_the_dummy_response() {
    let mut client =
        OAuthBearerClient::discovery("user@example.com", Some(("server.example.com", 143)))
            .unwrap();
    let first = client.initial_response().unwrap().unwrap();
    assert_eq!(
        base64::encode(first.as_bytes()),
        "bixhPXVzZXJAZXhhbXBsZS5jb20sAWhvc3Q9c2VydmVyLmV4YW1wbGUuY29tAXBvcnQ9MTQzAWF1dGg9AQE="
    );
    assert_eq!(client.server_error(), None);
    let result = br#"{"status":"invalid_token","scope":"example_scope"}"#;
    assert_eq!(client.respond(result).unwrap().as_bytes(), b"\x01");
    assert_eq!(client.server_error(), Some(&result[..]));
    assert_eq!(client.success(None), Err(Error::Rejected));
    assert!(client.respond(result).is_err());

    let mut flooded = OAuthBearerClient::new("abc", "", None).unwrap();
    flooded.initial_response().unwrap();
    assert!(matches!(
        flooded.respond(&vec![b'{'; 9000]),
        Err(Error::TooLong(_))
    ));
    assert_eq!(flooded.server_error(), None);
    assert!(flooded.success(None).is_err());
}

#[test]
fn oauthbearer_client_refuses_injection() {
    for token in ["", "=", "a b", "a\x01auth=x", "a\r\n", "a\0", "a=b"] {
        assert!(
            matches!(
                OAuthBearerClient::new(token, "", None),
                Err(Error::Value("token"))
            ),
            "{token:?}"
        );
    }
    for authzid in ["a\x01", "a\r", "a\n", "a\0"] {
        assert!(OAuthBearerClient::new("abc", authzid, None).is_err());
    }
    for host in ["", "a b", "a\x01port=1", "a\r\n"] {
        assert!(OAuthBearerClient::new("abc", "", Some((host, 25))).is_err());
    }
    assert!(OAuthBearerClient::new(&"a".repeat(20_000), "", None).is_err());
    // A comma or = in the authorization identity is quoted, so it cannot end the GS2 header.
    let mut client = OAuthBearerClient::new("abc", "a,b=c", None).unwrap();
    let first = client.initial_response().unwrap().unwrap();
    assert_eq!(
        first.as_bytes(),
        b"n,a=a=2Cb=3Dc,\x01auth=Bearer abc\x01\x01"
    );
    let request = OAuthRequest::parse(first.as_bytes()).unwrap();
    assert_eq!(request.authzid.as_deref(), Some("a,b=c"));
}

#[test]
fn oauthbearer_server_reads_the_request() {
    let request = OAuthRequest::parse(
        b"n,a=user@example.com,\x01host=server.example.com\x01port=587\x01other=x y\x01auth=bEaReR  abc==\x01\x01",
    )
    .unwrap();
    assert_eq!(request.authzid.as_deref(), Some("user@example.com"));
    assert_eq!(request.host.as_deref(), Some("server.example.com"));
    assert_eq!(request.port, Some(587));
    assert_eq!(request.token.as_ref().unwrap().as_bytes(), b"abc==");
    assert!(!format!("{request:?}").contains("abc"));

    let discovery = OAuthRequest::parse(b"n,,\x01auth=\x01\x01").unwrap();
    assert!(discovery.token.is_none());
}

#[test]
fn oauthbearer_server_refuses_malformed_requests() {
    for bad in [
        &b""[..],
        b"\x01",
        b"n,,",
        b"n,,\x01",
        b"n,,\x01\x01",
        b"n,,\x01auth=Bearer abc\x01",
        b"p=tls-exporter,,\x01auth=Bearer abc\x01\x01",
        // RFC 7628 section 4.4 prints "user="; reported erratum 8564 says the GS2 attribute is "a=".
        b"n,user=x,\x01auth=Bearer abc\x01\x01",
        b"n,a=,\x01auth=Bearer abc\x01\x01",
        b"n,a=x=2X,\x01auth=Bearer abc\x01\x01",
        b"n,,\x01host=h\x01\x01",
        b"n,,\x01auth=Basic abc\x01\x01",
        b"n,,\x01auth=Bearer\x01\x01",
        b"n,,\x01auth=Bearer a b\x01\x01",
        b"n,,\x01auth=Bearer a\x01auth=Bearer b\x01\x01",
        b"n,,\x01auth=Bearer a\x01port=007\x01\x01",
        b"n,,\x01auth=Bearer a\x01port=65536\x01\x01",
        b"n,,\x01auth=Bearer a\x01host=a b\x01\x01",
        b"n,,\x01auth=Bearer a\x01k1=v\x01\x01",
        b"n,,\x01auth=Bearer a\x01\x01\x01",
        b"n,,\x01auth=Bearer a\x01k=\x00\x01\x01",
    ] {
        assert!(OAuthRequest::parse(bad).is_err(), "{bad:?}");
    }
    let mut many = b"n,,\x01".to_vec();
    many.extend(b"k=v\x01".repeat(17));
    many.extend(b"auth=Bearer a\x01\x01");
    assert!(matches!(OAuthRequest::parse(&many), Err(Error::TooLong(_))));
    assert!(matches!(
        OAuthRequest::parse(&vec![b'a'; MAX_OAUTH_MESSAGE + 1]),
        Err(Error::TooLong(_))
    ));
}

#[test]
fn oauthbearer_server_error_result_is_json_without_escapes() {
    let json = oauth_error_result("invalid_token", Some("example_scope"), None).unwrap();
    assert_eq!(
        json,
        br#"{"status":"invalid_token","scope":"example_scope"}"#
    );
    let json = oauth_error_result(
        "invalid_token",
        None,
        Some("https://example.com/.well-known/openid-config"),
    )
    .unwrap();
    assert_eq!(
        json,
        br#"{"status":"invalid_token","openid-configuration":"https://example.com/.well-known/openid-config"}"#
    );
    for bad in ["a\"b", "a\\b", "a\nb", "\u{e9}"] {
        assert!(oauth_error_result("x", Some(bad), None).is_err());
    }
    assert!(oauth_error_result("", None, None).is_err());
}

#[test]
fn xoauth2_client() {
    // The example of Google's "XOAUTH2 mechanism" page.
    let token = "ya29.vF9dft4qmTc2Nvb3RlckBhdHRhdmlzdGEuY29tCg";
    let client = || XOAuth2Client::new("someuser@example.com", token).unwrap();
    let mut c = client();
    assert_eq!(c.name(), "XOAUTH2");
    let first = c.initial_response().unwrap().unwrap();
    assert_eq!(
        base64::encode(first.as_bytes()),
        "dXNlcj1zb21ldXNlckBleGFtcGxlLmNvbQFhdXRoPUJlYXJlciB5YTI5LnZGOWRmdDRxbVRjMk52\
         YjNSbGNrQmhkSFJoZG1semRHRXVZMjl0Q2cBAQ=="
    );
    c.success(None).unwrap();

    // Without an initial response, the empty challenge is answered with the same message.
    let mut c = client();
    assert_eq!(c.respond(b"").unwrap().as_bytes(), first.as_bytes());

    // The error result is kept and answered empty, and a success after it is refused.
    let error = base64::decode(
        b"eyJzdGF0dXMiOiI0MDEiLCJzY2hlbWVzIjoiYmVhcmVyIG1hYyIsInNjb3BlIjoiaHR0cHM6Ly9t\
          YWlsLmdvb2dsZS5jb20vIn0K",
    )
    .unwrap();
    let mut c = client();
    c.initial_response().unwrap();
    assert!(c.server_error().is_none());
    assert_eq!(c.respond(&error).unwrap().as_bytes(), b"");
    assert_eq!(c.server_error(), Some(&error[..]));
    assert_eq!(c.success(None), Err(Error::Rejected));
    assert!(c.respond(&error).is_err());

    let mut c = client();
    c.initial_response().unwrap();
    assert_eq!(
        c.respond(&vec![b'x'; 8 * 1024 + 1]).err(),
        Some(Error::TooLong("error result"))
    );
    assert!(c.server_error().is_none());
    assert_eq!(c.success(None), Err(Error::Unexpected));
    // A challenge before anything was sent is no error result.
    let mut c = client();
    assert_eq!(c.respond(&error).err(), Some(Error::Unexpected));

    for bad in ["", "a\0", "a\r", "a\n", "a\u{1}auth=Bearer x"] {
        assert_eq!(
            XOAuth2Client::new(bad, token).err(),
            Some(Error::Value("user name"))
        );
    }
    for bad in ["", "a b", "a\u{1}", "a\r\n", "=", "a=b"] {
        assert_eq!(
            XOAuth2Client::new("u", bad).err(),
            Some(Error::Value("token"))
        );
    }
    assert!(XOAuth2Client::new(&"u".repeat(1025), token).is_err());
    assert!(XOAuth2Client::new("u", &"a".repeat(16 * 1024 + 1)).is_err());

    let mut c = client();
    assert!(!format!("{c:?}").contains("ya29"));
    let first = c.initial_response().unwrap().unwrap();
    assert!(!format!("{c:?} {first:?}").contains("ya29"));
}
