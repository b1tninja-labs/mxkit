//! An input buffer that yields CRLF-terminated lines and, for IMAP literals, counted octets.
//!
//! RFC 5321 section 2.3.8: a line ends with CRLF, and an implementation must not recognise any other
//! terminator. A bare CR or a bare LF is refused here rather than passed through, because two parsers that
//! disagree about where a line ends is how a second message is smuggled inside the first.

use alloc::vec::Vec;
use core::fmt;

/// Why a line could not be taken from the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineError {
    /// The line, including its CRLF, is longer than the limit the caller passed.
    TooLong {
        /// The limit that was exceeded, in octets including CRLF.
        limit: usize,
    },
    /// A CR not followed by LF.
    BareCr,
    /// An LF not preceded by CR.
    BareLf,
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong { limit } => write!(f, "line longer than {limit} octets"),
            Self::BareCr => f.write_str("CR without LF"),
            Self::BareLf => f.write_str("LF without CR"),
        }
    }
}

impl core::error::Error for LineError {}

/// Received octets not yet consumed.
///
/// Push what the transport delivered, then call [`next_line`](Self::next_line) until it returns `Ok(None)`.
/// A caller that drains between pushes holds at most one line limit plus one read's worth of octets. After a
/// [`LineError`] the buffer stays poisoned: every later call returns the same error, because there is no
/// safe place to resume.
///
/// ```
/// use mailkit_core::LineBuffer;
///
/// let mut input = LineBuffer::new();
/// input.push(b"+OK ready\r\n+OK");
/// assert_eq!(input.next_line(512).unwrap().as_deref(), Some(&b"+OK ready"[..]));
/// assert_eq!(input.next_line(512).unwrap(), None);
/// assert_eq!(input.len(), 3);
/// ```
#[derive(Default, Clone)]
pub struct LineBuffer {
    buf: Vec<u8>,
    start: usize,
    /// Octets past `start` already searched and found to hold no terminator.
    scanned: usize,
    failed: Option<LineError>,
}

/// Shows how much is buffered, never what: a waiting line may be a password.
impl fmt::Debug for LineBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineBuffer")
            .field("len", &self.len())
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

impl LineBuffer {
    /// An empty buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Append octets received from the transport.
    pub fn push(&mut self, data: &[u8]) {
        if self.start > 0 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.extend_from_slice(data);
    }

    /// How many octets are waiting.
    ///
    /// After the reply that accepts STARTTLS this must be zero: anything still here was sent in clear text
    /// and must not be read as if it had arrived inside TLS.
    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len() - self.start
    }

    /// Whether nothing is waiting.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Take the next line without its CRLF, or `Ok(None)` when more octets are needed.
    ///
    /// `limit` is the longest line accepted, counting the CRLF. It may differ from call to call.
    ///
    /// # Errors
    ///
    /// [`LineError`] when the line is over the limit or holds a bare CR or LF. The error is permanent.
    pub fn next_line(&mut self, limit: usize) -> Result<Option<Vec<u8>>, LineError> {
        if let Some(e) = self.failed {
            return Err(e);
        }
        let pending = &self.buf[self.start..];
        let mut i = self.scanned;
        while i < pending.len() {
            match pending[i] {
                b'\n' => return self.fail(LineError::BareLf),
                b'\r' => match pending.get(i + 1) {
                    None => break,
                    Some(b'\n') => {
                        if i + 2 > limit {
                            return self.fail(LineError::TooLong { limit });
                        }
                        let line = pending[..i].to_vec();
                        self.start += i + 2;
                        self.scanned = 0;
                        return Ok(Some(line));
                    }
                    Some(_) => return self.fail(LineError::BareCr),
                },
                _ => i += 1,
            }
        }
        self.scanned = i;
        // Whether or not the CR has arrived, `i` content octets make a line of at least `i + 2`.
        if i + 2 > limit {
            return self.fail(LineError::TooLong { limit });
        }
        Ok(None)
    }

    /// Take up to `max` waiting octets as they are, for a counted block such as an IMAP literal.
    ///
    /// Returns fewer than `max` octets, possibly none, when fewer are waiting. No line rule applies to them.
    #[must_use]
    pub fn take(&mut self, max: usize) -> Vec<u8> {
        if self.failed.is_some() {
            return Vec::new();
        }
        let n = max.min(self.len());
        let out = self.buf[self.start..self.start + n].to_vec();
        self.start += n;
        self.scanned = 0;
        out
    }

    fn fail(&mut self, e: LineError) -> Result<Option<Vec<u8>>, LineError> {
        self.failed = Some(e);
        self.buf = Vec::new();
        self.start = 0;
        self.scanned = 0;
        Err(e)
    }
}
