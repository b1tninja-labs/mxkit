//! No input makes any reader panic.

use mxkit_sasl::{
    ClientMechanism, OAuthBearerClient, OAuthRequest, PlainRequest, ScramClient, ScramCredentials,
    ScramHash, ScramMechanism, ScramServer, Selector, anonymous_trace, external_authzid,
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
