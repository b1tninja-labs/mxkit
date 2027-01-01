//! SCRAM with SHA-1 (RFC 5802) and SHA-256 (RFC 7677), both sides, with channel binding (RFC 9266).

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use crate::base64;
use cryptokit::ct;
use cryptokit::hash::{Digest, Hash};
use cryptokit::hmac::Hmac;
use cryptokit::sha1::Sha1;
use cryptokit::sha2::Sha256;

use crate::sasl::client::OneShot;
use crate::sasl::value::{required, saslname, unsaslname};
use crate::sasl::{ClientMechanism, Error, ScramFailure, Secret, saslprep_query, saslprep_stored};

/// The smallest iteration count a client accepts by default, and the smallest
/// [`ScramCredentials::derive`] uses: what RFC 5802 section 5.1 and RFC 7677 section 3 say a server should announce.
pub const MIN_ITERATIONS: u32 = 4096;
/// The largest iteration count accepted by default. A hostile server can otherwise make the client compute for
/// as long as it likes (RFC 5802 section 9).
pub const DEFAULT_MAX_ITERATIONS: u32 = 1_000_000;
/// The longest SCRAM message accepted, in octets.
pub const MAX_SCRAM_MESSAGE: usize = 8192;

/// The shortest nonce accepted from the caller, in characters.
const MIN_NONCE: usize = 16;
/// The longest nonce part accepted from either side.
const MAX_NONCE: usize = 256;
/// RFC 5802 erratum 2652 recommends refusing salts shorter than 2.
const MIN_SALT: usize = 2;
const MAX_SALT: usize = 1024;
/// The shortest secret [`ScramCredentials::decoy`] takes.
const MIN_DECOY_SECRET: usize = 16;
const MAX_BINDING_DATA: usize = 1024;
const MAX_BINDING_NAME: usize = 64;

/// The hash function of a SCRAM mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScramHash {
    /// SCRAM-SHA-1.
    Sha1,
    /// SCRAM-SHA-256.
    Sha256,
}

/// `Hi()` of RFC 5802 section 2.2: PBKDF2 (RFC 8018) with HMAC and one output block.
fn hi<H: Hash>(password: &[u8], salt: &[u8], iterations: u32) -> Secret {
    let keyed = Hmac::<H>::new(password);
    let mut mac = keyed.clone();
    mac.update(salt);
    mac.update(&1u32.to_be_bytes());
    let mut u = mac.finalize();
    let mut acc = u.as_bytes().to_vec();
    for _ in 1..iterations {
        let mut mac = keyed.clone();
        mac.update(u.as_bytes());
        u = mac.finalize();
        for (a, b) in acc.iter_mut().zip(u.as_bytes()) {
            *a ^= b;
        }
    }
    Secret::new(acc)
}

impl ScramHash {
    fn len(self) -> usize {
        match self {
            Self::Sha1 => Sha1::OUTPUT_LEN,
            Self::Sha256 => Sha256::OUTPUT_LEN,
        }
    }

    fn h(self, data: &[u8]) -> Digest {
        match self {
            Self::Sha1 => Sha1::digest(data),
            Self::Sha256 => Sha256::digest(data),
        }
    }

    fn hmac(self, key: &[u8], data: &[u8]) -> Digest {
        match self {
            Self::Sha1 => Hmac::<Sha1>::mac(key, data),
            Self::Sha256 => Hmac::<Sha256>::mac(key, data),
        }
    }

    fn salted_password(self, password: &[u8], salt: &[u8], iterations: u32) -> Secret {
        match self {
            Self::Sha1 => hi::<Sha1>(password, salt, iterations),
            Self::Sha256 => hi::<Sha256>(password, salt, iterations),
        }
    }
}

/// A SCRAM mechanism: a hash, and whether it is the channel-binding `-PLUS` variant (RFC 5802 section 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScramMechanism {
    /// The hash function.
    pub hash: ScramHash,
    /// Whether this is the `-PLUS` variant.
    pub plus: bool,
}

const NAMES: [(ScramHash, bool, &str); 4] = [
    (ScramHash::Sha1, false, "SCRAM-SHA-1"),
    (ScramHash::Sha1, true, "SCRAM-SHA-1-PLUS"),
    (ScramHash::Sha256, false, "SCRAM-SHA-256"),
    (ScramHash::Sha256, true, "SCRAM-SHA-256-PLUS"),
];

