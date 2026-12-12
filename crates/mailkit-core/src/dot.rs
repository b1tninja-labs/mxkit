//! Dot-stuffing, shared by SMTP message data (RFC 5321 section 4.5.2) and POP3 multi-line responses
//! (RFC 1939 section 3).

use alloc::vec::Vec;

use crate::line::LineError;

/// What one received line of a dot-stuffed block means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotLine<'a> {
    /// A line of the content, with the stuffed dot removed.
    Data(&'a [u8]),
    /// The line holding only `.`: the block has ended.
    End,
}

/// Interpret a line that [`LineBuffer`](crate::LineBuffer) returned, so without its CRLF.
#[must_use]
pub fn unstuff(line: &[u8]) -> DotLine<'_> {
    match line {
        [b'.'] => DotLine::End,
        [b'.', rest @ ..] => DotLine::Data(rest),
        _ => DotLine::Data(line),
    }
}

/// Write `content` as a dot-stuffed block, including the terminating `.` line, onto `out`.
///
/// `content` is lines separated by CRLF. A last line without CRLF gets one, which RFC 5321 section 4.1.1.4
/// allows the originator; empty content is written as the terminating line alone.
///
/// # Errors
///
/// [`LineError::BareCr`] or [`LineError::BareLf`] when `content` holds a CR or LF that is not part of a CRLF
/// pair (RFC 5321 section 2.3.8 forbids a client to send one). `out` is unchanged.
pub fn stuff(content: &[u8], out: &mut Vec<u8>) -> Result<(), LineError> {
    for (i, &b) in content.iter().enumerate() {
        if b == b'\r' && content.get(i + 1) != Some(&b'\n') {
            return Err(LineError::BareCr);
        }
        if b == b'\n' && (i == 0 || content[i - 1] != b'\r') {
            return Err(LineError::BareLf);
        }
    }
    out.reserve(content.len() + 5);
    for line in content.split_inclusive(|&b| b == b'\n') {
        if line.first() == Some(&b'.') {
            out.push(b'.');
        }
        out.extend_from_slice(line);
    }
    if !content.is_empty() && !content.ends_with(b"\r\n") {
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    Ok(())
}
