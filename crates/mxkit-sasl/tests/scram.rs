//! SCRAM, client and server, against the examples of RFC 5802 section 5 and RFC 7677 section 3.

use mxkit_core::base64;
use mxkit_sasl::{
    ChannelBinding, ClientMechanism, DEFAULT_MAX_ITERATIONS, Error, MAX_SCRAM_MESSAGE,
    MIN_ITERATIONS, ScramClient, ScramCredentials, ScramFailure, ScramHash, ScramMechanism,
    ScramServer,
};

struct Vector {
    hash: ScramHash,
    name: &'static str,
    client_nonce: &'static str,
    server_nonce: &'static str,
    salt: &'static str,
    client_first: &'static str,
    server_first: &'static str,
    client_final: &'static str,
    server_final: &'static str,
}

const SHA1: Vector = Vector {
    hash: ScramHash::Sha1,
    name: "SCRAM-SHA-1",
    client_nonce: "fyko+d2lbbFgONRv9qkxdawL",
    server_nonce: "3rfcNHYJY1ZVvWVs7j",
    salt: "QSXCR+Q6sek8bf92",
    client_first: "n,,n=user,r=fyko+d2lbbFgONRv9qkxdawL",
    server_first: "r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,s=QSXCR+Q6sek8bf92,i=4096",
    client_final: "c=biws,r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,p=v0X8v3Bz2T0CJGbJQyF0X+HI4Ts=",
    server_final: "v=rmF9pqV8S7suAoZWja4dJRkFsKQ=",
};

const SHA256: Vector = Vector {
    hash: ScramHash::Sha256,
    name: "SCRAM-SHA-256",
    client_nonce: "rOprNGfwEbeRWgbNEkqO",
    server_nonce: "%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0",
    salt: "W22ZaJ0SNY7soEsUEjb6gQ==",
    client_first: "n,,n=user,r=rOprNGfwEbeRWgbNEkqO",
    server_first: "r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096",
    client_final: "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ=",
    server_final: "v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=",
};

fn client(v: &Vector) -> ScramClient {
    ScramClient::new(v.hash, "user", "pencil", v.client_nonce).unwrap()
}

/// A client that has sent its final message.
fn waiting(v: &Vector) -> ScramClient {
    let mut c = client(v);
    c.initial_response().unwrap();
    c.respond(v.server_first.as_bytes()).unwrap();
    c
}

fn credentials(v: &Vector) -> ScramCredentials {
    let salt = base64::decode(v.salt.as_bytes()).unwrap();
    ScramCredentials::derive(v.hash, "pencil", &salt, 4096).unwrap()
}

fn server(v: &Vector) -> ScramServer {
    let mechanism = ScramMechanism::from_name(v.name).unwrap();
    ScramServer::new(mechanism, v.server_nonce).unwrap()
}

/// A server that has sent its first message.
fn asked(v: &Vector) -> ScramServer {
    let mut s = server(v);
    s.client_first(v.client_first.as_bytes()).unwrap();
    s.server_first(&credentials(v)).unwrap();
    s
}

fn client_exchange(v: &Vector) {
    let mut c = client(v);
    assert_eq!(c.name(), v.name);
    let first = c.initial_response().unwrap().unwrap();
    assert_eq!(first.as_bytes(), v.client_first.as_bytes());
    let last = c.respond(v.server_first.as_bytes()).unwrap();
    assert_eq!(last.as_bytes(), v.client_final.as_bytes());
    c.success(Some(v.server_final.as_bytes())).unwrap();

    // Without an initial response, and with the server's final message as a challenge.
    let mut c = client(v);
    let first = c.respond(b"").unwrap();
    assert_eq!(first.as_bytes(), v.client_first.as_bytes());
    c.respond(v.server_first.as_bytes()).unwrap();
    let empty = c.respond(v.server_final.as_bytes()).unwrap();
    assert_eq!(empty.as_bytes(), b"");
    c.success(None).unwrap();
}

