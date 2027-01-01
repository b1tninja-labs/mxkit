//! EXTERNAL (RFC 4422 appendix A).

use crate::sasl::client::OneShot;
use crate::sasl::value::field;
use crate::sasl::{ClientMechanism, Error, Secret};

/// The client side of EXTERNAL: the server authenticates from something outside the exchange, such as a TLS
/// client certificate, and the message names only the identity to act as.
#[derive(Debug)]
pub struct ExternalClient(OneShot);

impl ExternalClient {
    /// `authzid` is the identity to act as, empty for the one the server ties to the external credentials.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for NUL, CR or LF; [`Error::TooLong`] past [`MAX_FIELD`](crate::sasl::MAX_FIELD).
    pub fn new(authzid: &str) -> Result<Self, Error> {
        field(authzid, "authorization identity")?;
        Ok(Self(OneShot::Ready(Secret::join(&[authzid.as_bytes()]))))
    }
}

impl ClientMechanism for ExternalClient {
    fn name(&self) -> &'static str {
        "EXTERNAL"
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

/// The server side of EXTERNAL: the authorization identity in the client's message, or `None` when it is empty.
///
/// The server decides from its own external credentials whether the client may act as that identity.
///
/// # Errors
///
/// [`Error::Syntax`] for what is not UTF-8, [`Error::Value`] for NUL, CR or LF, [`Error::TooLong`] past
/// [`MAX_FIELD`](crate::sasl::MAX_FIELD).
pub fn external_authzid(message: &[u8]) -> Result<Option<&str>, Error> {
    let text = core::str::from_utf8(message).map_err(|_| Error::Syntax("not UTF-8"))?;
    field(text, "authorization identity")?;
    Ok((!text.is_empty()).then_some(text))
}
