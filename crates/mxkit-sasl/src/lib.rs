//! SASL mechanisms for mail protocols, as sans-I/O client and server state machines.
//!
//! The crate deals in mechanism octets only. A protocol crate carries them: it sends the mechanism name, base64
//! encodes what a mechanism returns and decodes what the peer sent ([`mxkit_core::base64`] does both), and
//! reports the outcome.
//!
//! On the client side every mechanism is a [`ClientMechanism`]. On the server side each mechanism has its own
//! type, since what the server must look up differs: [`PlainRequest`], [`external_authzid`], [`anonymous_trace`],
//! [`OAuthRequest`] and [`ScramServer`].
//!
//! [`Selector`] chooses a mechanism from the list a server advertises.
//!
//! Nothing here does I/O, reads a clock or draws random numbers: the caller supplies nonces. PLAIN and
//! OAUTHBEARER send a reusable secret, so the protocol crate must run them over TLS; the others should too.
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
mod error;
mod external;
mod oauth;
mod plain;
mod scram;
mod secret;
mod select;
mod value;

pub use anonymous::{AnonymousClient, anonymous_trace};
pub use client::ClientMechanism;
pub use error::{Error, ScramFailure};
pub use external::{ExternalClient, external_authzid};
pub use oauth::{MAX_OAUTH_MESSAGE, OAuthBearerClient, OAuthRequest, oauth_error_result};
pub use plain::{PlainClient, PlainRequest};
pub use scram::{
    ChannelBinding, DEFAULT_MAX_ITERATIONS, MAX_SCRAM_MESSAGE, MIN_ITERATIONS, ScramClient,
    ScramCredentials, ScramHash, ScramIdentity, ScramMechanism, ScramServer,
};
pub use secret::Secret;
pub use select::{Selected, Selector};
pub use value::MAX_FIELD;