fn server_exchange(v: &Vector) {
    let mut s = server(v);
    let identity = s.client_first(v.client_first.as_bytes()).unwrap();
    assert_eq!(identity.username, "user");
    assert_eq!(identity.authzid, None);
    let first = s.server_first(&credentials(v)).unwrap();
    assert_eq!(first, v.server_first.as_bytes());
    let last = s.client_final(v.client_final.as_bytes()).unwrap();
    assert_eq!(last, v.server_final.as_bytes());
    assert_eq!(
        s.client_final(v.client_final.as_bytes()),
        Err(Error::Unexpected)
    );
}

#[test]
fn scram_sha1_client_rfc5802_vector() {
    client_exchange(&SHA1);
}

#[test]
fn scram_sha256_client_rfc7677_vector() {
    client_exchange(&SHA256);
}

#[test]
fn scram_sha1_server_rfc5802_vector() {
    server_exchange(&SHA1);
}

#[test]
fn scram_sha256_server_rfc7677_vector() {
    server_exchange(&SHA256);
}

#[test]
fn stored_credentials_round_trip_without_the_password() {
    for v in [SHA1, SHA256] {
        let c = credentials(&v);
        let back = ScramCredentials::from_parts(
            v.hash,
            c.salt(),
            c.iterations(),
            c.stored_key(),
            c.server_key(),
        )
        .unwrap();
        let mut s = server(&v);
        s.client_first(v.client_first.as_bytes()).unwrap();
        s.server_first(&back).unwrap();
        assert_eq!(
            s.client_final(v.client_final.as_bytes()).unwrap(),
            v.server_final.as_bytes()
        );
        assert!(
            ScramCredentials::from_parts(v.hash, c.salt(), 4096, b"short", c.server_key()).is_err()
        );
    }
    let salt = [7u8; 16];
    assert_eq!(
        ScramCredentials::derive(ScramHash::Sha256, "p", &salt, 4095).unwrap_err(),
        Error::Iterations
    );
    assert!(ScramCredentials::derive(ScramHash::Sha256, "p", &salt[..1], 4096).is_err());
    assert!(ScramCredentials::derive(ScramHash::Sha256, "p\u{7}", &salt, 4096).is_err());
    let mut s = server(&SHA256);
    s.client_first(SHA256.client_first.as_bytes()).unwrap();
    assert!(matches!(
        s.server_first(&credentials(&SHA1)),
        Err(Error::Value(_))
    ));
}

#[test]
fn a_wrong_password_is_an_invalid_proof() {
    for v in [SHA1, SHA256] {
        let mut c = ScramClient::new(v.hash, "user", "Pencil", v.client_nonce).unwrap();
        c.initial_response().unwrap();
        let last = c.respond(v.server_first.as_bytes()).unwrap();
        let err = asked(&v).client_final(last.as_bytes()).unwrap_err();
        assert_eq!(err, Error::Scram(ScramFailure::InvalidProof));
        assert_eq!(err.scram_failure().as_str(), "invalid-proof");

        // A change to any octet of the proof is refused.
        let (head, proof) = v.client_final.rsplit_once(",p=").unwrap();
        let proof = base64::decode(proof.as_bytes()).unwrap();
        for i in 0..proof.len() {
            let mut bad = proof.clone();
            bad[i] ^= 1;
            let message = format!("{head},p={}", base64::encode(&bad));
            assert_eq!(
                asked(&v).client_final(message.as_bytes()),
                Err(Error::Scram(ScramFailure::InvalidProof))
            );
        }
        let message = format!("{head},p={}", base64::encode(&proof[1..]));
        assert!(asked(&v).client_final(message.as_bytes()).is_err());
    }
}

