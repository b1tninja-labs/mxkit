//! The users file of `smtpkit-server` as an [`Identity`], so that one file serves submission and mail access.
//!
//! The format is that of `smtpkit`'s `docs/config.md`, and this module reads it without depending on `smtpkit`. One
//! account a line, `account SCRAM-SHA-256 iterations salt stored-key server-key`, the last three in base64: what
//! `SCRAM-SHA-256` stores (RFC 5802 section 2.1). No password is in it. `smtpkit-server hash-password` makes a line.
//! The file is still worth protecting: whoever reads it can try passwords against it at leisure.

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read};
use std::path::Path;

use cryptokit::ct;
use mxkit_core::base64;
use mxkit_sasl::{MIN_ITERATIONS, ScramCredentials, ScramHash};

use crate::{Account, Identity, Mechanisms, Verdict};

/// Longest users file read, in octets.
pub const MAX_USERS_FILE: u64 = 1 << 20;
const MECHANISM: &str = "SCRAM-SHA-256";
/// The iteration count an unknown name is charged when the file has no account: what `smtpkit-server` writes.
const NO_ACCOUNT_ITERATIONS: u32 = 15_000;
const DECOY_SALT: [u8; 16] = [0; 16];

/// Why a users file was not taken. No variant carries text from the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UsersError {
    /// A line is not an entry, or names an account a second time.
    Line {
        /// The line at fault, counted from 1.
        line: usize,
    },
    /// The file is longer than [`MAX_USERS_FILE`].
    TooLarge,
    /// The file is not UTF-8.
    NotText,
    /// The file cannot be read.
    Read(io::ErrorKind),
}

impl fmt::Display for UsersError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Line { line } => write!(f, "users file, line {line}: bad or repeated entry"),
            Self::TooLarge => f.write_str("the users file is too large"),
            Self::NotText => f.write_str("the users file is not UTF-8"),
            Self::Read(kind) => write!(f, "cannot read the users file: {kind}"),
        }
    }
}

impl std::error::Error for UsersError {}

/// The accounts of a users file, read once.
///
/// A user signs in under the full address, `alice@example.org`, without regard to ASCII case. Only passwords are
/// checked: no SCRAM exchange is offered, though the file holds what one would need.
pub struct UsersFile {
    entries: HashMap<Account, ScramCredentials>,
    /// The most iterations of any entry: what every check is made to cost.
    dearest: u32,
}

impl fmt::Debug for UsersFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "UsersFile({} accounts)", self.entries.len())
    }
}

impl UsersFile {
    /// Read the lines of a users file. Empty lines and lines starting with `#` are ignored.
    ///
    /// # Errors
    ///
    /// [`UsersError::Line`] for a line that is not an entry of this format, or repeats an account;
    /// [`UsersError::TooLarge`].
    pub fn parse(text: &str) -> Result<Self, UsersError> {
        if text.len() as u64 > MAX_USERS_FILE {
            return Err(UsersError::TooLarge);
        }
        let mut entries = HashMap::new();
        let mut dearest = None;
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = UsersError::Line { line: index + 1 };
            let (account, credentials) = entry(line).ok_or(bad)?;
            dearest = dearest.max(Some(credentials.iterations()));
            if entries.insert(account, credentials).is_some() {
                return Err(bad);
            }
        }
        Ok(Self {
            entries,
            dearest: dearest.unwrap_or(NO_ACCOUNT_ITERATIONS),
        })
    }

    /// [`parse`](Self::parse) the file at `path`, of which no more than [`MAX_USERS_FILE`] octets are read.
    ///
    /// # Errors
    ///
    /// [`UsersError`].
    pub fn open(path: impl AsRef<Path>) -> Result<Self, UsersError> {
        let read = |e: io::Error| UsersError::Read(e.kind());
        let mut octets = Vec::new();
        std::fs::File::open(path)
            .map_err(read)?
            .take(MAX_USERS_FILE + 1)
            .read_to_end(&mut octets)
            .map_err(read)?;
        if octets.len() as u64 > MAX_USERS_FILE {
            return Err(UsersError::TooLarge);
        }
        Self::parse(std::str::from_utf8(&octets).map_err(|_| UsersError::NotText)?)
    }

    /// The accounts that may sign in.
    pub fn accounts(&self) -> impl Iterator<Item = &Account> {
        self.entries.keys()
    }

    /// The two derivations one check makes, for an entry of `own` iterations. Their sum is the same for every entry
    /// and for an unknown name, so that neither which accounts exist nor which are cheaper shows in the time.
    fn work(&self, own: u32) -> [u32; 2] {
        [own, self.dearest - own + MIN_ITERATIONS]
    }
}