impl ScramMechanism {
    /// The registered name.
    #[must_use]
    pub fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|(h, p, _)| *h == self.hash && *p == self.plus)
            .map_or("", |(_, _, n)| n)
    }

    /// The mechanism with this exact name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        NAMES
            .iter()
            .find(|(_, _, n)| *n == name)
            .map(|&(hash, plus, _)| Self { hash, plus })
    }
}

/// What a client says about channel binding (RFC 5802 section 6). The binding data comes from the TLS layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelBinding<'a> {
    /// The client cannot do channel binding: flag `n`.
    Unsupported,
    /// The client can, but the server offered no `-PLUS` mechanism: flag `y`. A server that does support it
    /// fails the exchange, which catches a mechanism list edited on the way.
    NotOffered,
    /// Bind to the channel: flag `p`, and the `-PLUS` mechanism.
    Bound {
        /// The registered binding type: `tls-exporter` over TLS 1.3 (RFC 9266), `tls-unique` or
        /// `tls-server-end-point` over earlier versions (RFC 5929).
        kind: &'a str,
        /// The binding data of this connection.
        data: &'a [u8],
    },
}

/// A prepared user name or password: not empty, and any refusal names which of the two it was.
fn prepared(
    value: &str,
    prepare: fn(&str) -> Result<Secret, Error>,
    what: &'static str,
) -> Result<Secret, Error> {
    match prepare(value) {
        Ok(out) if !out.as_bytes().is_empty() => Ok(out),
        Err(Error::TooLong(_)) => Err(Error::TooLong(what)),
        _ => Err(Error::Value(what)),
    }
}

/// A user name as a query string (RFC 5802 section 5.1).
fn prepared_name(value: &str) -> Result<String, Error> {
    let name = prepared(value, saslprep_query, "user name")?;
    core::str::from_utf8(name.as_bytes())
        .map(ToString::to_string)
        .map_err(|_| Error::Value("user name"))
}

fn check_binding(kind: &str, data: &[u8]) -> Result<(), Error> {
    let name_ok = !kind.is_empty()
        && kind.len() <= MAX_BINDING_NAME
        && kind
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !name_ok {
        return Err(Error::Value("channel binding type"));
    }
    if data.is_empty() || data.len() > MAX_BINDING_DATA {
        return Err(Error::Value("channel binding data"));
    }
    Ok(())
}

fn is_nonce(nonce: &str) -> bool {
    nonce.bytes().all(|b| b.is_ascii_graphic() && b != b',')
}

fn check_caller_nonce(nonce: &str) -> Result<(), Error> {
    if nonce.len() < MIN_NONCE || nonce.len() > MAX_NONCE || !is_nonce(nonce) {
        return Err(Error::Value("nonce"));
    }
    Ok(())
}

fn message_text(message: &[u8]) -> Result<&str, Error> {
    if message.len() > MAX_SCRAM_MESSAGE {
        return Err(Error::TooLong("SCRAM message"));
    }
    let text = core::str::from_utf8(message).map_err(|_| Error::Syntax("not UTF-8"))?;
    if text.contains('\0') {
        return Err(Error::Syntax("NUL"));
    }
    Ok(text)
}

/// The next attribute, which must be `name`.
fn attr<'a>(parts: &mut core::str::Split<'a, char>, name: &str) -> Result<&'a str, Error> {
    let part = parts.next().ok_or(Error::Syntax("missing attribute"))?;
    if part.starts_with("m=") {
        return Err(Error::Scram(ScramFailure::ExtensionsNotSupported));
    }
    part.strip_prefix(name)
        .and_then(|p| p.strip_prefix('='))
        .ok_or(Error::Syntax("unexpected attribute"))
}

/// Unknown optional extensions are ignored (RFC 5802 section 5.1) but must still be attributes.
fn extensions(parts: core::str::Split<'_, char>) -> Result<(), Error> {
    for part in parts {
        match part.as_bytes() {
            [b'm', b'=', ..] => {
                return Err(Error::Scram(ScramFailure::ExtensionsNotSupported));
            }
            [name, b'=', _, ..] if name.is_ascii_alphabetic() => {}
            _ => return Err(Error::Syntax("extension")),
        }
    }
    Ok(())
}

