//! CRAM-MD5 (RFC 2195): the password keys an HMAC-MD5 of the server's challenge.

use alloc::string::{String, ToString};

use cryptokit::hmac::Hmac;
use cryptokit::md5::Md5;

use crate::sasl::value::required;
use crate::sasl::{ClientMechanism, Error, Secret};

/// The longest challenge accepted, in octets. A `msg-id` sits on one header line in the message format it comes
/// from.
const MAX_CHALLENGE: usize = 998;

/// The client side of CRAM-MD5, for old servers that offer nothing better.
///
/// It is weak: MD5, no proof of who the server is, and an eavesdropper can try passwords against one exchange, so
/// run it over TLS where there is TLS. [`Selector`](crate::sasl::Selector) chooses it only after
/// [`allow_cram_md5`](crate::sasl::Selector::allow_cram_md5) and only when nothing better is offered.
///
/// The server speaks first. The user name and password are used as given, in UTF-8: RFC 2195 prepares neither.
#[derive(Debug)]
pub struct CramMd5Client(State);

#[derive(Debug)]
enum State {
    Ready { username: String, password: Secret },
    Sent,
    Over,
}

impl CramMd5Client {
    /// A client for this user name and shared secret.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for an empty `username` or `password`, or NUL, CR or LF in either; [`Error::TooLong`] past
    /// [`MAX_FIELD`](crate::sasl::MAX_FIELD).
    pub fn new(username: &str, password: &str) -> Result<Self, Error> {
        required(username, "user name")?;
        required(password, "password")?;
        Ok(Self(State::Ready {
            username: username.to_string(),
            password: Secret::join(&[password.as_bytes()]),
        }))
    }
}

/// The challenge has the form of a `msg-id` (RFC 2195 section 2): visible US-ASCII in angle brackets with an `@`.
fn check_challenge(challenge: &[u8]) -> Result<(), Error> {
    if challenge.len() > MAX_CHALLENGE {
        return Err(Error::TooLong("challenge"));
    }
    let inside = challenge
        .strip_prefix(b"<")
        .and_then(|c| c.strip_suffix(b">"))
        .filter(|c| {
            c.iter()
                .all(|&b| b.is_ascii_graphic() && b != b'<' && b != b'>')
        });
    match inside {
        Some(inside) if inside.contains(&b'@') => Ok(()),
        _ => Err(Error::Syntax("challenge is not a msg-id")),
    }
}

impl ClientMechanism for CramMd5Client {
    fn name(&self) -> &'static str {
        "CRAM-MD5"
    }

    fn initial_response(&mut self) -> Result<Option<Secret>, Error> {
        if matches!(self.0, State::Ready { .. }) {
            Ok(None)
        } else {
            self.0 = State::Over;
            Err(Error::Unexpected)
        }
    }

    fn respond(&mut self, challenge: &[u8]) -> Result<Secret, Error> {
        let State::Ready { username, password } = core::mem::replace(&mut self.0, State::Over)
        else {
            return Err(Error::Unexpected);
        };
        check_challenge(challenge)?;
        let digest = Hmac::<Md5>::mac(password.as_bytes(), challenge);
        let mut hex = [0; 32];
        for (pair, &octet) in hex.chunks_exact_mut(2).zip(digest.as_bytes()) {
            pair[0] = b"0123456789abcdef"[usize::from(octet >> 4)];
            pair[1] = b"0123456789abcdef"[usize::from(octet & 0x0f)];
        }
        self.0 = State::Sent;
        Ok(Secret::join(&[username.as_bytes(), b" ", &hex]))
    }

    fn success(&mut self, data: Option<&[u8]>) -> Result<(), Error> {
        let sent = matches!(core::mem::replace(&mut self.0, State::Over), State::Sent);
        if sent && data.is_none_or(<[u8]>::is_empty) {
            Ok(())
        } else {
            Err(Error::Unexpected)
        }
    }
}
