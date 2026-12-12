//! Content transfer encodings.

use mailkit_message::transfer::{
    QpMode, TransferEncoding, UnknownEncoding, decode_base64, decode_quoted_printable,
    encode_base64, encode_quoted_printable,
};

#[test]
fn mechanisms_are_case_insensitive_tokens() {
    let parse = |s: &str| TransferEncoding::parse(s.as_bytes()).unwrap();
    assert_eq!(parse("BaSe64"), TransferEncoding::Base64);
    assert_eq!(
        parse(" Quoted-Printable (text)"),
        TransferEncoding::QuotedPrintable
    );
    for identity in ["7BIT", "8bit", "binary"] {
        assert!(parse(identity).is_identity());
    }
    assert_eq!(parse("x-mine"), TransferEncoding::Other("x-mine".into()));
    assert_eq!(parse("x-mine").decode(b""), Err(UnknownEncoding));
    assert_eq!(TransferEncoding::default(), TransferEncoding::SevenBit);
    assert!(TransferEncoding::parse(b"base64 7bit").is_err());
    assert!(TransferEncoding::parse(b"").is_err());
}

#[test]
fn quoted_printable_soft_line_breaks() {
    // RFC 2045 section 6.7.
    let encoded = b"Now's the time =\r\nfor all folk to come=\r\n to the aid of their country.";
    let decoded = decode_quoted_printable(encoded);
    assert_eq!(
        decoded.data,
        b"Now's the time for all folk to come to the aid of their country."
    );
    assert!(!decoded.damaged);
}

#[test]
fn quoted_printable_decoding() {
    let good = decode_quoted_printable(b"a=3Db=0C \t \r\nc=  \r\nd\r\n");
    assert_eq!(good.data, b"a=b\x0c\r\ncd\r\n");
    assert!(!good.damaged);
    for (input, output) in [
        (&b"=e9"[..], &b"\xe9"[..]),
        (b"a=XY", b"a=XY"),
        (b"a=4", b"a=4"),
        (b"a=", b"a"),
        (b"a\nb", b"a\nb"),
        (b"a\rb", b"a\rb"),
        (b"a\0\x80", b"a\0\x80"),
    ] {
        let decoded = decode_quoted_printable(input);
        assert_eq!(decoded.data, output, "{input:?}");
        assert!(decoded.damaged, "{input:?}");
    }
    assert!(decode_quoted_printable(&[b'a'; 77]).damaged);
    assert!(!decode_quoted_printable(&[b'a'; 76]).damaged);
}

#[test]
fn quoted_printable_encoding() {
    assert_eq!(
        encode_quoted_printable(b"a=b \r\nc\t", QpMode::Text),
        b"a=3Db=20\r\nc=09"
    );
    assert_eq!(
        encode_quoted_printable(b"a\r\nb", QpMode::Binary),
        b"a=0D=0Ab"
    );
    assert_eq!(
        encode_quoted_printable(b"a\nb\r", QpMode::Text),
        b"a=0Ab=0D"
    );
    let line = [b'x'; 76];
    assert_eq!(encode_quoted_printable(&line, QpMode::Text), line);
    let longer = encode_quoted_printable(&[b'x'; 77], QpMode::Text);
    assert_eq!(longer, [&line[..75], b"=\r\n", b"xx"].concat());
}

#[test]
fn round_trips() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let alphabet = b"a \t\r\n=.-_\0\xff\x80Z";
    for length in 0..600 {
        let data: Vec<u8> = (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                alphabet[usize::try_from(state % alphabet.len() as u64).unwrap()]
            })
            .collect();
        for mode in [QpMode::Text, QpMode::Binary] {
            let encoded = encode_quoted_printable(&data, mode);
            let decoded = decode_quoted_printable(&encoded);
            assert_eq!(decoded.data, data, "{mode:?} {data:?}");
            assert!(!decoded.damaged, "{mode:?} {data:?}");
            for line in encoded.split(|&b| b == b'\n') {
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                assert!(line.len() <= 76);
                assert!(!matches!(line.last(), Some(b' ' | b'\t')));
                assert!(line.iter().all(|&b| b == b'\t' || (32..=126).contains(&b)));
            }
        }
        let encoded = encode_base64(&data);
        assert!(encoded.split(|&b| b == b'\n').all(|line| line.len() <= 77));
        let decoded = decode_base64(&encoded);
        assert_eq!(decoded.data, data);
        assert!(!decoded.damaged);
    }
}

#[test]
fn base64_bodies() {
    let decoded = decode_base64(b"TWFu\r\n IHdv cms=\r\n");
    assert_eq!(decoded.data, b"Man work");
    assert!(!decoded.damaged);
    for (input, output) in [
        (&b"TW!Fu"[..], &b"Man"[..]),
        (b"TWE", b"Ma"),
        // The first pad ends the data.
        (b"YQ==Yg==", b"a"),
        (b"====", b""),
    ] {
        let decoded = decode_base64(input);
        assert_eq!(decoded.data, output, "{input:?}");
        assert!(decoded.damaged, "{input:?}");
    }
}
