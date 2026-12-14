//! Account names are safe as directory names, by the rules of `smtpkit`'s `docs/store.md`.

use mxkit_host::Account;

#[test]
fn names_are_folded_to_lower_case() {
    let account = Account::new("Ada.L+x_y-1", "Example.ORG").unwrap();
    assert_eq!(account.local(), "ada.l+x_y-1");
    assert_eq!(account.domain(), "example.org");
    assert_eq!(account.to_string(), "ada.l+x_y-1@example.org");
    assert!(Account::new(&"a".repeat(64), &vec!["d".repeat(63); 4].join(".")).is_ok());
    assert!(Account::new("console", "com10.nul-x").is_ok());
}

#[test]
fn names_that_are_not_safe_directory_names_are_refused() {
    for local in [
        "", ".", "..", "a..b", ".a", "a.", "-a", "a-", "a/b", "a\\b", "a b", "a:b", "a\0", "a~1",
        "\u{e9}", "con", "CON", "nul.txt", "com0", "lpt9.x", "aux", "prn",
    ] {
        assert!(Account::new(local, "example.org").is_err(), "{local:?}");
    }
    for domain in [
        "",
        ".",
        "..",
        "a..b",
        ".a",
        "a.",
        "-a",
        "a-.b",
        "a/b",
        "a\\b",
        "a_b",
        "[192.0.2.1]",
        "\u{e9}.example",
        "nul.example",
        "example.com1",
    ] {
        assert!(Account::new("ada", domain).is_err(), "{domain:?}");
    }
    assert!(Account::new(&"a".repeat(65), "example.org").is_err());
    assert!(Account::new("ada", &"d".repeat(64)).is_err());
    assert!(Account::new("ada", &vec!["d".repeat(63); 5].join(".")).is_err());
}
