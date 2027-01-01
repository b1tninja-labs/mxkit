//! OAUTHBEARER (RFC 7628) and the vendor mechanism XOAUTH2, with the token syntax of RFC 6750 section 2.1.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::sasl::client::OneShot;
use crate::sasl::value::{field, required, saslname, unsaslname};
use crate::sasl::{ClientMechanism, Error, Secret};

/// The longest OAUTHBEARER client message accepted, in octets.
pub const MAX_OAUTH_MESSAGE: usize = 32 * 1024;
const MAX_TOKEN: usize = 16 * 1024;
const MAX_HOST: usize = 255;
const MAX_ERROR_RESULT: usize = 8 * 1024;
const MAX_PAIRS: usize = 16;

fn is_b64token(token: &str) -> bool {
    let body = token.trim_end_matches('=');
    !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
}

fn check_host(host: &str) -> Result<(), Error> {
    if host.len() > MAX_HOST {
        Err(Error::TooLong("host"))
    } else if host.is_empty() || !host.bytes().all(|b| b.is_ascii_graphic()) {
        Err(Error::Value("host"))
    } else {
        Ok(())
    }
}

/// The client side of OAUTHBEARER. The token is a bearer credential: RFC 7628 section 3 requires TLS.
///
/// When the server rejects the token it sends an error result as a challenge. [`respond`] keeps it (see
/// [`server_error`](Self::server_error)) and returns the single `%x01` that lets the server fail the exchange
/// (RFC 7628 section 3.2.3).
///
/// [`respond`]: ClientMechanism::respond
#[derive(Debug)]
pub struct OAuthBearerClient {
    exchange: OneShot,
    server_error: Option<Secret>,
}

impl OAuthBearerClient {
    /// Authenticate with `token`. `authzid` is the identity to act as, empty for none; `server` is the host and
    /// port the client connected to, which the server must check if it is given.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for a token that is not an RFC 6750 `b64token`, NUL, CR, LF or `%x01` in `authzid`, or a
    /// host that is not visible ASCII; [`Error::TooLong`] for an over-long value.
    pub fn new(token: &str, authzid: &str, server: Option<(&str, u16)>) -> Result<Self, Error> {
        if token.len() > MAX_TOKEN {
            return Err(Error::TooLong("token"));
        }
        if !is_b64token(token) {
            return Err(Error::Value("token"));
        }
        Self::build("Bearer ", token, authzid, server)
    }

    /// Send an empty `auth` value, which asks the server which scope and configuration it wants and always fails
    /// (RFC 7628 section 4.3).
    ///
    /// # Errors
    ///
    /// As for [`new`](Self::new).
    pub fn discovery(authzid: &str, server: Option<(&str, u16)>) -> Result<Self, Error> {
        Self::build("", "", authzid, server)
    }

    fn build(
        scheme: &str,
        token: &str,
        authzid: &str,
        server: Option<(&str, u16)>,
    ) -> Result<Self, Error> {
        field(authzid, "authorization identity")?;
        if authzid.contains('\u{1}') {
            return Err(Error::Value("authorization identity"));
        }
        let mut head = String::from("n,");
        if !authzid.is_empty() {
            head.push_str("a=");
            head.push_str(&saslname(authzid));
        }
        head.push_str(",\u{1}");
        if let Some((host, port)) = server {
            check_host(host)?;
            head.push_str("host=");
            head.push_str(host);
            head.push_str("\u{1}port=");
            head.push_str(&port.to_string());
            head.push('\u{1}');
        }
        head.push_str("auth=");
        let message = Secret::join(&[
            head.as_bytes(),
            scheme.as_bytes(),
            token.as_bytes(),
            b"\x01\x01",
        ]);
        Ok(Self {
            exchange: OneShot::Ready(message),
            server_error: None,
        })
    }

    /// The server's error result, JSON as received (RFC 7628 section 3.2.2), once it has sent one. It is the
    /// server's text: bounded to 8 KiB and not validated.
    #[must_use]
    pub fn server_error(&self) -> Option<&[u8]> {
        self.server_error.as_ref().map(Secret::as_bytes)
    }
}