#[test]
fn success_without_the_server_signature_fails() {
    let v = &SHA256;
    assert_eq!(waiting(v).success(None), Err(Error::ServerSignature));
    assert_eq!(waiting(v).success(Some(b"")), Err(Error::ServerSignature));
    // Success claimed before the proof was even sent.
    let mut early = client(v);
    early.initial_response().unwrap();
    assert_eq!(early.success(None), Err(Error::ServerSignature));
    assert_eq!(
        client(v).success(Some(v.server_final.as_bytes())),
        Err(Error::ServerSignature)
    );
    // A wrong signature, in the outcome and as a challenge.
    let wrong = SHA1.server_final.as_bytes();
    assert_eq!(waiting(v).success(Some(wrong)), Err(Error::ServerSignature));
    let flipped = v.server_final.replace("v=6", "v=7");
    let mut c = waiting(v);
    assert_eq!(
        c.respond(flipped.as_bytes()).unwrap_err(),
        Error::ServerSignature
    );
    // It stays failed: the right message afterwards does not revive it.
    assert!(c.success(Some(v.server_final.as_bytes())).is_err());
    assert!(c.respond(v.server_final.as_bytes()).is_err());
    assert_eq!(
        waiting(v).success(Some(b"e=invalid-proof")),
        Err(Error::ServerError(ScramFailure::InvalidProof))
    );
    assert_eq!(
        waiting(v).respond(b"e=something-new").unwrap_err(),
        Error::ServerError(ScramFailure::Other)
    );
}

#[test]
fn iteration_count_bounds() {
    let v = &SHA256;
    let answer = |i: &str, bounds: Option<(u32, u32)>| {
        let mut c = client(v);
        if let Some((min, max)) = bounds {
            c = c.iteration_bounds(min, max).unwrap();
        }
        c.initial_response().unwrap();
        let first = v.server_first.replace("i=4096", &format!("i={i}"));
        c.respond(first.as_bytes()).map(|_| ())
    };
    assert_eq!(answer("4096", None), Ok(()));
    assert_eq!(answer("4095", None), Err(Error::Iterations));
    assert_eq!(answer("1", None), Err(Error::Iterations));
    let above = (DEFAULT_MAX_ITERATIONS + 1).to_string();
    assert_eq!(answer(&above, None), Err(Error::Iterations));
    // These would run for hours, or wrap, if they were not refused first.
    assert_eq!(answer("4294967295", None), Err(Error::Iterations));
    assert_eq!(answer("4294971392", None), Err(Error::Iterations));
    for bad in ["0", "04096", "+4096", "-1", "", "4096x", " 4096"] {
        assert!(
            matches!(answer(bad, None), Err(Error::Syntax(_))),
            "{bad:?}"
        );
    }
    assert_eq!(answer("1", Some((1, 10))), Ok(()));
    assert_eq!(answer("11", Some((1, 10))), Err(Error::Iterations));
    assert!(client(v).iteration_bounds(0, 10).is_err());
    assert!(client(v).iteration_bounds(11, 10).is_err());
}

#[test]
fn the_nonce_must_extend_and_then_repeat() {
    let v = &SHA256;
    for nonce in [
        String::from("rOprNGfwEbeRWgbNEkqO"),
        String::from("rOprNGfwEbeRWgbNEkqXabc"),
        String::from("abc"),
        format!("{}{}", v.client_nonce, "a".repeat(257)),
        format!("{} x", v.client_nonce),
    ] {
        let mut c = client(v);
        c.initial_response().unwrap();
        let first = format!("r={nonce},s={},i=4096", v.salt);
        assert_eq!(
            c.respond(first.as_bytes()).unwrap_err(),
            Error::Nonce,
            "{nonce}"
        );
    }
    let changed = v.client_final.replace("$k0,p=", "$k1,p=");
    assert_eq!(asked(v).client_final(changed.as_bytes()), Err(Error::Nonce));
}

#[test]
fn caller_values_are_checked() {
    let nonce = "0123456789abcdef";
    for bad in [
        "", "a\0", "a\r\n", "a\tb", "a\u{7f}",
        // Nothing left after mapping, a right-to-left string ending in a digit, a private use code point.
        "\u{ad}", "\u{627}1", "\u{e000}",
    ] {
        assert!(
            matches!(
                ScramClient::new(ScramHash::Sha256, bad, "p", nonce),
                Err(Error::Value("user name"))
            ),
            "{bad:?}"
        );
        assert!(matches!(
            ScramClient::new(ScramHash::Sha256, "u", bad, nonce),
            Err(Error::Value("password"))
        ));
    }
    let long = "a".repeat(2000);
    assert!(ScramClient::new(ScramHash::Sha256, &long, "p", nonce).is_err());
    let mechanism = ScramMechanism::from_name("SCRAM-SHA-1").unwrap();
    for bad in [
        "",
        "short",
        "0123456789abcde,",
        "0123456789abcde ",
        "0123456789abcde\n",
    ] {
        assert!(ScramClient::new(ScramHash::Sha256, "u", "p", bad).is_err());
        assert!(ScramServer::new(mechanism, bad).is_err());
    }
    let c = || ScramClient::new(ScramHash::Sha256, "u", "p", nonce).unwrap();
    for bad in ["", "a\0", "a\r", "a\n"] {
        assert!(c().authzid(bad).is_err());
    }
    for (kind, data) in [("", &b"x"[..]), ("a,b", b"x"), ("tls-exporter", b"")] {
        assert!(
            c().channel_binding(ChannelBinding::Bound { kind, data })
                .is_err()
        );
    }
    assert!(ScramMechanism::from_name("scram-sha-256").is_none());
}

