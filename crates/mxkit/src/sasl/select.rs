//! Which mechanism a client should use of those a server advertises.
//!
//! The list arrives before the client has any reason to trust it, and without TLS anyone on the path can edit
//! it. So the choice never falls on a mechanism that would send a password or token in clear text without TLS,
//! however short the list has become.

use crate::sasl::{ScramHash, ScramMechanism};

// The mechanisms this crate builds, one bit each.
const EXTERNAL: u16 = 1 << 0;
const SCRAM_SHA_256_PLUS: u16 = 1 << 1;
const SCRAM_SHA_1_PLUS: u16 = 1 << 2;
const SCRAM_SHA_256: u16 = 1 << 3;
const SCRAM_SHA_1: u16 = 1 << 4;
const OAUTHBEARER: u16 = 1 << 5;
const PLAIN: u16 = 1 << 6;
const ANONYMOUS: u16 = 1 << 7;
/// A `-PLUS` variant of any SCRAM hash, one this crate does not have included.
const ANY_PLUS: u16 = 1 << 8;
const LOGIN: u16 = 1 << 9;
const XOAUTH2: u16 = 1 << 10;
#[cfg(feature = "cram-md5")]
const CRAM_MD5: u16 = 1 << 11;

const SCRAM: [(u16, ScramHash, bool); 4] = [
    (SCRAM_SHA_256_PLUS, ScramHash::Sha256, true),
    (SCRAM_SHA_1_PLUS, ScramHash::Sha1, true),
    (SCRAM_SHA_256, ScramHash::Sha256, false),
    (SCRAM_SHA_1, ScramHash::Sha1, false),
];

/// What [`Selector::select`] chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Selected {
    /// EXTERNAL: [`ExternalClient`](crate::sasl::ExternalClient).
    External,
    /// A SCRAM mechanism: [`ScramClient`](crate::sasl::ScramClient). For a `-PLUS` one, give it
    /// [`ChannelBinding::Bound`](crate::sasl::ChannelBinding::Bound).
    Scram {
        /// The hash, and whether it is the `-PLUS` variant.
        mechanism: ScramMechanism,
        /// Give [`ChannelBinding::NotOffered`](crate::sasl::ChannelBinding::NotOffered): the client can bind and the
        /// server showed no `-PLUS` mechanism (RFC 5802 section 6).
        binding_not_offered: bool,
    },
    /// OAUTHBEARER: [`OAuthBearerClient`](crate::sasl::OAuthBearerClient).
    OAuthBearer,
    /// PLAIN: [`PlainClient`](crate::sasl::PlainClient).
    Plain,
    /// ANONYMOUS: [`AnonymousClient`](crate::sasl::AnonymousClient).
    Anonymous,
    /// XOAUTH2: [`XOAuth2Client`](crate::sasl::XOAuth2Client). Only after [`Selector::allow_xoauth2`].
    XOAuth2,
    /// CRAM-MD5: `CramMd5Client`. Only after `Selector::allow_cram_md5`.
    #[cfg(feature = "cram-md5")]
    CramMd5,
    /// LOGIN: [`LoginClient`](crate::sasl::LoginClient). Only after [`Selector::allow_login`].
    Login,
}

impl Selected {
    /// The registered mechanism name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::External => "EXTERNAL",
            Self::Scram { mechanism, .. } => mechanism.name(),
            Self::OAuthBearer => "OAUTHBEARER",
            Self::Plain => "PLAIN",
            Self::Anonymous => "ANONYMOUS",
            Self::XOAuth2 => "XOAUTH2",
            #[cfg(feature = "cram-md5")]
            Self::CramMd5 => "CRAM-MD5",
            Self::Login => "LOGIN",
        }
    }
}

/// What the client has and will accept. It starts with nothing: no TLS and no way to authenticate.
///
/// ```
/// use mxkit::sasl::Selector;
///
/// let selector = Selector::new().password();
/// // Without TLS, PLAIN is never chosen.
/// assert_eq!(selector.select(["PLAIN"]), None);
/// let chosen = selector.tls().select(["PLAIN", "SCRAM-SHA-256"]).unwrap();
/// assert_eq!(chosen.name(), "SCRAM-SHA-256");
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about the client"
)]
pub struct Selector {
    tls: bool,
    binding: bool,
    password: bool,
    token: bool,
    external: bool,
    anonymous: bool,
    login: bool,
    xoauth2: bool,
    #[cfg(feature = "cram-md5")]
    cram_md5: bool,
}

impl Selector {
    /// A selector with nothing to authenticate with.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The connection is protected by TLS, with the server's certificate checked.
    #[must_use]
    pub fn tls(mut self) -> Self {
        self.tls = true;
        self
    }

    /// The client has channel binding data of this connection. It counts only together with [`tls`](Self::tls).
    #[must_use]
    pub fn channel_binding(mut self) -> Self {
        self.binding = true;
        self
    }

