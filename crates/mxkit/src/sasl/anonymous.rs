//! ANONYMOUS (RFC 4505).

use crate::sasl::client::OneShot;
use crate::sasl::value::MAX_FIELD;
use crate::sasl::{ClientMechanism, Error, Secret};

/// Most characters in a trace token (RFC 4505 section 2).
const MAX_TOKEN_CHARS: usize = 255;

/// Whether the "trace" profile of RFC 4505 section 3 prohibits `c`: tables C.2.1, C.2.2, C.3, C.4, C.6, C.8
/// and C.9 of RFC 3454 (a `char` is never a C.5 surrogate).
///
/// The profile's bidirectional check allows right-to-left text (table D.1) only in a string that both starts and
/// ends with it and holds no left-to-right character. Telling the latter needs table D.2, which is not here, so
/// every character of D.1 is refused.
fn prohibited(c: char) -> bool {
    let code = u32::from(c);
    matches!(
        code,
        // C.2.1 and C.2.2
        0..=0x1F | 0x7F..=0x9F | 0x06DD | 0x070F | 0x180E | 0x200C | 0x200D | 0x2028 | 0x2029
            | 0x2060..=0x2063 | 0x206A..=0x206F | 0xFEFF | 0xFFF9..=0xFFFC | 0x1D173..=0x1D17A
        // C.3
            | 0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x10_0000..=0x10_FFFD
        // C.4
            | 0xFDD0..=0xFDEF
        // C.6
            | 0xFFFD
        // C.8
            | 0x0340 | 0x0341 | 0x200E | 0x200F | 0x202A..=0x202E
        // C.9
            | 0xE0001 | 0xE0020..=0xE007F
    )
    // C.4: the last two code points of every plane.
        || code & 0xFFFE == 0xFFFE
}

/// Table D.1 of RFC 3454: the characters with bidirectional property R or AL.
fn right_to_left(c: char) -> bool {
    matches!(
        u32::from(c),
        0x05BE | 0x05C0 | 0x05C3 | 0x05D0..=0x05EA | 0x05F0..=0x05F4 | 0x061B | 0x061F
            | 0x0621..=0x063A | 0x0640..=0x064A | 0x066D..=0x066F | 0x0671..=0x06D5 | 0x06DD
            | 0x06E5..=0x06E6 | 0x06FA..=0x06FE | 0x0700..=0x070D | 0x0710 | 0x0712..=0x072C
            | 0x0780..=0x07A5 | 0x07B1 | 0x200F | 0xFB1D | 0xFB1F..=0xFB28 | 0xFB2A..=0xFB36
            | 0xFB38..=0xFB3C | 0xFB3E | 0xFB40..=0xFB41 | 0xFB43..=0xFB44 | 0xFB46..=0xFBB1
            | 0xFBD3..=0xFD3D | 0xFD50..=0xFD8F | 0xFD92..=0xFDC7 | 0xFDF0..=0xFDFC
            | 0xFE70..=0xFE74 | 0xFE76..=0xFEFC
    )
}

/// The `addr-spec` form of a trace: a dot-atom or quoted local part, `@`, and a dot-atom or domain literal, in
/// US-ASCII without comments or folding.
fn is_email(trace: &str) -> bool {
    let atom = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&b);
    let dot_atom = |s: &str| {
        s.split('.')
            .all(|part| !part.is_empty() && part.bytes().all(atom))
    };
    let Some((local, domain)) = trace.rsplit_once('@') else {
        return false;
    };
    let quoted = local
        .strip_prefix('"')
        .and_then(|l| l.strip_suffix('"'))
        .is_some_and(|inside| {
            let mut escaped = false;
            let well_formed = inside.bytes().all(|b| {
                let fine = (0x20..0x7f).contains(&b) && (escaped || b != b'"');
                escaped = !escaped && b == b'\\';
                fine
            });
            well_formed && !escaped
        });
    let literal = domain
        .strip_prefix('[')
        .and_then(|d| d.strip_suffix(']'))
        .is_some_and(|inside| {
            inside
                .bytes()
                .all(|b| b.is_ascii_graphic() && !b"[]\\".contains(&b))
        });
    (quoted || dot_atom(local)) && (literal || dot_atom(domain))
}

/// The message of RFC 4505 section 2: nothing, an email address, or a token of 1 to 255 characters without `@`.
fn check_trace(trace: &str) -> Result<(), Error> {
    if trace.len() > MAX_FIELD {
        return Err(Error::TooLong("trace"));
    }
    if trace.chars().any(|c| prohibited(c) || right_to_left(c)) {
        return Err(Error::Value("trace"));
    }
    if trace.contains('@') {
        if !is_email(trace) {
            return Err(Error::Syntax("trace with @ that is no email address"));
        }
    } else if trace.chars().count() > MAX_TOKEN_CHARS {
        return Err(Error::TooLong("trace"));
    }
    Ok(())
}

/// The client side of ANONYMOUS: one message holding trace information, which proves nothing.
///
/// Send an address or anything else that identifies the user only with the user's permission (RFC 4505
/// section 2).
#[derive(Debug)]
pub struct AnonymousClient(OneShot);

impl AnonymousClient {
    /// `trace` is empty, an email address, or an opaque token without `@` of at most 255 characters.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for a character the "trace" profile prohibits (controls, CR, LF and NUL among them) or
    /// any right-to-left character; [`Error::Syntax`] for an `@` in what is no email address;
    /// [`Error::TooLong`].
    pub fn new(trace: &str) -> Result<Self, Error> {
        check_trace(trace)?;
        Ok(Self(OneShot::Ready(Secret::join(&[trace.as_bytes()]))))
    }
}

impl ClientMechanism for AnonymousClient {
    fn name(&self) -> &'static str {
        "ANONYMOUS"
    }

    fn initial_response(&mut self) -> Result<Option<Secret>, Error> {
        self.0.initial().map(Some)
    }

    fn respond(&mut self, challenge: &[u8]) -> Result<Secret, Error> {
        self.0.respond(challenge)
    }

    fn success(&mut self, data: Option<&[u8]>) -> Result<(), Error> {
        self.0.success(data)
    }
}

/// The server side of ANONYMOUS: the trace in the client's message, or `None` when it is empty.
///
/// The trace is what the client chose to say. It authenticates no one, and is for a log at most.
///
/// # Errors
///
/// [`Error::Syntax`], [`Error::Value`] or [`Error::TooLong`], as for [`AnonymousClient::new`].
pub fn anonymous_trace(message: &[u8]) -> Result<Option<&str>, Error> {
    if message.len() > MAX_FIELD {
        return Err(Error::TooLong("trace"));
    }
    let trace = core::str::from_utf8(message).map_err(|_| Error::Syntax("not UTF-8"))?;
    check_trace(trace)?;
    Ok((!trace.is_empty()).then_some(trace))
}