#[test]
fn names_are_quoted_and_unquoted() {
    let mut c = ScramClient::new(ScramHash::Sha256, "a,b=c", "p w", SHA256.client_nonce)
        .unwrap()
        .authzid("d,e=f")
        .unwrap();
    let first = c.initial_response().unwrap().unwrap();
    assert_eq!(
        first.as_bytes(),
        b"n,a=d=2Ce=3Df,n=a=2Cb=3Dc,r=rOprNGfwEbeRWgbNEkqO"
    );
    let identity = server(&SHA256).client_first(first.as_bytes()).unwrap();
    assert_eq!(identity.username, "a,b=c");
    assert_eq!(identity.authzid.as_deref(), Some("d,e=f"));
}

/// Drive a client and a server against each other; the result is the server's verdict.
fn converse(mut c: ScramClient, mut s: ScramServer) -> Result<(), Error> {
    let first = c.initial_response().unwrap().unwrap();
    s.client_first(first.as_bytes())?;
    let creds = ScramCredentials::derive(ScramHash::Sha256, "pencil", b"saltsalt", 4096).unwrap();
    let challenge = s.server_first(&creds)?;
    let response = c.respond(&challenge).unwrap();
    let last = s.client_final(response.as_bytes())?;
    c.success(Some(&last))
}

#[test]
fn channel_binding_is_checked_both_ways() {
    let c = |binding| {
        ScramClient::new(ScramHash::Sha256, "user", "pencil", SHA256.client_nonce)
            .unwrap()
            .channel_binding(binding)
            .unwrap()
    };
    let s = |name: &str, bindings: &[(&str, &[u8])]| {
        let mechanism = ScramMechanism::from_name(name).unwrap();
        let mut s = ScramServer::new(mechanism, SHA256.server_nonce).unwrap();
        for (kind, data) in bindings {
            s = s.channel_binding(kind, data).unwrap();
        }
        s
    };
    let bound = ChannelBinding::Bound {
        kind: "tls-exporter",
        data: b"exported",
    };
    let have: &[(&str, &[u8])] = &[
        ("tls-server-end-point", b"cert"),
        ("tls-exporter", b"exported"),
    ];
    assert_eq!(c(bound).name(), "SCRAM-SHA-256-PLUS");
    let mut shown = c(bound);
    let first = shown.initial_response().unwrap().unwrap();
    assert!(first.as_bytes().starts_with(b"p=tls-exporter,,n=user,"));

    assert_eq!(converse(c(bound), s("SCRAM-SHA-256-PLUS", have)), Ok(()));
    assert_eq!(
        converse(c(ChannelBinding::Unsupported), s("SCRAM-SHA-256", have)),
        Ok(())
    );
    assert_eq!(
        converse(c(ChannelBinding::NotOffered), s("SCRAM-SHA-256", &[])),
        Ok(())
    );
    let refused = |f| Err(Error::Scram(f));
    // The downgrade of RFC 5802 section 6: -PLUS removed from the list on the way.
    assert_eq!(
        converse(c(ChannelBinding::NotOffered), s("SCRAM-SHA-256", have)),
        refused(ScramFailure::ServerDoesSupportChannelBinding)
    );
    // Another TLS connection underneath.
    let other: &[(&str, &[u8])] = &[("tls-exporter", b"other")];
    assert_eq!(
        converse(c(bound), s("SCRAM-SHA-256-PLUS", other)),
        refused(ScramFailure::ChannelBindingsDontMatch)
    );
    assert_eq!(
        converse(c(bound), s("SCRAM-SHA-256-PLUS", &[("tls-unique", b"x")])),
        refused(ScramFailure::UnsupportedChannelBindingType)
    );
    assert_eq!(
        converse(c(bound), s("SCRAM-SHA-256-PLUS", &[])),
        refused(ScramFailure::ChannelBindingNotSupported)
    );
    assert_eq!(
        converse(c(bound), s("SCRAM-SHA-256", have)),
        refused(ScramFailure::ChannelBindingNotSupported)
    );
    assert_eq!(
        converse(
            c(ChannelBinding::Unsupported),
            s("SCRAM-SHA-256-PLUS", have)
        ),
        refused(ScramFailure::ChannelBindingsDontMatch)
    );
}

