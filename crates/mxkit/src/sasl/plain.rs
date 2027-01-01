//! PLAIN (RFC 4616).

use alloc::string::{String, ToString};

use crate::sasl::client::OneShot;
use crate::sasl::value::{MAX_FIELD, field, required};
use crate::sasl::{ClientMechanism, Error, Secret};

/// The client side of PLAIN. The password crosses the connection as it is, so run it only over TLS.
///
/// The strings are sent as given. RFC 4616 section 2 leaves preparation (`SASLprep` is recommended) to the server.
#[derive(Debug)]
pub struct PlainClient(OneShot);

impl PlainClient {
    /// `authzid` is the identity to act as, empty for the one the server derives from `authcid`.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for an empty `authcid` or `password`, or NUL, CR or LF in any value;
    /// [`Error::TooLong`] past [`MAX_FIELD`].
    #[allow(
        clippy::similar_names,
        reason = "RFC 4616 names them authzid and authcid"
    )]
    pub fn new(authzid: &str, authcid: &str, password: &str) -> Result<Self, Error> {
        field(authzid, "authorization identity")?;
        required(authcid, "authentication identity")?;
        required(password, "password")?;
        Ok(Self(OneShot::Ready(Secret::join(&[
            authzid.as_bytes(),
            b"\0",
            authcid.as_bytes(),
            b"\0",
            password.as_bytes(),
        ]))))
    }
}

impl ClientMechanism for PlainClient {
    fn name(&self) -> &'static str {
        "PLAIN"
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

/// What a PLAIN client asked for, on the server side.
///
/// The server still has to verify the password against `authcid` and check that `authcid` may act as `authzid`
/// (RFC 4616 section 2). Compare a stored password or hash in constant time ([`cryptokit::ct::eq`]).
#[derive(Debug, Clone)]
pub struct PlainRequest {
    /// The identity to act as, when the client named one.
    pub authzid: Option<String>,
    /// The identity whose password this is.
    pub authcid: String,
    /// The password, UTF-8.
    pub password: Secret,
}

impl PlainRequest {
    /// Read the client's one message.
    ///
    /// CR and LF are refused as well as the NUL the grammar excludes, so that an identity cannot start a new line
    /// wherever the server writes it.
    ///
    /// # Errors
    ///
    /// [`Error::TooLong`], [`Error::Syntax`] or [`Error::Value`].
    #[allow(
        clippy::similar_names,
        reason = "RFC 4616 names them authzid and authcid"
    )]
    pub fn parse(message: &[u8]) -> Result<Self, Error> {
        if message.len() > 3 * MAX_FIELD + 2 {
            return Err(Error::TooLong("PLAIN message"));
        }
        let text = core::str::from_utf8(message).map_err(|_| Error::Syntax("not UTF-8"))?;
        let mut parts = text.split('\0');
        let (Some(authzid), Some(authcid), Some(password), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Error::Syntax("PLAIN needs exactly two NUL separators"));
        };
        field(authzid, "authorization identity")?;
        required(authcid, "authentication identity")?;
        required(password, "password")?;
        Ok(Self {
            authzid: (!authzid.is_empty()).then(|| authzid.to_string()),
            authcid: authcid.to_string(),
            password: Secret::join(&[password.as_bytes()]),
        })
    }
}
