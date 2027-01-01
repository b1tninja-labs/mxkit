//! No input makes any reader panic.

use mxkit::sasl::{
    ClientMechanism, CramMd5Client, LoginClient, OAuthBearerClient, OAuthRequest, PlainRequest,
    ScramClient, ScramCredentials, ScramHash, ScramMechanism, ScramServer, Selector, XOAuth2Client,
    anonymous_trace, external_authzid, saslprep_query, saslprep_stored,
};

struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }
}

/// Random splices of the tokens the grammars are made of, so that the sweep gets past the first check.
fn garbage(rng: &mut XorShift) -> Vec<u8> {
    const PIECES: &[&[u8]] = &[
        b"n",
        b"y",
        b"p=",
        b",",
        b"=",
        b"a=",
        b"n=",
        b"r=",
        b"s=",
        b"i=",
        b"c=",
        b"v=",
        b"e=",
        b"m=",
        b"4096",
        b"=2C",
        b"=3D",
        b"\x01",
        b"\x01\x01",
        b"\0",
        b"\r\n",
        b"auth=",
        b"Bearer ",
        b"host=",
        b"port=",
        b"abc",
        b"QUJD",
        b"\xff",
        b"\xc3\xa9",
        b" ",
    ];
    let mut out = Vec::new();
    for _ in 0..rng.below(14) {
        out.extend_from_slice(PIECES[rng.below(PIECES.len())]);
    }
    out
}

#[test]
fn garbage_never_panics() {
    let mut rng = XorShift(0x2545_f491_4f6c_dd1d);
    let mechanism = ScramMechanism::from_name("SCRAM-SHA-1").unwrap();
    let nonce = "rOprNGfwEbeRWgbNEkqO";
    let creds = ScramCredentials::derive(ScramHash::Sha1, "pencil", b"saltsalt", 4096).unwrap();
    for _ in 0..4000 {
        let input = garbage(&mut rng);
        let _ = PlainRequest::parse(&input);
        let _ = external_authzid(&input);
        let _ = anonymous_trace(&input);
        let names = String::from_utf8_lossy(&input);
        let everything = Selector::new().tls().channel_binding().password();
        let _ = everything.select(names.split(','));
        let _ = OAuthRequest::parse(&input);
        let mut framed = b"n,,\x01".to_vec();
        framed.extend_from_slice(&input);
        framed.extend_from_slice(b"\x01\x01");
        let _ = OAuthRequest::parse(&framed);

        let mut oauth = OAuthBearerClient::new("abc", "", None).unwrap();
        let _ = oauth.respond(&input);
        let _ = oauth.respond(&input);
        let _ = oauth.success(Some(&input));

        let text = String::from_utf8_lossy(&input);
        let mut xoauth = XOAuth2Client::new("u", "abc").unwrap();
        let _ = xoauth.initial_response();
        let _ = xoauth.respond(&input);
        let _ = xoauth.success(Some(&input));
        let _ = XOAuth2Client::new(&text, &text);
        if let Ok(mut login) = LoginClient::new(&text, &text) {
            let _ = login.respond(&input);
            let _ = login.success(Some(&input));
        }
        let mut cram = CramMd5Client::new("u", "p").unwrap();
        let _ = cram.respond(&input);
        let _ = cram.success(Some(&input));
        if let Ok(mut cram) = CramMd5Client::new(&text, &text) {
            let mut framed = b"<".to_vec();
            framed.extend_from_slice(&input);
            framed.extend_from_slice(b"@h>");
            let _ = cram.respond(&framed);
        }

        // Any code points at all, the tables' own among them; what is stored prepares to itself.
        let points: String = (0..rng.below(12))
            .filter_map(|_| {
                let plane = [0x80, 0x700, 0x3400, 0x1_1000, 0x11_0000][rng.below(5)];
                char::from_u32(u32::try_from(rng.below(plane)).unwrap())
            })
            .collect();
        let _ = saslprep_query(&points);
        let _ = saslprep_query(&text);
        if let Ok(once) = saslprep_stored(&points) {
            let once = std::str::from_utf8(once.as_bytes()).unwrap();
            assert_eq!(saslprep_stored(once).unwrap().as_bytes(), once.as_bytes());
        }

        let mut client = ScramClient::new(ScramHash::Sha1, "user", "pencil", nonce).unwrap();
        client.initial_response().unwrap();
        let mut first = format!("r={nonce}x,").into_bytes();
        first.extend_from_slice(&input);
        let _ = client.respond(&first);
        let _ = client.success(Some(&input));

        let mut server = ScramServer::new(mechanism, nonce).unwrap();
        let _ = server.client_first(&input);
        let mut server = ScramServer::new(mechanism, nonce).unwrap();
        server.client_first(b"n,,n=user,r=abc").unwrap();
        server.server_first(&creds).unwrap();
        let mut last = format!("c=biws,r=abc{nonce},").into_bytes();
        last.extend_from_slice(&input);
        assert!(server.client_final(&last).is_err());
    }
}
