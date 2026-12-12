//! Dot-stuffing against RFC 5321 section 4.5.2 and RFC 1939 section 3.

use mailkit_core::dot::{DotLine, stuff, unstuff};
use mailkit_core::{LineBuffer, LineError};

fn stuffed(content: &[u8]) -> Result<Vec<u8>, LineError> {
    let mut out = Vec::new();
    stuff(content, &mut out)?;
    Ok(out)
}

#[test]
fn leading_dots_are_doubled_and_the_block_is_terminated() {
    assert_eq!(
        stuffed(b".\r\n..x\r\ny.\r\n").unwrap(),
        b"..\r\n...x\r\ny.\r\n.\r\n"
    );
    assert_eq!(stuffed(b"no newline").unwrap(), b"no newline\r\n.\r\n");
    assert_eq!(stuffed(b"").unwrap(), b".\r\n");
}

#[test]
fn what_is_stuffed_reads_back() {
    let content = b".\r\n.a\r\n\r\nb\r\n";
    let mut buffer = LineBuffer::new();
    buffer.push(&stuffed(content).unwrap());
    let mut back = Vec::new();
    loop {
        let line = buffer.next_line(1000).unwrap().expect("terminated");
        match unstuff(&line) {
            DotLine::End => break,
            DotLine::Data(data) => {
                back.extend_from_slice(data);
                back.extend_from_slice(b"\r\n");
            }
        }
    }
    assert_eq!(back, content);
    assert!(buffer.is_empty());
}

#[test]
fn bare_line_breaks_are_never_sent() {
    let mut out = b"keep".to_vec();
    assert_eq!(stuff(b"a\n.\nb", &mut out), Err(LineError::BareLf));
    assert_eq!(stuff(b"a\r.\r", &mut out), Err(LineError::BareCr));
    assert_eq!(out, b"keep");
}