/// `local@domain` as an account.
fn account_of(name: &str) -> Option<Account> {
    let (local, domain) = name.split_once('@')?;
    Account::new(local, domain).ok()
}

fn entry(line: &str) -> Option<(Account, ScramCredentials)> {
    let mut words = line.split_ascii_whitespace();
    let account = account_of(words.next()?)?;
    if words.next()? != MECHANISM {
        return None;
    }
    let iterations = words.next()?.parse().ok()?;
    let mut octets = || base64::decode(words.next()?.as_bytes()).ok();
    let (salt, stored, server) = (octets()?, octets()?, octets()?);
    if words.next().is_some() || iterations < MIN_ITERATIONS {
        return None;
    }
    // Refuses more iterations than mxkit-sasl derives.
    let credentials =
        ScramCredentials::from_parts(ScramHash::Sha256, &salt, iterations, &stored, &server)
            .ok()?;
    Some((account, credentials))
}

impl Identity for UsersFile {
    fn mechanisms(&self) -> Mechanisms {
        Mechanisms {
            password: true,
            ..Mechanisms::default()
        }
    }

    fn check_password(&self, username: &str, password: &[u8]) -> Verdict {
        let found = account_of(username).and_then(|a| self.entries.get_key_value(&a));
        let (salt, own) = found.map_or((&DECOY_SALT[..], self.dearest), |(_, c)| {
            (c.salt(), c.iterations())
        });
        let Ok(password) = std::str::from_utf8(password) else {
            return Verdict::Refused;
        };
        let derive = |iterations| {
            ScramCredentials::derive(ScramHash::Sha256, password, salt, iterations).ok()
        };
        let [own, rest] = self.work(own);
        let presented = derive(own);
        // Only for the time it takes.
        let _ = std::hint::black_box(derive(rest));
        match (found, presented) {
            (Some((account, expected)), Some(presented))
                if ct::eq(presented.stored_key(), expected.stored_key()) =>
            {
                Verdict::Accepted(account.clone())
            }
            _ => Verdict::Refused,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(account: &str, iterations: u32) -> String {
        let c =
            ScramCredentials::derive(ScramHash::Sha256, "test-only", &[7; 16], iterations).unwrap();
        format!(
            "{account} {MECHANISM} {iterations} {} {} {}",
            base64::encode(c.salt()),
            base64::encode(c.stored_key()),
            base64::encode(c.server_key())
        )
    }

    /// An unknown name is charged what the dearest entry is, and so is every cheaper entry.
    #[test]
    fn every_check_costs_the_same_iterations() {
        let users = UsersFile::parse(&format!(
            "{}\n{}\n",
            line("a@example.org", 4096),
            line("b@example.org", 9000)
        ))
        .unwrap();
        let total = |own| users.work(own).iter().sum::<u32>();
        assert_eq!(total(4096), total(9000));
        assert_eq!(users.work(users.dearest), [9000, MIN_ITERATIONS]);
        assert!(users.work(4096).iter().all(|&i| i >= MIN_ITERATIONS));
    }

    #[test]
    fn a_file_without_accounts_still_charges_an_unknown_name() {
        let users = UsersFile::parse("# nobody\n").unwrap();
        assert_eq!(users.dearest, NO_ACCOUNT_ITERATIONS);
    }
}