fn xor(a: &[u8], b: &[u8]) -> Secret {
    Secret::new(a.iter().zip(b).map(|(x, y)| x ^ y).collect())
}

/// The client side of a SCRAM mechanism.
///
/// The exchange is complete only when [`success`](ClientMechanism::success) returns `Ok`, which needs the
/// server's signature, either there as additional data or in an earlier challenge.
///
/// User name and password are prepared with `SASLprep` (RFC 4013): the name as a query and sent in that form, the
/// password as a stored string (RFC 5802 sections 2.2 and 5.1). So a password holding a code point that Unicode 3.2
/// does not assign, most emoji among them, is refused. The authorization identity is sent as given.
pub struct ScramClient {
    mechanism: ScramMechanism,
    min_iterations: u32,
    max_iterations: u32,
    username: String,
    password: Secret,
    nonce: String,
    authzid: String,
    cbind_flag: String,
    cbind_data: Vec<u8>,
    state: ClientState,
}

enum ClientState {
    Start,
    SentFirst { gs2: String, bare: String },
    SentFinal { server_signature: Digest },
    Verified,
    Over,
}

impl fmt::Debug for ScramClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScramClient")
            .field("mechanism", &self.mechanism.name())
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl ScramClient {
    /// A client with no authorization identity, no channel binding and the default iteration bounds.
    ///
    /// `nonce` must be fresh and unpredictable for every exchange (RFC 5802 section 5.1): 16 to 256 printable
    /// ASCII characters without a comma, for instance the base64 of 18 or more random octets. This crate has no
    /// random source and cannot check that it is random.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for a `username` or `password` that `SASLprep` refuses or leaves empty, or a bad `nonce`;
    /// [`Error::TooLong`] past [`MAX_FIELD`](crate::sasl::MAX_FIELD).
    pub fn new(
        hash: ScramHash,
        username: &str,
        password: &str,
        nonce: &str,
    ) -> Result<Self, Error> {
        let username = prepared_name(username)?;
        let password = prepared(password, saslprep_stored, "password")?;
        check_caller_nonce(nonce)?;
        Ok(Self {
            mechanism: ScramMechanism { hash, plus: false },
            min_iterations: MIN_ITERATIONS,
            max_iterations: DEFAULT_MAX_ITERATIONS,
            username,
            password,
            nonce: nonce.to_string(),
            authzid: String::new(),
            cbind_flag: String::from("n"),
            cbind_data: Vec::new(),
            state: ClientState::Start,
        })
    }

    /// Ask to act as `authzid`.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] when empty or holding NUL, CR or LF; [`Error::TooLong`] past [`MAX_FIELD`](crate::sasl::MAX_FIELD).
    pub fn authzid(mut self, authzid: &str) -> Result<Self, Error> {
        required(authzid, "authorization identity")?;
        self.authzid = authzid.to_string();
        Ok(self)
    }

    /// Say what the client does about channel binding. [`ChannelBinding::Bound`] selects the `-PLUS` mechanism,
    /// so set it before reading [`name`](ClientMechanism::name).
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for a binding type that is not a `cb-name`, or data that is empty or over 1024 octets.
    pub fn channel_binding(mut self, binding: ChannelBinding<'_>) -> Result<Self, Error> {
        self.cbind_data.clear();
        self.mechanism.plus = false;
        self.cbind_flag = match binding {
            ChannelBinding::Unsupported => String::from("n"),
            ChannelBinding::NotOffered => String::from("y"),
            ChannelBinding::Bound { kind, data } => {
                check_binding(kind, data)?;
                self.cbind_data.extend_from_slice(data);
                self.mechanism.plus = true;
                let mut flag = String::from("p=");
                flag.push_str(kind);
                flag
            }
        };
        Ok(self)
    }

    /// Accept iteration counts from `min` to `max` in place of the defaults. Lowering `min` below
    /// [`MIN_ITERATIONS`] makes an eavesdropper's or impostor's dictionary attack cheaper.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] when `min` is zero or above `max`.
    pub fn iteration_bounds(mut self, min: u32, max: u32) -> Result<Self, Error> {
        if min == 0 || min > max {
            return Err(Error::Value("iteration bounds"));
        }
        self.min_iterations = min;
        self.max_iterations = max;
        Ok(self)
    }

    fn first(&mut self) -> Result<Secret, Error> {
        let ClientState::Start = core::mem::replace(&mut self.state, ClientState::Over) else {
            return Err(Error::Unexpected);
        };
        let mut gs2 = self.cbind_flag.clone();
        gs2.push(',');
        if !self.authzid.is_empty() {
            gs2.push_str("a=");
            gs2.push_str(&saslname(&self.authzid));
        }
        gs2.push(',');
        let mut bare = String::from("n=");
        bare.push_str(&saslname(&self.username));
        bare.push_str(",r=");
        bare.push_str(&self.nonce);
        let message = Secret::join(&[gs2.as_bytes(), bare.as_bytes()]);
        self.state = ClientState::SentFirst { gs2, bare };
        Ok(message)
    }

    fn final_message(&mut self, gs2: &str, bare: &str, challenge: &[u8]) -> Result<Secret, Error> {
        let server_first = message_text(challenge)?;
        if let Some(rest) = server_first.strip_prefix("e=") {
            let value = rest.split(',').next().unwrap_or_default();
            return Err(Error::ServerError(ScramFailure::from_value(value)));
        }
        let mut parts = server_first.split(',');
        let nonce = attr(&mut parts, "r")?;
        let salt = attr(&mut parts, "s")?;
        let count = attr(&mut parts, "i")?;
        extensions(parts)?;
        // The server's part is one or more characters (erratum 2651).
        let extends = nonce.len() > self.nonce.len() && nonce.starts_with(&self.nonce);
        if !extends || nonce.len() > self.nonce.len() + MAX_NONCE || !is_nonce(nonce) {
            return Err(Error::Nonce);
        }
        if salt.len() > MAX_SALT.div_ceil(3) * 4 {
            return Err(Error::TooLong("salt"));
        }
        let salt = base64::decode(salt.as_bytes()).map_err(|_| Error::Syntax("salt"))?;
        if salt.len() < MIN_SALT {
            return Err(Error::Syntax("salt too short"));
        }
        if salt.len() > MAX_SALT {
            return Err(Error::TooLong("salt"));
        }
        if !count.starts_with(|c: char| ('1'..='9').contains(&c))
            || !count.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(Error::Syntax("iteration count"));
        }
        let iterations: u32 = count.parse().map_err(|_| Error::Iterations)?;
        if iterations < self.min_iterations || iterations > self.max_iterations {
            return Err(Error::Iterations);
        }

        let hash = self.mechanism.hash;
        let salted = hash.salted_password(self.password.as_bytes(), &salt, iterations);
        self.password = OneShot::empty();
        let client_key = hash.hmac(salted.as_bytes(), b"Client Key");
        let stored_key = hash.h(client_key.as_bytes());
        let server_key = hash.hmac(salted.as_bytes(), b"Server Key");

        let cbind_input = Secret::join(&[gs2.as_bytes(), &self.cbind_data]);
        let mut without_proof = String::from("c=");
        without_proof.push_str(&base64::encode(cbind_input.as_bytes()));
        without_proof.push_str(",r=");
        without_proof.push_str(nonce);
        let auth_message = [bare, server_first, &without_proof].join(",");

        let signature = hash.hmac(stored_key.as_bytes(), auth_message.as_bytes());
        let proof = xor(client_key.as_bytes(), signature.as_bytes());
        let server_signature = hash.hmac(server_key.as_bytes(), auth_message.as_bytes());
        let proof = base64::encode(proof.as_bytes());
        self.state = ClientState::SentFinal { server_signature };
        Ok(Secret::join(&[
            without_proof.as_bytes(),
            b",p=",
            proof.as_bytes(),
        ]))
    }

    fn verify(&mut self, expected: &Digest, data: &[u8]) -> Result<(), Error> {
        let server_final = message_text(data)?;
        let mut parts = server_final.split(',');
        let first = parts.next().unwrap_or_default();
        if let Some(value) = first.strip_prefix("e=") {
            return Err(Error::ServerError(ScramFailure::from_value(value)));
        }
        let verifier = first.strip_prefix("v=").ok_or(Error::ServerSignature)?;
        extensions(parts)?;
        let got = base64::decode(verifier.as_bytes()).map_err(|_| Error::ServerSignature)?;
        if !ct::eq(expected.as_bytes(), &got) {
            return Err(Error::ServerSignature);
        }
        self.state = ClientState::Verified;
        Ok(())
    }
}