#[test]
fn extensions_are_ignored_and_mandatory_ones_refused() {
    let v = &SHA256;
    let mandatory = Error::Scram(ScramFailure::ExtensionsNotSupported);
    let mut c = client(v);
    c.initial_response().unwrap();
    let first = format!("m=x,{}", v.server_first);
    assert_eq!(c.respond(first.as_bytes()).unwrap_err(), mandatory);
    assert_eq!(
        server(v).client_first(b"n,,m=x,n=user,r=abc"),
        Err(mandatory)
    );
    // An unknown optional extension is accepted.
    assert!(server(v).client_first(b"n,,n=user,r=abc,x=1").is_ok());
    let mut c = client(v);
    c.initial_response().unwrap();
    let first = format!("{},x=1", v.server_first);
    assert!(c.respond(first.as_bytes()).is_ok());
    // It is part of what is signed, so the RFC's signature no longer matches.
    assert_eq!(
        c.success(Some(v.server_final.as_bytes())),
        Err(Error::ServerSignature)
    );
    let last = format!("{},x=1", v.server_final);
    waiting(v).success(Some(last.as_bytes())).unwrap();
    for bad in [",", ",x", ",x=", ",1=2"] {
        let last = format!("{}{bad}", v.server_final);
        assert!(waiting(v).success(Some(last.as_bytes())).is_err(), "{bad}");
    }
}

#[test]
fn malformed_and_truncated_messages_are_refused() {
    let v = &SHA256;
    let cut = |text: &str, n: usize| text.as_bytes()[..n].to_vec();
    for n in 0..v.server_first.len() {
        let mut c = client(v);
        c.initial_response().unwrap();
        // A cut inside the iteration count still parses, and then the count is too small.
        assert!(c.respond(&cut(v.server_first, n)).is_err(), "{n}");
    }
    for n in 0..v.server_final.len() {
        assert!(waiting(v).success(Some(&cut(v.server_final, n))).is_err());
    }
    for n in 0..v.client_first.len() {
        let got = server(v).client_first(&cut(v.client_first, n));
        // A shorter nonce is still a well-formed first message.
        let well_formed = n > v.client_first.find(",r=").unwrap() + 3;
        assert_eq!(got.is_ok(), well_formed, "{n}");
    }
    for n in 0..v.client_final.len() {
        assert!(asked(v).client_final(&cut(v.client_final, n)).is_err());
    }
    for bad in [
        "n=user,r=abc",
        "F,n,,n=user,r=abc",
        "x,,n=user,r=abc",
        "n,x,n=user,r=abc",
        "n,a=,n=user,r=abc",
        "n,,r=abc,n=user",
        "n,,n=us=er,r=abc",
        "n,,n=,r=abc",
        "n,,n=user,r=",
        "n,,n=user,r=a b",
        "n,,n=user\r\n,r=abc",
        "n,,n=user,r=abc\0",
    ] {
        assert!(server(v).client_first(bad.as_bytes()).is_err(), "{bad:?}");
    }
    let huge = vec![b'a'; MAX_SCRAM_MESSAGE + 1];
    assert!(matches!(
        server(v).client_first(&huge),
        Err(Error::TooLong(_))
    ));
    let mut c = client(v);
    c.initial_response().unwrap();
    assert!(matches!(c.respond(&huge), Err(Error::TooLong(_))));
    // A salt over the limit, and one under it (erratum 2652).
    for salt in [
        base64::encode(&[0; 1026]),
        base64::encode(&[0; 1]),
        String::new(),
    ] {
        let mut c = client(v);
        c.initial_response().unwrap();
        let first = v.server_first.replace(v.salt, &salt);
        assert!(c.respond(first.as_bytes()).is_err());
    }
}

