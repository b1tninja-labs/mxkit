//! `SASLprep` (RFC 4013) over the stringprep tables of RFC 3454 and normalization form KC of Unicode 3.2.

use mxkit::sasl::{Error, MAX_FIELD, saslprep_query, saslprep_stored};

fn stored(input: &str) -> Option<String> {
    saslprep_stored(input)
        .ok()
        .map(|s| String::from_utf8(s.as_bytes().to_vec()).unwrap())
}

#[test]
fn rfc4013_examples() {
    // RFC 4013 section 3, examples 1 to 7.
    assert_eq!(stored("I\u{ad}X").as_deref(), Some("IX"));
    assert_eq!(stored("user").as_deref(), Some("user"));
    assert_eq!(stored("USER").as_deref(), Some("USER"));
    assert_eq!(stored("\u{aa}").as_deref(), Some("a"));
    assert_eq!(stored("\u{2168}").as_deref(), Some("IX"));
    assert_eq!(stored("\u{7}"), None);
    assert_eq!(stored("\u{627}1"), None);
}

#[test]
fn mapping() {
    // Table C.1.2 becomes a space, U+200B among them; table B.1 goes.
    for space in ["\u{a0}", "\u{1680}", "\u{2000}", "\u{200b}", "\u{3000}"] {
        assert_eq!(stored(&format!("a{space}b")).as_deref(), Some("a b"));
    }
    for nothing in ["\u{ad}", "\u{34f}", "\u{200c}", "\u{fe0f}", "\u{feff}"] {
        assert_eq!(stored(&format!("a{nothing}b")).as_deref(), Some("ab"));
    }
    assert_eq!(stored("").as_deref(), Some(""));
    assert_eq!(stored("\u{ad}").as_deref(), Some(""));
}

#[test]
fn normalization() {
    for (input, output) in [
        // Compatibility forms.
        ("\u{ff41}\u{ff22}", "aB"),
        ("\u{fb01}", "fi"),
        ("2\u{2075}", "25"),
        // Prohibition is of the output (erratum 1812): U+0340 normalizes to U+0300 before it is looked for.
        ("a\u{340}", "\u{e0}"),
        // Composition, after marks are put in the order of their combining classes.
        ("e\u{301}", "\u{e9}"),
        ("a\u{302}\u{323}", "\u{1ead}"),
        ("a\u{323}\u{302}", "\u{1ead}"),
        // A mark of the same class blocks, and a composition exclusion stays apart.
        ("a\u{305}\u{301}", "a\u{305}\u{301}"),
        ("\u{958}", "\u{915}\u{93c}"),
        // Hangul syllables, from conjoining and from compatibility jamo.
        ("\u{1100}\u{1161}\u{11a8}", "\u{ac01}"),
        ("\u{ac00}\u{11a8}", "\u{ac01}"),
        ("\u{3131}\u{314f}", "\u{ac00}"),
        ("\u{ac01}", "\u{ac01}"),
        // Unicode 3.2 as corrected by its corrigendum for this compatibility ideograph.
        ("\u{f951}", "\u{964b}"),
    ] {
        assert_eq!(stored(input).as_deref(), Some(output), "{input:?}");
    }
}

#[test]
fn prohibited_output() {
    // One code point of each table of RFC 4013 section 2.3.
    for bad in [
        "\u{0}",
        "\u{1f}",
        "\u{7f}",
        "\u{85}",
        "\u{2028}",
        "\u{e000}",
        "\u{f0000}",
        "\u{fdd0}",
        "\u{ffff}",
        "\u{10ffff}",
        "\u{fffd}",
        "\u{2ff0}",
        "\u{206a}",
        "\u{200e}",
        "\u{202a}",
        "\u{e0001}",
    ] {
        assert_eq!(
            saslprep_stored(bad).err(),
            Some(Error::Value("string")),
            "{bad:?}"
        );
        assert!(saslprep_query(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn direction() {
    // Right-to-left at both ends, with no left-to-right character (RFC 3454 section 6).
    assert!(stored("\u{627}1\u{628}").is_some());
    assert!(stored("\u{5d0}").is_some());
    assert!(stored("\u{5d0} \u{5d1}").is_some());
    for bad in [
        "1\u{627}",
        "\u{627}a\u{628}",
        "a\u{5d0}",
        "\u{5d0}a",
        "\u{5d0}\u{5b0}",
    ] {
        assert_eq!(stored(bad), None, "{bad:?}");
    }
}

#[test]
fn unassigned_and_limits() {
    // U+0221 and everything since Unicode 3.2 is in table A.1: a query may hold it, a stored string may not.
    for later in ["\u{221}", "\u{1f600}", "\u{e0000}"] {
        assert!(saslprep_stored(later).is_err(), "{later:?}");
        assert_eq!(saslprep_query(later).unwrap().as_bytes(), later.as_bytes());
    }
    assert!(saslprep_stored(&"a".repeat(MAX_FIELD)).is_ok());
    let too_long = Some(Error::TooLong("string"));
    assert_eq!(saslprep_stored(&"a".repeat(MAX_FIELD + 1)).err(), too_long);
    assert_eq!(saslprep_stored(&"\u{ad}".repeat(MAX_FIELD)).err(), too_long);
    assert_eq!(saslprep_stored(&"\u{fdfa}".repeat(341)).err(), too_long);
    // The longest run of marks in descending order of class is sorted without trouble.
    let marks = format!("a{}{}", "\u{301}".repeat(200), "\u{323}".repeat(200));
    let out = stored(&marks).unwrap();
    assert_eq!(out.chars().next(), Some('\u{1ea1}'));
    assert_eq!(out.chars().count(), 400);
    // Neither the output nor the refusal shows the string.
    assert!(!format!("{:?}", saslprep_stored("hunter2").unwrap()).contains("hunter"));
    assert_eq!(
        saslprep_stored("hunter2\u{7}").unwrap_err().to_string(),
        "refused string"
    );
}