impl ClientMechanism for ScramClient {
    fn name(&self) -> &'static str {
        self.mechanism.name()
    }

    fn initial_response(&mut self) -> Result<Option<Secret>, Error> {
        self.first().map(Some)
    }

    fn respond(&mut self, challenge: &[u8]) -> Result<Secret, Error> {
        if matches!(self.state, ClientState::Start) && challenge.is_empty() {
            return self.first();
        }
        match core::mem::replace(&mut self.state, ClientState::Over) {
            ClientState::SentFirst { gs2, bare } => self.final_message(&gs2, &bare, challenge),
            // The server's final message sent as a challenge, answered empty (RFC 4422 section 3).
            ClientState::SentFinal { server_signature } => {
                self.verify(&server_signature, challenge)?;
                Ok(OneShot::empty())
            }
            _ => Err(Error::Unexpected),
        }
    }

    fn success(&mut self, data: Option<&[u8]>) -> Result<(), Error> {
        let data = data.filter(|d| !d.is_empty());
        match (core::mem::replace(&mut self.state, ClientState::Over), data) {
            (ClientState::SentFinal { server_signature }, Some(data)) => {
                self.verify(&server_signature, data)?;
                self.state = ClientState::Over;
                Ok(())
            }
            (ClientState::Verified, None) => Ok(()),
            (ClientState::Verified, Some(_)) => Err(Error::Unexpected),
            _ => Err(Error::ServerSignature),
        }
    }
}

