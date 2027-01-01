//! `SASLprep` (RFC 4013): the stringprep profile (RFC 3454) for user names and passwords, on Unicode 3.2.
//!
//! The string may be a password, so every buffer it passes through is allocated at its final size and
//! overwritten before it is freed (best effort, see [`cryptokit::ct`]).

use alloc::vec::Vec;

use cryptokit::ct;

use crate::sasl::saslprep_tables as tables;
use crate::sasl::value::MAX_FIELD;
use crate::sasl::{Error, Secret};

const WHAT: &str = "string";

// The arithmetic of Hangul syllables (the Unicode Standard, "Conjoining Jamo Behavior").
const SYLLABLE: u32 = 0xAC00;
const LEADING: u32 = 0x1100;
const VOWEL: u32 = 0x1161;
const TRAILING: u32 = 0x11A7;
const LEADINGS: u32 = 19;
const VOWELS: u32 = 21;
const TRAILINGS: u32 = 28;
const SYLLABLES: u32 = LEADINGS * VOWELS * TRAILINGS;

/// Code points that are overwritten when dropped.
struct Points(Vec<u32>);

impl Drop for Points {
    fn drop(&mut self) {
        ct::zeroize_u32(&mut self.0);
    }
}

/// Prepare a *stored string* (RFC 3454 section 7): a password on its way into a hash, or a name to be stored.
/// Code points that Unicode 3.2 does not assign are refused.
///
/// The steps are those of RFC 4013: map, normalize (form KC), then refuse prohibited output and text that mixes
/// directions. The result may be empty, which is for the caller to refuse where it must.
///
/// ```
/// use mxkit::sasl::saslprep_stored;
///
/// assert_eq!(saslprep_stored("I\u{ad}X").unwrap().as_bytes(), b"IX");
/// assert!(saslprep_stored("\u{7}").is_err());
/// ```
///
/// # Errors
///
/// [`Error::Value`] for a string `SASLprep` refuses; [`Error::TooLong`] when the string, or what it prepares to,
/// is over [`MAX_FIELD`] octets.
pub fn saslprep_stored(input: &str) -> Result<Secret, Error> {
    prepare(input, false)
}

/// Prepare a *query* (RFC 3454 section 7): a user name to look up or to send for looking up. Unassigned code
/// points pass, as they are.
///
/// # Errors
///
/// As for [`saslprep_stored`].
pub fn saslprep_query(input: &str) -> Result<Secret, Error> {
    prepare(input, true)
}

fn within(table: &[(u32, u32)], code: u32) -> bool {
    let after = table.partition_point(|&(first, _)| first <= code);
    after > 0 && code <= table[after - 1].1
}

fn prepare(input: &str, query: bool) -> Result<Secret, Error> {
    if input.len() > MAX_FIELD {
        return Err(Error::TooLong(WHAT));
    }
    // Printable US-ASCII, what nearly every string is, is left as it is by every step.
    if input.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Ok(Secret::join(&[input.as_bytes()]));
    }
    let normalized = compose(decompose(input));
    for &code in &normalized.0 {
        if within(tables::PROHIBITED, code) || (!query && within(tables::UNASSIGNED, code)) {
            return Err(Error::Value(WHAT));
        }
    }
    check_direction(&normalized.0)?;
    encode(&normalized.0)
}

/// RFC 3454 section 6: a string with a right-to-left character has no left-to-right one, and begins and ends
/// right-to-left.
fn check_direction(codes: &[u32]) -> Result<(), Error> {
    let right = |code: &u32| within(tables::RANDALCAT, *code);
    if codes.iter().any(right)
        && (codes.iter().any(|&c| within(tables::LCAT, c))
            || !codes.first().is_some_and(right)
            || !codes.last().is_some_and(right))
    {
        return Err(Error::Value(WHAT));
    }
    Ok(())
}

/// The mapping of RFC 4013 section 2.1. U+200B is in both tables; the section names the spaces first, so it
/// becomes a space.
fn mapped(c: char) -> Option<u32> {
    let code = u32::from(c);
    if within(tables::NON_ASCII_SPACE, code) {
        Some(0x20)
    } else if within(tables::MAPPED_TO_NOTHING, code) {
        None
    } else {
        Some(code)
    }
}

