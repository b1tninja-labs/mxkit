//! Checks on identities and passwords, and the GS2 `saslname` quoting.

use alloc::string::String;

use crate::Error;

/// The longest authorization identity, user name or password accepted, in octets. RFC 4616 section 2 asks a
/// server to accept at least 255.
pub const MAX_FIELD: usize = 1024;

/// A value that goes into a message: bounded, and free of NUL, CR and LF.
pub(crate) fn field(value: &str, what: &'static str) -> Result<(), Error> {
    if value.len() > MAX_FIELD {
        return Err(Error::TooLong(what));
    }
    if value.bytes().any(|b| matches!(b, 0 | b'\r' | b'\n')) {
        return Err(Error::Value(what));
    }
    Ok(())
}

/// [`field`] and not empty.
pub(crate) fn required(value: &str, what: &'static str) -> Result<(), Error> {
    field(value, what)?;
    if value.is_empty() {
        return Err(Error::Value(what));
    }
    Ok(())
}

/// Printable US-ASCII and not empty: what `SASLprep` (RFC 4013) leaves unchanged. An implementation without
/// `SASLprep` has to disallow other code points (RFC 5802 section 2.2).
pub(crate) fn printable_ascii(value: &str, what: &'static str) -> Result<(), Error> {
    required(value, what)?;
    if value.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        Ok(())
    } else {
        Err(Error::Value(what))
    }
}

/// Quote `,` and `=` (RFC 5801 section 4, RFC 5802 section 5.1).
pub(crate) fn saslname(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            ',' => out.push_str("=2C"),
            '=' => out.push_str("=3D"),
            c => out.push(c),
        }
    }
    out
}

/// Undo [`saslname`]. `None` for an empty name, an unknown escape, a comma, NUL, CR, LF or an over-long name.
pub(crate) fn unsaslname(name: &str) -> Option<String> {
    if name.is_empty() || name.len() > 3 * MAX_FIELD || name.contains(',') {
        return None;
    }
    let mut parts = name.split('=');
    let mut out = String::from(parts.next()?);
    for part in parts {
        if let Some(rest) = part.strip_prefix("2C") {
            out.push(',');
            out.push_str(rest);
        } else {
            out.push('=');
            out.push_str(part.strip_prefix("3D")?);
        }
    }
    field(&out, "name").ok()?;
    Some(out)
}