/// What a SCRAM server stores for one user and hash (RFC 5802 section 2.1): no password.
///
/// The keys are secret: whoever has them and sees one exchange can impersonate the user (RFC 5802 section 9).
#[derive(Clone)]
pub struct ScramCredentials {
    hash: ScramHash,
    salt: Vec<u8>,
    iterations: u32,
    stored_key: Secret,
    server_key: Secret,
}

impl fmt::Debug for ScramCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScramCredentials")
            .field("hash", &self.hash)
            .field("iterations", &self.iterations)
            .finish_non_exhaustive()
    }
}

impl ScramCredentials {
    /// Derive what to store from a password, which is prepared as a stored string with `SASLprep`
    /// ([`saslprep_stored`](crate::sasl::saslprep_stored)). `salt` is random and per user.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for a password that `SASLprep` refuses or leaves empty, or a salt of fewer than 2 or more
    /// than 1024 octets; [`Error::TooLong`] for a password past [`MAX_FIELD`](crate::sasl::MAX_FIELD); [`Error::Iterations`] outside [`MIN_ITERATIONS`] to [`DEFAULT_MAX_ITERATIONS`].
    pub fn derive(
        hash: ScramHash,
        password: &str,
        salt: &[u8],
        iterations: u32,
    ) -> Result<Self, Error> {
        let password = prepared(password, saslprep_stored, "password")?;
        if !(MIN_SALT..=MAX_SALT).contains(&salt.len()) {
            return Err(Error::Value("salt"));
        }
        if !(MIN_ITERATIONS..=DEFAULT_MAX_ITERATIONS).contains(&iterations) {
            return Err(Error::Iterations);
        }
        let salted = hash.salted_password(password.as_bytes(), salt, iterations);
        let client_key = hash.hmac(salted.as_bytes(), b"Client Key");
        Ok(Self {
            hash,
            salt: salt.to_vec(),
            iterations,
            stored_key: Secret::join(&[hash.h(client_key.as_bytes()).as_bytes()]),
            server_key: Secret::join(&[hash.hmac(salted.as_bytes(), b"Server Key").as_bytes()]),
        })
    }

