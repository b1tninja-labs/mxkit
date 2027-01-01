//! The error type. No variant carries an octet of input, since any of them may be a secret.

use core::fmt;

/// The error values of a SCRAM `e=` attribute (RFC 5802 section 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScramFailure {
    /// `invalid-encoding`
    InvalidEncoding,
    /// `extensions-not-supported`
    ExtensionsNotSupported,
    /// `invalid-proof`
    InvalidProof,
    /// `channel-bindings-dont-match`
    ChannelBindingsDontMatch,
    /// `server-does-support-channel-binding`
    ServerDoesSupportChannelBinding,
    /// `channel-binding-not-supported`
    ChannelBindingNotSupported,
    /// `unsupported-channel-binding-type`
    UnsupportedChannelBindingType,
    /// `unknown-user`
    UnknownUser,
    /// `invalid-username-encoding`
    InvalidUsernameEncoding,
    /// `no-resources`
    NoResources,
    /// `other-error`, and every value this list does not have.
    Other,
}

const FAILURES: [(ScramFailure, &str); 11] = [
    (ScramFailure::InvalidEncoding, "invalid-encoding"),
    (
        ScramFailure::ExtensionsNotSupported,
        "extensions-not-supported",
    ),
    (ScramFailure::InvalidProof, "invalid-proof"),
    (
        ScramFailure::ChannelBindingsDontMatch,
        "channel-bindings-dont-match",
    ),
    (
        ScramFailure::ServerDoesSupportChannelBinding,
        "server-does-support-channel-binding",
    ),
    (
        ScramFailure::ChannelBindingNotSupported,
        "channel-binding-not-supported",
    ),
    (
        ScramFailure::UnsupportedChannelBindingType,
        "unsupported-channel-binding-type",
    ),
    (ScramFailure::UnknownUser, "unknown-user"),
    (
        ScramFailure::InvalidUsernameEncoding,
        "invalid-username-encoding",
    ),
    (ScramFailure::NoResources, "no-resources"),
    (ScramFailure::Other, "other-error"),
];

impl ScramFailure {
    /// The value as it appears after `e=`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        FAILURES
            .iter()
            .find(|(f, _)| *f == self)
            .map_or("other-error", |(_, s)| s)
    }

    pub(crate) fn from_value(value: &str) -> Self {
        FAILURES
            .iter()
            .find(|(_, s)| *s == value)
            .map_or(Self::Other, |(f, _)| *f)
    }
}

/// Why a mechanism refused a value or a message. The fixed strings name the item or rule, never its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A value the caller supplied may not be used. It names the value.
    Value(&'static str),
    /// A value or a message is over its limit. It names what was too long.
    TooLong(&'static str),
    /// A message from the peer is malformed. It names the rule.
    Syntax(&'static str),
    /// A message, a challenge or a success that the mechanism did not expect at this point, including any call to a
    /// mechanism that has already failed.
    Unexpected,
    /// The iteration count is outside the accepted bounds.
    Iterations,
    /// The nonce does not extend or repeat the one that was sent.
    Nonce,
    /// The server's signature is missing or wrong: the server has not proved it knows the password, and the
    /// authentication must be treated as failed whatever the protocol reply said.
    ServerSignature,
    /// The server rejected the OAuth token, then reported success.
    Rejected,
    /// The SCRAM server ended the exchange with this `e=` value.
    ServerError(ScramFailure),
    /// A SCRAM message is refused for this reason: the server side does this to a client's message, and either side
    /// to a mandatory extension it does not know.
    Scram(ScramFailure),
}

impl Error {
    /// The `e=` value a SCRAM server sends for this error.
    #[must_use]
    pub fn scram_failure(&self) -> ScramFailure {
        match self {
            Self::Scram(f) | Self::ServerError(f) => *f,
            Self::Syntax(_) => ScramFailure::InvalidEncoding,
            _ => ScramFailure::Other,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(what) => write!(f, "refused {what}"),
            Self::TooLong(what) => write!(f, "{what} is too long"),
            Self::Syntax(rule) => write!(f, "malformed message: {rule}"),
            Self::Unexpected => f.write_str("unexpected step in the authentication exchange"),
            Self::Iterations => f.write_str("iteration count out of bounds"),
            Self::Nonce => f.write_str("nonce mismatch"),
            Self::ServerSignature => f.write_str("server signature missing or wrong"),
            Self::Rejected => f.write_str("the server rejected the token"),
            Self::ServerError(e) => write!(f, "server error: {}", e.as_str()),
            Self::Scram(e) => write!(f, "refused: {}", e.as_str()),
        }
    }
}

impl core::error::Error for Error {}