impl ClientMechanism for OAuthBearerClient {
    fn name(&self) -> &'static str {
        "OAUTHBEARER"
    }

    fn initial_response(&mut self) -> Result<Option<Secret>, Error> {
        self.exchange.initial().map(Some)
    }

    fn respond(&mut self, challenge: &[u8]) -> Result<Secret, Error> {
        if matches!(self.exchange, OneShot::Sent) && !challenge.is_empty() {
            self.exchange = OneShot::Over;
            if challenge.len() > MAX_ERROR_RESULT {
                return Err(Error::TooLong("error result"));
            }
            self.server_error = Some(Secret::join(&[challenge]));
            return Ok(Secret::join(&[b"\x01"]));
        }
        self.exchange.respond(challenge)
    }

    fn success(&mut self, data: Option<&[u8]>) -> Result<(), Error> {
        if self.server_error.is_some() {
            return Err(Error::Rejected);
        }
        self.exchange.success(data)
    }
}

/// The client side of XOAUTH2, a vendor mechanism that came before OAUTHBEARER and that large providers still
/// offer (Google, "XOAUTH2 mechanism"; no RFC). Prefer [`OAuthBearerClient`].
/// [`Selector`](crate::sasl::Selector) chooses it only after [`allow_xoauth2`](crate::sasl::Selector::allow_xoauth2). The token
/// is a bearer credential: run it only over TLS.
///
/// When the server rejects the token it sends an error result as a challenge. [`respond`] keeps it (see
/// [`server_error`](Self::server_error)) and returns the empty response that lets the server fail the exchange.
///
/// [`respond`]: ClientMechanism::respond
#[derive(Debug)]
pub struct XOAuth2Client {
    exchange: OneShot,
    server_error: Option<Secret>,
}

impl XOAuth2Client {
    /// Authenticate as `user`, usually an email address, with the access token `token`.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for an empty `user`, NUL, CR, LF or `%x01` in it, or a token that is not an RFC 6750
    /// `b64token`; [`Error::TooLong`] for an over-long value.
    pub fn new(user: &str, token: &str) -> Result<Self, Error> {
        required(user, "user name")?;
        if user.contains('\u{1}') {
            return Err(Error::Value("user name"));
        }
        if token.len() > MAX_TOKEN {
            return Err(Error::TooLong("token"));
        }
        if !is_b64token(token) {
            return Err(Error::Value("token"));
        }
        Ok(Self {
            exchange: OneShot::Ready(Secret::join(&[
                b"user=",
                user.as_bytes(),
                b"\x01auth=Bearer ",
                token.as_bytes(),
                b"\x01\x01",
            ])),
            server_error: None,
        })
    }

    /// The server's error result, JSON as received, once it has sent one. It is the server's text: bounded to 8 KiB
    /// and not validated.
    #[must_use]
    pub fn server_error(&self) -> Option<&[u8]> {
        self.server_error.as_ref().map(Secret::as_bytes)
    }
}

impl ClientMechanism for XOAuth2Client {
    fn name(&self) -> &'static str {
        "XOAUTH2"
    }

    fn initial_response(&mut self) -> Result<Option<Secret>, Error> {
        self.exchange.initial().map(Some)
    }

    fn respond(&mut self, challenge: &[u8]) -> Result<Secret, Error> {
        if matches!(self.exchange, OneShot::Sent) && !challenge.is_empty() {
            self.exchange = OneShot::Over;
            if challenge.len() > MAX_ERROR_RESULT {
                return Err(Error::TooLong("error result"));
            }
            self.server_error = Some(Secret::join(&[challenge]));
            return Ok(OneShot::empty());
        }
        self.exchange.respond(challenge)
    }

    fn success(&mut self, data: Option<&[u8]>) -> Result<(), Error> {
        if self.server_error.is_some() {
            return Err(Error::Rejected);
        }
        self.exchange.success(data)
    }
}

/// What an OAUTHBEARER client sent, on the server side.
///
/// The server validates the token, checks `host` and `port` against what it knows of itself, and decides whether
/// the token's identity may act as `authzid` (RFC 7628 section 3.2). To reject, it sends
/// [`oauth_error_result`] as a challenge and then fails the exchange whatever the client answers.
#[derive(Debug, Clone)]
pub struct OAuthRequest {
    /// The identity to act as, when the client named one.
    pub authzid: Option<String>,
    /// The `host` value.
    pub host: Option<String>,
    /// The `port` value.
    pub port: Option<u16>,
    /// The bearer token; `None` when `auth` is empty, which is a request for discovery information.
    pub token: Option<Secret>,
}