    /// Credentials read back from storage.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for a key that is not the hash's length or a salt out of bounds; [`Error::Iterations`]
    /// for zero or more than [`DEFAULT_MAX_ITERATIONS`].
    pub fn from_parts(
        hash: ScramHash,
        salt: &[u8],
        iterations: u32,
        stored_key: &[u8],
        server_key: &[u8],
    ) -> Result<Self, Error> {
        if stored_key.len() != hash.len() || server_key.len() != hash.len() {
            return Err(Error::Value("key length"));
        }
        if !(MIN_SALT..=MAX_SALT).contains(&salt.len()) {
            return Err(Error::Value("salt"));
        }
        if !(1..=DEFAULT_MAX_ITERATIONS).contains(&iterations) {
            return Err(Error::Iterations);
        }
        Ok(Self {
            hash,
            salt: salt.to_vec(),
            iterations,
            stored_key: Secret::join(&[stored_key]),
            server_key: Secret::join(&[server_key]),
        })
    }

    /// Made-up credentials for a user the server does not have, so that the exchange for one runs like any
    /// other and ends in [`ScramFailure::InvalidProof`] (RFC 5802 sections 7 and 9).
    ///
    /// The salt and keys are HMACs of `username` under `server_secret`: the same name gets the same salt every
    /// time, as a real one would, and no password matches the keys. `server_secret` is at least 16 random
    /// octets that are used for nothing else and stay the same across restarts and servers; a changed salt
    /// gives a made-up user away. Give `salt_len` and `iterations` as real users have them, and pass the name
    /// normalised the way the lookup of real users normalises it. To keep the two cases alike in time, make
    /// these credentials before looking the user up, whether or not the lookup then succeeds.
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for a secret under 16 octets or a `salt_len` outside 2 to 1024;
    /// [`Error::Iterations`] for zero or more than [`DEFAULT_MAX_ITERATIONS`].
    pub fn decoy(
        hash: ScramHash,
        server_secret: &[u8],
        username: &str,
        salt_len: usize,
        iterations: u32,
    ) -> Result<Self, Error> {
        if server_secret.len() < MIN_DECOY_SECRET {
            return Err(Error::Value("decoy secret"));
        }
        if !(MIN_SALT..=MAX_SALT).contains(&salt_len) {
            return Err(Error::Value("salt"));
        }
        if !(1..=DEFAULT_MAX_ITERATIONS).contains(&iterations) {
            return Err(Error::Iterations);
        }
        // One value per purpose, hash and block. The name comes last, so no two inputs run together.
        let derive = |purpose: &[u8], block: u8| {
            let name = ScramMechanism { hash, plus: false }.name();
            let input = [
                b"mxkit decoy\0".as_slice(),
                purpose,
                b"\0",
                name.as_bytes(),
                b"\0",
                &[block],
                username.as_bytes(),
            ]
            .concat();
            hash.hmac(server_secret, &input)
        };
        let mut salt = Vec::with_capacity(salt_len);
        for block in 0..=u8::MAX {
            if salt.len() >= salt_len {
                break;
            }
            let octets = derive(b"salt", block);
            let take = octets.as_bytes().len().min(salt_len - salt.len());
            salt.extend_from_slice(&octets.as_bytes()[..take]);
        }
        Ok(Self {
            hash,
            salt,
            iterations,
            stored_key: Secret::join(&[derive(b"stored key", 0).as_bytes()]),
            server_key: Secret::join(&[derive(b"server key", 0).as_bytes()]),
        })
    }

    /// The salt.
    #[must_use]
    pub fn salt(&self) -> &[u8] {
        &self.salt
    }

    /// The iteration count.
    #[must_use]
    pub fn iterations(&self) -> u32 {
        self.iterations
    }

    /// `StoredKey`.
    #[must_use]
    pub fn stored_key(&self) -> &[u8] {
        self.stored_key.as_bytes()
    }

    /// `ServerKey`.
    #[must_use]
    pub fn server_key(&self) -> &[u8] {
        self.server_key.as_bytes()
    }
}

/// Who a SCRAM client says it is, before it has proved it. The user name is prepared with `SASLprep` as a query
/// ([`saslprep_query`](crate::sasl::saslprep_query)); look users up by names prepared the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScramIdentity {
    /// The user whose credentials to look up.
    pub username: String,
    /// The identity to act as, when the client named one.
    pub authzid: Option<String>,
}

