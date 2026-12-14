//! `LineBuffer` against the line rule of RFC 5321 section 2.3.8.

use mxkit_core::{LineBuffer, LineError};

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

/// Every line and error from `chunks`, asking to skip each over-long line of at most `max` octets.
fn recovering(chunks: &[&[u8]], limit: usize, max: usize) -> Vec<Result<Vec<u8>, LineError>> {
    let mut buffer = LineBuffer::new();
    let mut out = Vec::new();
    for chunk in chunks {
        buffer.push(chunk);
        loop {
            match buffer.next_line(limit) {
                Ok(Some(line)) => out.push(Ok(line)),
                Ok(None) => break,
                Err(e) => {
                    out.push(Err(e));
                    if !buffer.discard_long_line(max) {
                        return out;
                    }
                }
            }
        }
    }
    out
}

#[test]
fn an_over_long_line_can_be_discarded_and_reading_goes_on() {
    let wire = b"ok\r\n0123456789\r\nnext\r\n";
    let long = LineError::TooLong { limit: 8 };
    let want = vec![Ok(b"ok".to_vec()), Err(long), Ok(b"next".to_vec())];
    for at in 0..=wire.len() {
        let got = recovering(&[&wire[..at], &wire[at..]], 8, 64);
        assert_eq!(got, want, "split at {at}");
    }
    let octets: Vec<&[u8]> = wire.chunks(1).collect();
    assert_eq!(recovering(&octets, 8, 64), want);

    // Bare CR and LF stay refused, before and after the limit was passed.
    for (wire, bare) in [
        (&b"0123456789\nQUIT\r\n"[..], LineError::BareLf),
        (b"0123456789\rQUIT\r\n", LineError::BareCr),
    ] {
        for at in 0..=wire.len() {
            let got = recovering(&[&wire[..at], &wire[at..]], 8, 64);
            assert_eq!(got.last(), Some(&Err(bare)), "split at {at}: {got:?}");
            assert!(!got.contains(&Ok(b"QUIT".to_vec())), "split at {at}");
        }
    }
}

#[test]
fn discarding_is_bounded_holds_nothing_and_only_follows_too_long() {
    let mut buffer = LineBuffer::new();
    assert!(!buffer.discard_long_line(100));
    buffer.push(b"a\nb");
    assert_eq!(buffer.next_line(8), Err(LineError::BareLf));
    assert!(!buffer.discard_long_line(100));

    let mut buffer = LineBuffer::new();
    buffer.push(b"0123456789");
    assert_eq!(buffer.next_line(8), Err(LineError::TooLong { limit: 8 }));
    assert!(buffer.discard_long_line(40));
    assert!(buffer.is_discarding());
    assert_eq!(buffer.next_line(8), Ok(None));
    assert_eq!(buffer.len(), 0);
    assert_eq!(buffer.take(10), b"");
    // 38 octets and a CRLF are exactly 40.
    buffer.push(&[b'x'; 28]);
    assert_eq!(buffer.next_line(8), Ok(None));
    buffer.push(b"\r\nhi\r\n");
    assert_eq!(buffer.next_line(8), Ok(Some(b"hi".to_vec())));
    assert!(!buffer.is_discarding());

    // One octet more is refused for good.
    let line = [&[b'x'; 39][..], b"\r\nQUIT\r\n"].concat();
    let over = LineError::TooLong { limit: 40 };
    let want = vec![Err(LineError::TooLong { limit: 8 }), Err(over)];
    assert_eq!(recovering(&[&line], 8, 40), want);
    let octets: Vec<&[u8]> = line.chunks(1).collect();
    assert_eq!(recovering(&octets, 8, 40), want);
}

/// Nothing can be read after a bare CR or LF, or a discarded line past its maximum, so nothing more is kept.
#[test]
fn a_buffer_refused_for_good_holds_no_more_octets() {
    let mut bare = LineBuffer::new();
    bare.push(b"a\nb");
    assert_eq!(bare.next_line(8), Err(LineError::BareLf));
    let mut endless = LineBuffer::new();
    endless.push(b"0123456789");
    assert!(endless.next_line(8).is_err());
    assert!(endless.discard_long_line(16));
    endless.push(b"0123456789");
    assert_eq!(endless.next_line(8), Err(LineError::TooLong { limit: 16 }));
    for buffer in [&mut bare, &mut endless] {
        let held = buffer.len();
        buffer.push(&[b'x'; 4096]);
        assert_eq!(buffer.len(), held);
    }
}