impl OAuthRequest {
    /// Read the client's first message. Unknown keys are ignored, as RFC 7628 section 3.1 requires.
    ///
    /// # Errors
    ///
    /// [`Error::TooLong`], or [`Error::Syntax`] for a message outside the grammar of section 3.1, a repeated
    /// `auth`, `host` or `port`, a missing `auth`, or an `auth` that is not a bearer credential.
    pub fn parse(message: &[u8]) -> Result<Self, Error> {
        if message.len() > MAX_OAUTH_MESSAGE {
            return Err(Error::TooLong("OAUTHBEARER message"));
        }
        let text = core::str::from_utf8(message).map_err(|_| Error::Syntax("not UTF-8"))?;
        let (header, body) = text
            .split_once('\u{1}')
            .ok_or(Error::Syntax("no separator after the GS2 header"))?;
        let authzid = gs2_authzid(header)?;
        let pairs = body.strip_suffix("\u{1}\u{1}").ok_or(Error::Syntax(
            "the message does not end with two separators",
        ))?;
        let (mut auth, mut host, mut port) = (None, None, None);
        for (n, pair) in pairs.split('\u{1}').enumerate() {
            if n == MAX_PAIRS {
                return Err(Error::TooLong("list of key/value pairs"));
            }
            let (key, value) = pair
                .split_once('=')
                .ok_or(Error::Syntax("pair without ="))?;
            if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Err(Error::Syntax("key"));
            }
            if !value
                .bytes()
                .all(|b| b.is_ascii_graphic() || b" \t\r\n".contains(&b))
            {
                return Err(Error::Syntax("value"));
            }
            let slot = match key {
                "auth" => &mut auth,
                "host" => &mut host,
                "port" => &mut port,
                _ => continue,
            };
            if slot.replace(value).is_some() {
                return Err(Error::Syntax("repeated key"));
            }
        }
        let auth = auth.ok_or(Error::Syntax("no auth value"))?;
        let token = if auth.is_empty() {
            None
        } else {
            Some(bearer(auth)?)
        };
        if let Some(host) = host {
            check_host(host).map_err(|_| Error::Syntax("host"))?;
        }
        let port = match port {
            None => None,
            Some(p) => Some(
                p.parse::<u16>()
                    .ok()
                    .filter(|n| n.to_string() == p)
                    .ok_or(Error::Syntax("port"))?,
            ),
        };
        Ok(Self {
            authzid,
            host: host.map(ToString::to_string),
            port,
            token,
        })
    }
}

fn gs2_authzid(header: &str) -> Result<Option<String>, Error> {
    let bad = Error::Syntax("GS2 header");
    let rest = header
        .strip_prefix("n,")
        .or_else(|| header.strip_prefix("y,"))
        .and_then(|r| r.strip_suffix(','))
        .ok_or(bad)?;
    if rest.is_empty() {
        return Ok(None);
    }
    let name = rest.strip_prefix("a=").ok_or(bad)?;
    unsaslname(name).map(Some).ok_or(bad)
}

/// The scheme name is case-insensitive (RFC 7628 section 4).
fn bearer(auth: &str) -> Result<Secret, Error> {
    let bad = Error::Syntax("auth is not a bearer credential");
    let (scheme, token) = auth.split_once(' ').ok_or(bad)?;
    let token = token.trim_start_matches(' ');
    if !scheme.eq_ignore_ascii_case("bearer") || token.len() > MAX_TOKEN || !is_b64token(token) {
        return Err(bad);
    }
    Ok(Secret::join(&[token.as_bytes()]))
}

/// The JSON error result a server sends before failing an exchange (RFC 7628 section 3.2.2).
///
/// `status` is an OAuth error code; `scope` and `openid_configuration` are left out when `None`.
///
/// # Errors
///
/// [`Error::Value`] for a value that would need JSON escaping (a quote, a backslash, a control character or
/// non-ASCII) or an empty `status`; [`Error::TooLong`] past 8 KiB in all.
pub fn oauth_error_result(
    status: &str,
    scope: Option<&str>,
    openid_configuration: Option<&str>,
) -> Result<Vec<u8>, Error> {
    if status.is_empty() {
        return Err(Error::Value("status"));
    }
    let mut out = String::from("{");
    for (name, value) in [
        ("status", Some(status)),
        ("scope", scope),
        ("openid-configuration", openid_configuration),
    ] {
        let Some(value) = value else { continue };
        if value.len() > MAX_ERROR_RESULT {
            return Err(Error::TooLong(name));
        }
        if !value
            .bytes()
            .all(|b| (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\')
        {
            return Err(Error::Value(name));
        }
        if out.len() > 1 {
            out.push(',');
        }
        for part in ["\"", name, "\":\"", value, "\""] {
            out.push_str(part);
        }
    }
    out.push('}');
    if out.len() > MAX_ERROR_RESULT {
        return Err(Error::TooLong("error result"));
    }
    Ok(out.into_bytes())
}
