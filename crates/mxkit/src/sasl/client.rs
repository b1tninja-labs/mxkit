//! The client side of a mechanism, and the exchange shared by the mechanisms that send one message.

use alloc::vec::Vec;

use crate::sasl::{Error, Secret};

/// The client side of one authentication exchange (RFC 4422 section 3).
///
/// A protocol crate drives it like this:
///
/// 1. Send [`name`](Self::name). If the protocol has an initial-response field and it is to be used, put what
///    [`initial_response`](Self::initial_response) returns there.
/// 2. For each server challenge, send what [`respond`](Self::respond) returns. Without an initial response, the
///    first challenge of a client-first mechanism is empty. On an error, abort the exchange.
/// 3. When the server reports success, call [`success`](Self::success). Only if that returns `Ok` is the session
///    authenticated.
///
/// Challenges and responses are the decoded octets, not base64. After any error the exchange is over, and every
/// later call to `initial_response`, `respond` or `success` returns an error.
pub trait ClientMechanism {
    /// The registered mechanism name.
    fn name(&self) -> &'static str;

    /// The initial response, or `None` for a mechanism in which the server speaks first. An empty value is a
    /// response of zero length, which is not the same as no response (RFC 4422 section 4).
    ///
    /// # Errors
    ///
    /// [`Error::Unexpected`] when the exchange has already begun.
    fn initial_response(&mut self) -> Result<Option<Secret>, Error>;

    /// Answer one server challenge.
    ///
    /// # Errors
    ///
    /// Any [`Error`]; the exchange must then be aborted.
    fn respond(&mut self, challenge: &[u8]) -> Result<Secret, Error>;

    /// The server reported success, with `data` if the protocol's outcome message carried additional data.
    ///
    /// # Errors
    ///
    /// Any [`Error`]; the client must treat the authentication as failed (RFC 5802 section 5).
    fn success(&mut self, data: Option<&[u8]>) -> Result<(), Error>;
}

/// An exchange of one client message.
#[derive(Debug)]
pub(crate) enum OneShot {
    /// Not yet sent.
    Ready(Secret),
    /// Sent, waiting for the outcome.
    Sent,
    /// Finished or failed.
    Over,
}

impl OneShot {
    pub(crate) fn initial(&mut self) -> Result<Secret, Error> {
        match core::mem::replace(self, Self::Over) {
            Self::Ready(message) => {
                *self = Self::Sent;
                Ok(message)
            }
            _ => Err(Error::Unexpected),
        }
    }

    /// Only the empty challenge that stands in for a missing initial response is answered.
    pub(crate) fn respond(&mut self, challenge: &[u8]) -> Result<Secret, Error> {
        if !challenge.is_empty() {
            *self = Self::Over;
            return Err(Error::Unexpected);
        }
        self.initial()
    }

    pub(crate) fn success(&mut self, data: Option<&[u8]>) -> Result<(), Error> {
        let sent = matches!(core::mem::replace(self, Self::Over), Self::Sent);
        if sent && data.is_none_or(<[u8]>::is_empty) {
            Ok(())
        } else {
            Err(Error::Unexpected)
        }
    }

    /// The response of zero length.
    pub(crate) fn empty() -> Secret {
        Secret::new(Vec::new())
    }
}
