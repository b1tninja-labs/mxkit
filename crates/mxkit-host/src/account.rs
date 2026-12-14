//! A local mailbox whose names are safe as path components.

use std::fmt;

/// The name is not one mail can be kept under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountError;

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a usable local mailbox name")
    }
}

impl std::error::Error for AccountError {}

/// A local mailbox, `local@domain`, whose two names are safe to use as directory names on every system. The rules
/// are those of `smtpkit`'s `docs/store.md`.
///
/// Both names are kept in lower case. A domain written with U-labels is converted to A-labels by the caller first.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Account {
    local: String,
    domain: String,
}

impl Account {
    /// The local part: 1 to 64 of `a-z 0-9 . _ + -`, starting and ending with a letter or digit, without `..`.
    /// The domain: dot-separated labels of 1 to 63 of `a-z 0-9 -`, each starting and ending with a letter or
    /// digit, at most 255 octets in all. ASCII upper case is folded. A local part up to its first dot, or a
    /// domain label, that Windows reserves for a device is refused.
    ///
    /// # Errors
    ///
    /// [`AccountError`].
    pub fn new(local: &str, domain: &str) -> Result<Self, AccountError> {
        if local.len() > 64 || domain.len() > 255 {
            return Err(AccountError);
        }
        let local = local.to_ascii_lowercase();
        let domain = domain.to_ascii_lowercase();
        let edge = |s: &str| {
            s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
                && s.bytes().last().is_some_and(|b| b.is_ascii_alphanumeric())
        };
        let local_ok = edge(&local)
            && !local.contains("..")
            && local
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
            && !is_device(&local);
        let domain_ok = domain.split('.').all(|label| {
            label.len() <= 63
                && edge(label)
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !is_device(label)
        });
        if local_ok && domain_ok {
            Ok(Self { local, domain })
        } else {
            Err(AccountError)
        }
    }

    /// The local part, lower case.
    #[must_use]
    pub fn local(&self) -> &str {
        &self.local
    }

    /// The domain, lower case.
    #[must_use]
    pub fn domain(&self) -> &str {
        &self.domain
    }
}

/// Whether Windows would open a device for this name, with or without an extension.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit())
}

impl fmt::Display for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.local, self.domain)
    }
}
