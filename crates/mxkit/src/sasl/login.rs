//! LOGIN, the obsolete predecessor of PLAIN (draft-murchison-sasl-login-00, an expired Internet-Draft).

use crate::sasl::value::required;
use crate::sasl::{ClientMechanism, Error, Secret};

/// The most characters in a LOGIN user name: the draft requires fewer than 64.
const MAX_LOGIN_NAME: usize = 63;

/// The client side of LOGIN. The password crosses the connection as it is, so run it only over TLS, and only when
/// the server offers nothing better: it is here for old servers. [`Selector`](crate::sasl::Selector) chooses it only
/// after [`allow_login`](crate::sasl::Selector::allow_login).
///
/// The server speaks first. Its two challenges are answered with the user name and then the password, whatever
/// they say.
#[derive(Debug)]
pub struct LoginClient(State);

#[derive(Debug)]
enum State {
    Name { name: Secret, password: Secret },
    Password(Secret),
    Sent,
    Over,
}

impl LoginClient {
    /// The strings are sent as given, in UTF-8.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for an empty `username` or `password`, or NUL, CR or LF in either; [`Error::TooLong`] for a
    /// user name of 64 characters or more, or a password past [`MAX_FIELD`](crate::sasl::MAX_FIELD).
    pub fn new(username: &str, password: &str) -> Result<Self, Error> {
        required(username, "user name")?;
        if username.chars().count() > MAX_LOGIN_NAME {
            return Err(Error::TooLong("user name"));
        }
        required(password, "password")?;
        Ok(Self(State::Name {
            name: Secret::join(&[username.as_bytes()]),
            password: Secret::join(&[password.as_bytes()]),
        }))
    }
}

impl ClientMechanism for LoginClient {
    fn name(&self) -> &'static str {
        "LOGIN"
    }

    fn initial_response(&mut self) -> Result<Option<Secret>, Error> {
        if matches!(self.0, State::Name { .. }) {
            Ok(None)
        } else {
            self.0 = State::Over;
            Err(Error::Unexpected)
        }
    }

    fn respond(&mut self, _challenge: &[u8]) -> Result<Secret, Error> {
        match core::mem::replace(&mut self.0, State::Over) {
            State::Name { name, password } => {
                self.0 = State::Password(password);
                Ok(name)
            }
            State::Password(password) => {
                self.0 = State::Sent;
                Ok(password)
            }
            State::Sent | State::Over => Err(Error::Unexpected),
        }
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
