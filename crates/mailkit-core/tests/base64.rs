//! Base64 against the test vectors of RFC 4648 section 10.

use mailkit_core::base64::{decode, decode_lenient, encode};

const VECTORS: [(&str, &str); 7] = [
    ("", ""),
    ("f", "Zg=="),
    ("fo", "Zm8="),
    ("foo", "Zm9v"),
    ("foob", "Zm9vYg=="),
    ("fooba", "Zm9vYmE="),
    ("foobar", "Zm9vYmFy"),
];

#[test]
fn rfc4648_vectors_both_ways() {
    for (plain, coded) in VECTORS {
        assert_eq!(encode(plain.as_bytes()), coded);
        assert_eq!(decode(coded.as_bytes()).unwrap(), plain.as_bytes());
        assert_eq!(decode_lenient(coded.as_bytes()), plain.as_bytes());
    }
    let all: Vec<u8> = (0..=255).collect();
    assert_eq!(decode(encode(&all).as_bytes()).unwrap(), all);
}

#[test]
fn strict_decoding_refuses_what_is_not_canonical() {
    for bad in [
        "Zg=", "Zg", "Zh==", "Zm9=", "Z===", "====", "Zg==Zg==", "Zm 9", "Zm9v\r\n",
    ] {
        assert!(decode(bad.as_bytes()).is_err(), "{bad:?}");
    }
}

#[test]
fn lenient_decoding_skips_what_is_outside_the_alphabet() {
    assert_eq!(decode_lenient(b"Zm9v\r\nYm Fy!\r\n"), b"foobar");
    assert_eq!(decode_lenient(b"Zg"), b"f");
    assert_eq!(decode_lenient(b"Z"), b"");
}