    /// The client has a user name and password.
    #[must_use]
    pub fn password(mut self) -> Self {
        self.password = true;
        self
    }

    /// The client has an OAuth 2.0 bearer token.
    #[must_use]
    pub fn oauth_token(mut self) -> Self {
        self.token = true;
        self
    }

    /// The server can authenticate the client from outside the exchange, as by a TLS client certificate.
    #[must_use]
    pub fn external(mut self) -> Self {
        self.external = true;
        self
    }

    /// Anonymous access is wanted if nothing better can be had.
    #[must_use]
    pub fn anonymous(mut self) -> Self {
        self.anonymous = true;
        self
    }

    /// Allow the obsolete LOGIN mechanism, for a server that offers nothing better. It needs
    /// [`password`](Self::password) and [`tls`](Self::tls).
    #[must_use]
    pub fn allow_login(mut self) -> Self {
        self.login = true;
        self
    }

    /// Allow the vendor mechanism XOAUTH2, for a server without OAUTHBEARER. It needs
    /// [`oauth_token`](Self::oauth_token) and [`tls`](Self::tls).
    #[must_use]
    pub fn allow_xoauth2(mut self) -> Self {
        self.xoauth2 = true;
        self
    }

    /// Allow CRAM-MD5, for an old server that offers nothing better. It needs [`password`](Self::password). It is
    /// chosen without TLS too, since it does not send the password.
    #[cfg(feature = "cram-md5")]
    #[must_use]
    pub fn allow_cram_md5(mut self) -> Self {
        self.cram_md5 = true;
        self
    }

    /// The best of the `advertised` mechanism names that the client can use, or `None`.
    ///
    /// In order: EXTERNAL; SCRAM-SHA-256-PLUS and SCRAM-SHA-1-PLUS, which need TLS and channel binding;
    /// SCRAM-SHA-256; SCRAM-SHA-1; OAUTHBEARER; XOAUTH2; PLAIN; CRAM-MD5; LOGIN; ANONYMOUS. OAUTHBEARER, XOAUTH2,
    /// PLAIN and LOGIN need TLS. XOAUTH2, CRAM-MD5 and LOGIN are chosen only when the caller has allowed them.
    /// Names are compared exactly (RFC 4422 section 3.1), and one this crate does not build is passed over.
    ///
    /// SCRAM without TLS is chosen although an eavesdropper can then try passwords against the exchange
    /// (RFC 5802 section 9).
    #[must_use]
    pub fn select<'a>(&self, advertised: impl IntoIterator<Item = &'a str>) -> Option<Selected> {
        let mut seen = 0u16;
        for name in advertised {
            seen |= match name {
                "EXTERNAL" => EXTERNAL,
                "OAUTHBEARER" => OAUTHBEARER,
                "PLAIN" => PLAIN,
                "ANONYMOUS" => ANONYMOUS,
                "LOGIN" => LOGIN,
                "XOAUTH2" => XOAUTH2,
                #[cfg(feature = "cram-md5")]
                "CRAM-MD5" => CRAM_MD5,
                _ => {
                    let plus = if name.starts_with("SCRAM-") && name.ends_with("-PLUS") {
                        ANY_PLUS
                    } else {
                        0
                    };
                    let known = ScramMechanism::from_name(name).and_then(|m| {
                        SCRAM
                            .iter()
                            .find(|(_, hash, plus)| *hash == m.hash && *plus == m.plus)
                    });
                    plus | known.map_or(0, |(bit, ..)| *bit)
                }
            };
        }
        let binding = self.tls && self.binding;
        let has = |bit: u16| seen & bit != 0;

        if self.external && has(EXTERNAL) {
            return Some(Selected::External);
        }
        if self.password {
            let scram = SCRAM
                .iter()
                .find(|(bit, _, plus)| has(*bit) && (binding || !plus));
            if let Some(&(_, hash, plus)) = scram {
                return Some(Selected::Scram {
                    mechanism: ScramMechanism { hash, plus },
                    binding_not_offered: binding && !has(ANY_PLUS),
                });
            }
        }
        if self.tls && self.token && has(OAUTHBEARER) {
            return Some(Selected::OAuthBearer);
        }
        if self.tls && self.token && self.xoauth2 && has(XOAUTH2) {
            return Some(Selected::XOAuth2);
        }
        if self.tls && self.password && has(PLAIN) {
            return Some(Selected::Plain);
        }
        #[cfg(feature = "cram-md5")]
        if self.password && self.cram_md5 && has(CRAM_MD5) {
            return Some(Selected::CramMd5);
        }
        if self.tls && self.password && self.login && has(LOGIN) {
            return Some(Selected::Login);
        }
        (self.anonymous && has(ANONYMOUS)).then_some(Selected::Anonymous)
    }
}
