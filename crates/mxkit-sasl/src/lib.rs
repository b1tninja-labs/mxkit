//! SASL mechanisms for mail protocols, as sans-I/O client and server state machines.
//!
//! The crate deals in mechanism octets only. A protocol crate carries them: it sends the mechanism name, base64
//! encodes what a mechanism returns and decodes what the peer sent ([`mxkit_core::base64`] does both), and
//! reports the outcome.
//!
//! On the client side every mechanism is a [`ClientMechanism`]. LOGIN, XOAUTH2 and CRAM-MD5 (the last behind the
//! cargo feature `cram-md5`) are client only, for old or vendor servers. On the server side each mechanism has its
//! own type, since what the server must look up differs: [`PlainRequest`], [`external_authzid`], [`anonymous_trace`],
//! [`OAuthRequest`] and [`ScramServer`].
//!
//! [`Selector`] chooses a mechanism from the list a server advertises. [`saslprep_query`] and [`saslprep_stored`]
//! prepare user names and passwords (RFC 4013), as SCRAM does itself.
//!
//! Nothing here does I/O, reads a clock or draws random numbers: the caller supplies nonces. PLAIN, LOGIN,
//! OAUTHBEARER and XOAUTH2 send a reusable secret, so the protocol crate must run them over TLS; the others should too.
//!
//! ```
//! use mxkit_sasl::{ClientMechanism, PlainClient};
//!
//! let mut client = PlainClient::new("", "tim", "tanstaaftanstaaf").unwrap();
//! assert_eq!(client.name(), "PLAIN");
//! let first = client.initial_response().unwrap().unwrap();
//! assert_eq!(first.as_bytes(), b"\0tim\0tanstaaftanstaaf");
//! client.success(None).unwrap();
//! ```

#![no_std]

extern crate alloc;

mod anonymous;
mod client;
#[cfg(feature = "cram-md5")]
mod cram_md5;
mod error;
mod external;
mod login;
mod oauth;
mod plain;
mod saslprep;
#[allow(clippy::unreadable_literal, reason = "generated")]
mod saslprep_tables;
mod scram;
mod secret;
mod select;
mod value;

pub use anonymous::{AnonymousClient, anonymous_trace};
pub use client::ClientMechanism;
#[cfg(feature = "cram-md5")]
pub use cram_md5::CramMd5Client;
pub use error::{Error, ScramFailure};
pub use external::{ExternalClient, external_authzid};
pub use login::LoginClient;
pub use oauth::{
    MAX_OAUTH_MESSAGE, OAuthBearerClient, OAuthRequest, XOAuth2Client, oauth_error_result,
};
pub use plain::{PlainClient, PlainRequest};
pub use saslprep::{saslprep_query, saslprep_stored};
pub use scram::{
    ChannelBinding, DEFAULT_MAX_ITERATIONS, MAX_SCRAM_MESSAGE, MIN_ITERATIONS, ScramClient,
    ScramCredentials, ScramHash, ScramIdentity, ScramMechanism, ScramServer,
};
pub use secret::Secret;
pub use select::{Selected, Selector};
pub use value::MAX_FIELD;
