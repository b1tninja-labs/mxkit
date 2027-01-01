//! Who may sign in.

use mxkit::sasl::{ScramCredentials, ScramHash};

use crate::Account;

/// What an identity source says about a password or a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The client is this account.
    Accepted(Account),
    /// No such account or wrong secret; the two are not told apart.
    Refused,
    /// The check could not be made now. The client is told to try later.
    Unavailable,
}

/// What an identity source holds for a SCRAM exchange.
#[derive(Debug, Clone)]
pub enum ScramLookup {
    /// The account the name stands for, and what to verify the client against. A client that completes the
    /// exchange is this account.
    Found(Account, ScramCredentials),
    /// No such account. The server goes on with made-up credentials
    /// ([`ScramCredentials::decoy`]), so that the client cannot tell.
    Unknown,
    /// The lookup could not be made now. The client is told to try later, not that its password is wrong.
    Unavailable,
}

/// What an identity source can check. A server announces only the mechanisms that follow from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mechanisms {
    /// Passwords presented in the clear (inside TLS): `PLAIN` and `LOGIN`.
    pub password: bool,
    /// The hashes it has SCRAM credentials for: `SCRAM-SHA-1`, `SCRAM-SHA-256`.
    pub scram: &'static [ScramHash],
    /// Bearer tokens: `OAUTHBEARER`.
    pub token: bool,
}

/// Where identities are checked. It may be slow; a server bounds how long it waits.
///
/// An implementation logs no password, token or key. Whether the account that signed in may act as another
/// (a SASL authorization identity) is not decided here.
pub trait Identity: Send + Sync {
    /// What this source can do.
    fn mechanisms(&self) -> Mechanisms;

    /// Check `password` for `username` as the client sent it. Take as long for an unknown name as for a known
    /// one.
    fn check_password(&self, username: &str, password: &[u8]) -> Verdict;

    /// What a SCRAM exchange for `username` is verified against. `username` has been prepared with `SASLprep`
    /// as a query. Asked only for a hash that [`mechanisms`](Self::mechanisms) names; the default is for a
    /// source that names none.
    fn scram(&self, username: &str, hash: ScramHash) -> ScramLookup {
        let _ = (username, hash);
        ScramLookup::Unavailable
    }

    /// Check a bearer token. The default refuses, for a source without tokens.
    fn check_token(&self, token: &[u8]) -> Verdict {
        let _ = token;
        Verdict::Refused
    }
}