/// The server side of a SCRAM exchange: [`client_first`](Self::client_first), then
/// [`server_first`](Self::server_first) with the user's credentials, then [`client_final`](Self::client_final).
///
/// The server decides whether the user may act as the `authzid` (erratum 2640), and refuses by not sending the
/// final message. On an error it may send `e=` and [`Error::scram_failure`], or just fail the exchange
/// (RFC 5802 section 5.1). To avoid telling who has an account, answer an unknown user with
/// [`ScramCredentials::decoy`] and let the proof fail.
pub struct ScramServer {
    mechanism: ScramMechanism,
    nonce: String,
    bindings: Vec<(String, Vec<u8>)>,
    state: ServerState,
}

enum ServerState {
    Start,
    GotFirst(Pending),
    SentFirst {
        pending: Pending,
        server_first: String,
        stored_key: Secret,
        server_key: Secret,
    },
    Over,
}

/// What the client's first message leaves for later.
struct Pending {
    cbind_input: Vec<u8>,
    bare: String,
    nonce: String,
}

impl fmt::Debug for ScramServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScramServer")
            .field("mechanism", &self.mechanism.name())
            .finish_non_exhaustive()
    }
}

impl ScramServer {
    /// A server for the mechanism the client selected. `server_nonce` is its fresh, unpredictable part of the
    /// nonce, under the rules of [`ScramClient::new`].
    ///
    /// # Errors
    ///
    /// [`Error::Value`] for a bad `server_nonce`.
    pub fn new(mechanism: ScramMechanism, server_nonce: &str) -> Result<Self, Error> {
        check_caller_nonce(server_nonce)?;
        Ok(Self {
            mechanism,
            nonce: server_nonce.to_string(),
            bindings: Vec::new(),
            state: ServerState::Start,
        })
    }

    /// Add a channel binding the server supports on this connection. Call it whenever the server advertises
    /// `-PLUS`, also when the client selected the other variant, so that a downgrade is caught.
    ///
    /// # Errors
    ///
    /// As for [`ScramClient::channel_binding`].
    pub fn channel_binding(mut self, kind: &str, data: &[u8]) -> Result<Self, Error> {
        check_binding(kind, data)?;
        self.bindings.push((kind.to_string(), data.to_vec()));
        Ok(self)
    }

    /// Read the client's first message.
    ///
    /// # Errors
    ///
    /// [`Error::Syntax`], [`Error::TooLong`], [`Error::Unexpected`], or [`Error::Scram`] for a channel binding,
    /// extension or user name the server refuses.
    pub fn client_first(&mut self, message: &[u8]) -> Result<ScramIdentity, Error> {
        let ServerState::Start = core::mem::replace(&mut self.state, ServerState::Over) else {
            return Err(Error::Unexpected);
        };
        let text = message_text(message)?;
        let header = Error::Syntax("GS2 header");
        let (flag, rest) = text.split_once(',').ok_or(header)?;
        let (authzid, bare) = rest.split_once(',').ok_or(header)?;
        let binding = self.binding_for(flag)?;
        let authzid = match authzid {
            "" => None,
            a => Some(a.strip_prefix("a=").and_then(unsaslname).ok_or(header)?),
        };
        let mut parts = bare.split(',');
        let username = attr(&mut parts, "n")?;
        let nonce = attr(&mut parts, "r")?;
        extensions(parts)?;
        // Looked up prepared, but hashed as received (RFC 5802 section 5.1): `bare` keeps the octets.
        let username = unsaslname(username)
            .and_then(|u| prepared_name(&u).ok())
            .ok_or(Error::Scram(ScramFailure::InvalidUsernameEncoding))?;
        if nonce.is_empty() || nonce.len() > MAX_NONCE || !is_nonce(nonce) {
            return Err(Error::Syntax("nonce"));
        }
        let header_len = text.len() - bare.len();
        let mut cbind_input = text.as_bytes()[..header_len].to_vec();
        cbind_input.extend_from_slice(&binding);
        let mut combined = nonce.to_string();
        combined.push_str(&self.nonce);
        self.state = ServerState::GotFirst(Pending {
            cbind_input,
            bare: bare.to_string(),
            nonce: combined,
        });
        Ok(ScramIdentity { username, authzid })
    }

