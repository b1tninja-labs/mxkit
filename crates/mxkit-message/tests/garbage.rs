//! Deterministic garbage through every reader: none may panic.

use mxkit_message::address::{parse_address, parse_address_list};
use mxkit_message::charset::Charset;
use mxkit_message::date::parse_date_time;
use mxkit_message::encoded_word::{decode_comment, decode_phrase, decode_unstructured, encode};
use mxkit_message::header::{HeaderReader, Limits, Text, parse, write_field};
use mxkit_message::id::{parse_message_id, parse_message_ids};
use mxkit_message::mime::{ContentType, Disposition, compose_content_type};
use mxkit_message::multipart::{Entity, EntityLimits, compose, split};
use mxkit_message::occurrence::check_occurrences;
use mxkit_message::structured::ListLimits;
use mxkit_message::transfer::{TransferEncoding, decode_base64, decode_quoted_printable};

const PIECES: &[&[u8]] = &[
    b"\r\n",
    b"\r",
    b"\n",
    b" ",
    b"\t",
    b":",
    b";",
    b"=",
    b"?",
    b"*",
    b"'",
    b"%",
    b"\"",
    b"\\",
    b"<",
    b">",
    b"@",
    b",",
    b".",
    b"[",
    b"]",
    b"(",
    b")",
    b"/",
    b"-",
    b"+",
    b"Jan ",
    b"Mon",
    b"1997",
    b"09:55",
    b"From: ",
    b"_",
    b"--",
    b"--b",
    b"0",
    b"1",
    b"a",
    b"b",
    b"q",
    b"=?",
    b"?=",
    b"utf-8",
    b"C3",
    b"\xff",
    b"\x80",
    b"\0",
    b"Content-Type: ",
    b"multipart/mixed; boundary=b",
    b"Content-Transfer-Encoding: ",
];

#[test]
fn no_input_panics() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % n as u64).unwrap()
    };
    let small = Limits {
        max_line: 40,
        max_section: 120,
        max_fields: 4,
    };
    for _ in 0..20_000 {
        let mut input = Vec::new();
        for _ in 0..next(40) {
            input.extend_from_slice(PIECES[next(PIECES.len())]);
        }
        let _ = parse(&input, &small);
        let mut reader = HeaderReader::new(small);
        let cut = next(input.len() + 1);
        reader.push(&input[..cut]);
        let _ = reader.poll();
        reader.push(&input[cut..]);
        let _ = reader.poll();
        let _ = reader.take_rest();

        let _ = ContentType::parse(&input);
        let _ = Disposition::parse(&input).map(|d| d.file_name());
        let _ = ContentType::parse(&[b"a/b;".as_slice(), &input].concat());
        let _ = TransferEncoding::parse(&input);
        let _ = decode_quoted_printable(&input);
        let _ = decode_base64(&input);
        let _ = decode_unstructured(&input);
        let _ = decode_comment(&input);
        let _ = decode_phrase(&input);
        let _ = parse_address_list(&input, &ListLimits::default());
        let _ = parse_address(&input, &ListLimits::default());
        let _ = parse_date_time(&input);
        let _ = parse_date_time(&[b"1 Jan 2021 ".as_slice(), &input].concat());
        let _ = parse_message_id(&input, &ListLimits::default());
        let _ = parse_message_ids(&input, &ListLimits::default());
        if let Ok((header, _)) = parse(&input, &Limits::default()) {
            let _ = check_occurrences(&header);
        }
        let _ = split(&input, "b", 3);
        let _ = Entity::parse(&input, &EntityLimits::default());
        let multi = [
            b"Content-Type: multipart/mixed; boundary=b\r\n\r\n".as_slice(),
            &input,
        ]
        .concat();
        let _ = Entity::parse(&multi, &EntityLimits::default());
        let _ = Entity::parse_with_messages(&input, &EntityLimits::default());
        let wrapped = [b"Content-Type: message/rfc822\r\n\r\n".as_slice(), &multi].concat();
        let _ = Entity::parse_with_messages(&wrapped, &EntityLimits::default());
        if let Ok(body) = compose(&[&input, &input], "b") {
            assert_eq!(split(&body, "b", 2).map(|m| m.parts.len()), Ok(2));
        }

        let text = String::from_utf8_lossy(&input);
        let _ = write_field(&mut Vec::new(), "X", &text, Text::Utf8);
        let _ = encode(&text, Charset::Utf8);
        if let Ok(body) = compose_content_type("a/b", &[("name", &text)]) {
            let read = ContentType::parse(body.as_bytes()).unwrap();
            assert_eq!(read.parameters.get("name").unwrap().value, text.as_bytes());
        }
    }
}