#[test]
fn debug_and_errors_hold_no_secret() {
    let v = &SHA1;
    let mut c = client(v);
    assert!(!format!("{c:?}").contains("pencil"));
    c.initial_response().unwrap();
    let last = c.respond(v.server_first.as_bytes()).unwrap();
    assert!(!format!("{last:?}").contains("v0X8"));
    let creds = credentials(v);
    let shown = format!("{creds:?}");
    assert!(!shown.contains("stored_key") && !shown.contains("salt"));
    let shown = format!("{:?}{c:?}", asked(v));
    assert!(!shown.contains("pencil") && !shown.contains("v0X8"));
}

#[test]
fn scram_decoy_credentials() {
    let secret = b"0123456789abcdef";
    let decoy = |name: &str| ScramCredentials::decoy(ScramHash::Sha256, secret, name, 16, 4096);
    let alice = decoy("alice").unwrap();
    assert_eq!(alice.salt().len(), 16);
    assert_eq!(alice.iterations(), 4096);
    // Stable for one name, different between names, secrets and hashes.
    assert_eq!(decoy("alice").unwrap().salt(), alice.salt());
    assert_ne!(decoy("bob").unwrap().salt(), alice.salt());
    let other = ScramCredentials::decoy(ScramHash::Sha256, b"fedcba9876543210", "alice", 16, 4096);
    assert_ne!(other.unwrap().salt(), alice.salt());
    let sha1 = ScramCredentials::decoy(ScramHash::Sha1, secret, "alice", 16, 4096).unwrap();
    assert_ne!(sha1.salt(), alice.salt());
    assert_eq!(sha1.stored_key().len(), 20);
    assert_eq!(alice.stored_key().len(), 32);
    assert_ne!(alice.stored_key(), alice.server_key());
    // A salt longer than one hash does not repeat itself.
    let long = ScramCredentials::decoy(ScramHash::Sha1, secret, "alice", 1024, 1).unwrap();
    assert_eq!(long.salt().len(), 1024);
    assert_ne!(long.salt()[..20], long.salt()[20..40]);

    // The exchange runs like any other and ends in invalid-proof, whatever password is tried.
    let mechanism = ScramMechanism::from_name("SCRAM-SHA-256").unwrap();
    for password in ["pencil", "alice", "0123456789abcdef"] {
        let nonce = "rOprNGfwEbeRWgbNEkqO";
        let mut client = ScramClient::new(ScramHash::Sha256, "alice", password, nonce).unwrap();
        let mut server = ScramServer::new(mechanism, "%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0").unwrap();
        let first = client.initial_response().unwrap().unwrap();
        let identity = server.client_first(first.as_bytes()).unwrap();
        let asked = server
            .server_first(&decoy(&identity.username).unwrap())
            .unwrap();
        let last = client.respond(&asked).unwrap();
        assert_eq!(
            server.client_final(last.as_bytes()),
            Err(Error::Scram(ScramFailure::InvalidProof))
        );
    }

    let refused = |secret: &[u8], salt, iterations| {
        ScramCredentials::decoy(ScramHash::Sha1, secret, "a", salt, iterations).unwrap_err()
    };
    assert_eq!(refused(b"short", 16, 4096), Error::Value("decoy secret"));
    assert_eq!(refused(secret, 1, 4096), Error::Value("salt"));
    assert_eq!(refused(secret, 1025, 4096), Error::Value("salt"));
    assert_eq!(refused(secret, 16, 0), Error::Iterations);
    assert_eq!(
        refused(secret, 16, DEFAULT_MAX_ITERATIONS + 1),
        Error::Iterations
    );
    let shown = format!("{alice:?}");
    assert!(
        !shown.contains("alice") && !shown.contains("salt"),
        "{shown}"
    );
}