    /// Check the channel binding flag (RFC 5802 section 6) and return the binding data it calls for.
    fn binding_for(&self, flag: &str) -> Result<Vec<u8>, Error> {
        let refuse = |f| Err(Error::Scram(f));
        if let Some(kind) = flag.strip_prefix("p=") {
            if !self.mechanism.plus || self.bindings.is_empty() {
                return refuse(ScramFailure::ChannelBindingNotSupported);
            }
            return match self.bindings.iter().find(|(k, _)| k == kind) {
                Some((_, data)) => Ok(data.clone()),
                None => refuse(ScramFailure::UnsupportedChannelBindingType),
            };
        }
        match flag {
            "n" | "y" if self.mechanism.plus => refuse(ScramFailure::ChannelBindingsDontMatch),
            "y" if !self.bindings.is_empty() => {
                refuse(ScramFailure::ServerDoesSupportChannelBinding)
            }
            "n" | "y" => Ok(Vec::new()),
            _ => Err(Error::Syntax("GS2 header")),
        }
    }

    /// The first message to send, from the credentials of the user [`client_first`](Self::client_first) named.
    ///
    /// # Errors
    ///
    /// [`Error::Unexpected`] out of turn; [`Error::Value`] when the credentials are for the other hash.
    pub fn server_first(&mut self, credentials: &ScramCredentials) -> Result<Vec<u8>, Error> {
        let ServerState::GotFirst(pending) = core::mem::replace(&mut self.state, ServerState::Over)
        else {
            return Err(Error::Unexpected);
        };
        if credentials.hash != self.mechanism.hash {
            return Err(Error::Value("credentials for another hash"));
        }
        let mut server_first = String::from("r=");
        server_first.push_str(&pending.nonce);
        server_first.push_str(",s=");
        server_first.push_str(&base64::encode(&credentials.salt));
        server_first.push_str(",i=");
        server_first.push_str(&credentials.iterations.to_string());
        let message = server_first.clone().into_bytes();
        self.state = ServerState::SentFirst {
            pending,
            server_first,
            stored_key: credentials.stored_key.clone(),
            server_key: credentials.server_key.clone(),
        };
        Ok(message)
    }

    /// Verify the client's proof. On `Ok` the client is authenticated, and the value is the final message, to be
    /// sent as the success data or as a challenge whose empty response precedes the success.
    ///
    /// # Errors
    ///
    /// [`Error::Scram`] with [`ScramFailure::InvalidProof`] for a wrong password, or with the channel binding
    /// failure; [`Error::Nonce`], [`Error::Syntax`], [`Error::TooLong`] or [`Error::Unexpected`].
    pub fn client_final(&mut self, message: &[u8]) -> Result<Vec<u8>, Error> {
        let ServerState::SentFirst {
            pending,
            server_first,
            stored_key,
            server_key,
        } = core::mem::replace(&mut self.state, ServerState::Over)
        else {
            return Err(Error::Unexpected);
        };
        let text = message_text(message)?;
        let (without_proof, proof) = text.rsplit_once(",p=").ok_or(Error::Syntax("no proof"))?;
        let mut parts = without_proof.split(',');
        let binding = attr(&mut parts, "c")?;
        let nonce = attr(&mut parts, "r")?;
        extensions(parts)?;
        if binding != base64::encode(&pending.cbind_input) {
            return Err(Error::Scram(ScramFailure::ChannelBindingsDontMatch));
        }
        if nonce != pending.nonce {
            return Err(Error::Nonce);
        }
        let hash = self.mechanism.hash;
        let proof = base64::decode(proof.as_bytes()).map_err(|_| Error::Syntax("proof"))?;
        if proof.len() != hash.len() {
            return Err(Error::Scram(ScramFailure::InvalidProof));
        }
        let auth_message = [pending.bare.as_str(), &server_first, without_proof].join(",");
        let signature = hash.hmac(stored_key.as_bytes(), auth_message.as_bytes());
        let client_key = xor(&proof, signature.as_bytes());
        if !ct::eq(
            hash.h(client_key.as_bytes()).as_bytes(),
            stored_key.as_bytes(),
        ) {
            return Err(Error::Scram(ScramFailure::InvalidProof));
        }
        let server_signature = hash.hmac(server_key.as_bytes(), auth_message.as_bytes());
        let mut out = String::from("v=");
        out.push_str(&base64::encode(server_signature.as_bytes()));
        Ok(out.into_bytes())
    }
}
