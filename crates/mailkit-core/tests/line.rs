//! `LineBuffer` against the line rule of RFC 5321 section 2.3.8.

use mailkit_core::{LineBuffer, LineError};

fn lines(chunks: &[&[u8]], limit: usize) -> Result<Vec<Vec<u8>>, LineError> {
    let mut buffer = LineBuffer::new();
    let mut out = Vec::new();
    for chunk in chunks {
        buffer.push(chunk);
        while let Some(line) = buffer.next_line(limit)? {
            out.push(line);
        }
    }
    Ok(out)
}

#[test]
fn crlf_lines_survive_any_split() {
    let wire = b"one\r\n\r\nthree\r\n";
    let want: Vec<Vec<u8>> = vec![b"one".to_vec(), Vec::new(), b"three".to_vec()];
    for at in 0..=wire.len() {
        assert_eq!(
            lines(&[&wire[..at], &wire[at..]], 512),
            Ok(want.clone()),
            "split at {at}"
        );
    }
    let octets: Vec<&[u8]> = wire.chunks(1).collect();
    assert_eq!(lines(&octets, 512), Ok(want));
}

#[test]
fn bare_cr_and_lf_are_refused_for_good() {
    assert_eq!(lines(&[b"a\nb\r\n"], 512), Err(LineError::BareLf));
    assert_eq!(lines(&[b"a\rb\r\n"], 512), Err(LineError::BareCr));
    let mut buffer = LineBuffer::new();
    buffer.push(b"\n.\n");
    assert_eq!(buffer.next_line(512), Err(LineError::BareLf));
    buffer.push(b"QUIT\r\n");
    assert_eq!(buffer.next_line(512), Err(LineError::BareLf));
    assert_eq!(buffer.take(100), b"");
}

#[test]
fn the_limit_counts_crlf_and_needs_no_terminator_to_trip() {
    assert_eq!(lines(&[b"abc\r\n"], 5), Ok(vec![b"abc".to_vec()]));
    assert_eq!(
        lines(&[b"abcd\r\n"], 5),
        Err(LineError::TooLong { limit: 5 })
    );
    assert_eq!(lines(&[b"abc\r"], 5), Ok(Vec::new()));
    assert_eq!(lines(&[b"abcd"], 5), Err(LineError::TooLong { limit: 5 }));
}

#[test]
fn take_returns_raw_octets_and_line_reading_resumes() {
    let mut buffer = LineBuffer::new();
    buffer.push(b"{4}\r\na\n\rb)\r\n");
    assert_eq!(buffer.next_line(64), Ok(Some(b"{4}".to_vec())));
    assert_eq!(buffer.take(3), b"a\n\r");
    assert_eq!(buffer.take(1), b"b");
    assert_eq!(buffer.next_line(64), Ok(Some(b")".to_vec())));
    assert!(buffer.is_empty());
    assert_eq!(buffer.take(9), b"");
}

#[test]
fn debug_output_never_holds_buffered_octets() {
    let mut buffer = LineBuffer::new();
    buffer.push(b"PASS hunter2\r\n");
    let shown = format!("{buffer:?}");
    assert!(shown.contains("len: 14"), "{shown}");
    assert!(
        !shown.contains("hunter2") && !shown.contains("104, 117"),
        "{shown}"
    );
}
