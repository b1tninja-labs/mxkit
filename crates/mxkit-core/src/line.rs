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
/// [`LineError`] the buffer stays poisoned: every later call returns the same error. A bare CR or LF leaves no
/// safe place to resume. An over-long line does, at the next CRLF, and a caller that wants to go on there asks
/// for it with [`discard_long_line`](Self::discard_long_line).
///
/// ```
/// use mxkit_core::LineBuffer;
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
    /// The line refused as too long, while it can still be skipped or is being skipped.
    long: Option<LongLine>,
}

#[derive(Clone, Copy)]
struct LongLine {
    /// Octets of it dropped so far.
    dropped: usize,
    /// Set once the caller asked to skip it: the longest it may turn out to be, counting the CRLF.
    max: Option<usize>,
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

    /// Append octets received from the transport. Once the buffer is refused for good, they are dropped.
    pub fn push(&mut self, data: &[u8]) {
        if self.failed.is_some() && self.long.is_none() {
            return;
        }
        if self.start > 0 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.extend_from_slice(data);
    }

    /// How many octets are waiting.
    ///
    /// After the reply that accepts STARTTLS this must be zero: anything still here was sent in clear text
    /// and must not be read as if it had arrived inside TLS. After [`LineError::TooLong`] the octets not yet
    /// examined are still counted.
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
        if let Some(LongLine {
            dropped,
            max: Some(max),
        }) = self.long
        {
            if !self.skip(dropped, max)? {
                return Ok(None);
            }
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
                            return self.too_long(i, limit);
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
            return self.too_long(i, limit);
        }
        Ok(None)
    }

    /// Take up to `max` waiting octets as they are, for a counted block such as an IMAP literal.
    ///
    /// Returns fewer than `max` octets, possibly none, when fewer are waiting. No line rule applies to them.
    #[must_use]
    pub fn take(&mut self, max: usize) -> Vec<u8> {
        if self.failed.is_some() || self.is_discarding() {
            return Vec::new();
        }
        let n = max.min(self.len());
        let out = self.buf[self.start..self.start + n].to_vec();
        self.start += n;
        self.scanned = 0;
        out
    }

    /// After [`LineError::TooLong`], throw the refused line away up to its CRLF and go on, so that a server
    /// can answer it instead of closing.
    ///
    /// Call it once per refusal; the following calls of [`next_line`](Self::next_line) do the discarding, as
    /// octets arrive, and then return the lines after it. `max` is the longest the refused line may turn out
    /// to be, counting its CRLF: past that the buffer is poisoned for good with
    /// [`TooLong`](LineError::TooLong) naming `max`. A bare CR or LF inside the discarded line is refused as
    /// everywhere else. Only the unread part is held, so the memory used does not grow with the line.
    ///
    /// Returns `false`, changing nothing, when the buffer was not refused for an over-long line or that line
    /// already went past a `max`.
    ///
    /// ```
    /// use mxkit_core::{LineBuffer, LineError};
    ///
    /// let mut input = LineBuffer::new();
    /// input.push(b"NOOP with far too much after it\r\nQUIT\r\n");
    /// assert_eq!(input.next_line(8), Err(LineError::TooLong { limit: 8 }));
    /// assert!(input.discard_long_line(1000));
    /// assert_eq!(input.next_line(8).unwrap().as_deref(), Some(&b"QUIT"[..]));
    /// ```
    pub fn discard_long_line(&mut self, max: usize) -> bool {
        match (&mut self.long, self.failed) {
            (Some(long), Some(LineError::TooLong { .. })) => {
                long.max = Some(max);
                self.failed = None;
                true
            }
            _ => false,
        }
    }

    /// Whether the CRLF of a line being discarded has not been reached yet.
    #[must_use]
    pub fn is_discarding(&self) -> bool {
        matches!(self.long, Some(LongLine { max: Some(_), .. }))
    }

    /// Drop what there is of the refused line. `true` once its CRLF is behind.
    fn skip(&mut self, dropped: usize, max: usize) -> Result<bool, LineError> {
        let pending = &self.buf[self.start..];
        let found = pending.iter().position(|&b| b == b'\r' || b == b'\n');
        let end = found.unwrap_or(pending.len());
        let done = match (found.map(|i| pending[i]), pending.get(end + 1)) {
            (None, _) | (Some(b'\r'), None) => false,
            (Some(b'\r'), Some(b'\n')) => true,
            (Some(b'\r'), Some(_)) => return self.fail(LineError::BareCr).map(|_| false),
            _ => return self.fail(LineError::BareLf).map(|_| false),
        };
        // The line is at least its content and a CRLF.
        let dropped = dropped.saturating_add(end);
        if dropped.saturating_add(2) > max {
            return self.fail(LineError::TooLong { limit: max }).map(|_| false);
        }
        self.start += if done { end + 2 } else { end };
        self.long = (!done).then_some(LongLine {
            dropped,
            max: Some(max),
        });
        Ok(done)
    }

    /// Refuse the line at `start`, whose first `clean` octets hold no CR or LF, keeping what follows them.
    fn too_long(&mut self, clean: usize, limit: usize) -> Result<Option<Vec<u8>>, LineError> {
        let e = LineError::TooLong { limit };
        self.failed = Some(e);
        self.long = Some(LongLine {
            dropped: clean,
            max: None,
        });
        self.start += clean;
        self.scanned = 0;
        Err(e)
    }

    fn fail(&mut self, e: LineError) -> Result<Option<Vec<u8>>, LineError> {
        self.failed = Some(e);
        self.long = None;
        self.buf = Vec::new();
        self.start = 0;
        self.scanned = 0;
        Err(e)
    }
}