/// The full compatibility decomposition of `code`, handed to `out` one code point at a time.
fn expand(code: u32, out: &mut impl FnMut(u32)) {
    let syllable = code.wrapping_sub(SYLLABLE);
    if syllable < SYLLABLES {
        out(LEADING + syllable / (VOWELS * TRAILINGS));
        out(VOWEL + syllable % (VOWELS * TRAILINGS) / TRAILINGS);
        if syllable % TRAILINGS != 0 {
            out(TRAILING + syllable % TRAILINGS);
        }
        return;
    }
    match tables::DECOMPOSITION.binary_search_by_key(&code, |&(c, ..)| c) {
        Ok(at) => {
            let (_, start, length) = tables::DECOMPOSITION[at];
            let start = usize::from(start);
            for &part in &tables::DECOMPOSITION_POOL[start..start + usize::from(length)] {
                out(part);
            }
        }
        Err(_) => out(code),
    }
}

fn combining_class(code: u32) -> u8 {
    let table = tables::COMBINING_CLASS;
    let after = table.partition_point(|&(first, ..)| first <= code);
    match after.checked_sub(1).map(|at| table[at]) {
        Some((_, last, class)) if code <= last => class,
        _ => 0,
    }
}

/// Map and decompose, with the combining marks in canonical order.
fn decompose(input: &str) -> Points {
    let mut length = 0;
    for code in input.chars().filter_map(mapped) {
        expand(code, &mut |_| length += 1);
    }
    let mut out = Points(Vec::with_capacity(length));
    for code in input.chars().filter_map(mapped) {
        expand(code, &mut |part| out.0.push(part));
    }
    // Sort each run of non-starters by class, keeping the order within a class. Counting sort: a long run of
    // marks costs no more than its length.
    let mut scratch = Points(Vec::with_capacity(length));
    for run in out.0.split_mut(|&c| combining_class(c) == 0) {
        if run.len() < 2 {
            continue;
        }
        let mut next = [0usize; 256];
        for &c in run.iter() {
            next[usize::from(combining_class(c))] += 1;
        }
        let mut at = 0;
        for slot in &mut next {
            at += core::mem::replace(slot, at);
        }
        scratch.0.clear();
        scratch.0.resize(run.len(), 0);
        for &c in run.iter() {
            let slot = &mut next[usize::from(combining_class(c))];
            scratch.0[*slot] = c;
            *slot += 1;
        }
        run.copy_from_slice(&scratch.0);
    }
    out
}

/// The primary composite of two code points.
fn composite(first: u32, second: u32) -> Option<u32> {
    let leading = first.wrapping_sub(LEADING);
    let vowel = second.wrapping_sub(VOWEL);
    if leading < LEADINGS && vowel < VOWELS {
        return Some(SYLLABLE + (leading * VOWELS + vowel) * TRAILINGS);
    }
    let syllable = first.wrapping_sub(SYLLABLE);
    let trailing = second.wrapping_sub(TRAILING);
    if syllable < SYLLABLES && syllable % TRAILINGS == 0 && (1..TRAILINGS).contains(&trailing) {
        return Some(first + trailing);
    }
    tables::COMPOSITION
        .binary_search_by_key(&(first, second), |&(a, b, _)| (a, b))
        .ok()
        .map(|at| tables::COMPOSITION[at].2)
}

/// Canonical composition, in place. A mark is blocked from the last starter by a mark between them whose class
/// is as high as its own.
fn compose(mut points: Points) -> Points {
    let codes = &mut points.0;
    let mut starter: Option<usize> = None;
    let mut last_class = 0;
    let mut length = 0;
    for read in 0..codes.len() {
        let code = codes[read];
        let class = combining_class(code);
        let open = starter.filter(|at| at + 1 == length || last_class < class);
        if let Some((at, joined)) = open.and_then(|at| Some((at, composite(codes[at], code)?))) {
            codes[at] = joined;
            continue;
        }
        if class == 0 {
            starter = Some(length);
        }
        last_class = class;
        codes[length] = code;
        length += 1;
    }
    // What is left beyond the new length is copies; overwrite them before the length forgets them.
    ct::zeroize_u32(&mut codes[length..]);
    codes.truncate(length);
    points
}

fn encode(codes: &[u32]) -> Result<Secret, Error> {
    let chars = || codes.iter().filter_map(|&c| char::from_u32(c));
    let length: usize = chars().map(char::len_utf8).sum();
    if length > MAX_FIELD {
        return Err(Error::TooLong(WHAT));
    }
    let mut out = Vec::with_capacity(length);
    let mut buffer = [0; 4];
    for c in chars() {
        out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
    }
    ct::zeroize(&mut buffer);
    Ok(Secret::new(out))
}