/// Run the exchange with a server that holds `credentials`, and give the name it read.
fn named(mut c: ScramClient, credentials: &ScramCredentials) -> Result<String, Error> {
    let mechanism = ScramMechanism::from_name("SCRAM-SHA-256").unwrap();
    let mut s = ScramServer::new(mechanism, SHA256.server_nonce).unwrap();
    let first = c.initial_response()?.unwrap();
    let identity = s.client_first(first.as_bytes())?;
    let challenge = s.server_first(credentials)?;
    let last = c.respond(&challenge)?;
    let outcome = s.client_final(last.as_bytes())?;
    c.success(Some(&outcome))?;
    Ok(identity.username)
}

#[test]
fn scram_non_ascii() {
    let nonce = SHA256.client_nonce;
    let client = |name: &str, password: &str| {
        ScramClient::new(ScramHash::Sha256, name, password, nonce).unwrap()
    };
    let derive = |password: &str| {
        ScramCredentials::derive(ScramHash::Sha256, password, b"saltsalt", MIN_ITERATIONS).unwrap()
    };
    // RFC 4013 section 3: U+2168 prepares to IX, a soft hyphen to nothing, U+00AA to a.
    let nine = derive("\u{2168}");
    assert_eq!(nine.stored_key(), derive("IX").stored_key());
    assert_eq!(nine.stored_key(), derive("I\u{ad}X").stored_key());
    assert_ne!(nine.stored_key(), derive("ix").stored_key());
    assert_eq!(named(client("\u{aa}", "I\u{ad}X"), &nine).unwrap(), "a");

    // Composed and decomposed spellings are one password, and UTF-8 is what is hashed and sent.
    let composed = derive("p\u{e4}ss\u{a0}word");
    assert_eq!(
        composed.stored_key(),
        derive("pa\u{308}ss word").stored_key()
    );
    let mut c = client("Jose\u{301}", "pa\u{308}ss word");
    let first = c.initial_response().unwrap().unwrap();
    assert_eq!(
        first.as_bytes(),
        format!("n,,n=Jos\u{e9},r={nonce}").as_bytes()
    );
    assert_eq!(
        named(client("Jose\u{301}", "pa\u{308}ss word"), &composed).unwrap(),
        "Jos\u{e9}"
    );
    assert!(matches!(
        named(client("u", "pass word"), &composed),
        Err(Error::Scram(ScramFailure::InvalidProof))
    ));

    // The server prepares a name for lookup and hashes it as it was received (RFC 5802 section 5.1).
    let mechanism = ScramMechanism::from_name("SCRAM-SHA-256").unwrap();
    let mut s = ScramServer::new(mechanism, SHA256.server_nonce).unwrap();
    let identity = s
        .client_first(format!("n,,n=I\u{ad}X,r={nonce}").as_bytes())
        .unwrap();
    assert_eq!(identity.username, "IX");
    for bad in ["\u{ad}", "\u{7}", "\u{627}1", "a\u{202e}"] {
        let mut s = ScramServer::new(mechanism, SHA256.server_nonce).unwrap();
        assert_eq!(
            s.client_first(format!("n,,n={bad},r={nonce}").as_bytes()),
            Err(Error::Scram(ScramFailure::InvalidUsernameEncoding)),
            "{bad:?}"
        );
    }

    // A name is a query, where a code point Unicode 3.2 does not assign passes; a password is a stored string.
    assert!(ScramClient::new(ScramHash::Sha256, "a\u{1f600}", "p", nonce).is_ok());
    assert_eq!(
        ScramClient::new(ScramHash::Sha256, "u", "a\u{1f600}", nonce).err(),
        Some(Error::Value("password"))
    );
    assert!(
        ScramCredentials::derive(ScramHash::Sha256, "a\u{1f600}", b"saltsalt", MIN_ITERATIONS)
            .is_err()
    );

    // U+FDFA prepares to eighteen characters: the bound holds for what comes out, too.
    assert_eq!(
        ScramClient::new(ScramHash::Sha256, "u", &"\u{fdfa}".repeat(300), nonce).err(),
        Some(Error::TooLong("password"))
    );
}
