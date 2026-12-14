//! `UsersFile` reads what `smtpkit-server` writes. The lines below were printed by its `hash-password` command for
//! test passwords (2026-12-14); this workspace does not depend on `smtpkit`.

use std::time::{Duration, Instant};

use mxkit_core::base64;
use mxkit_host::{
    Account, Identity, MAX_USERS_FILE, ScramCredentials, ScramHash, UsersError, UsersFile, Verdict,
};

/// The password is `test-only-password`.
const ALICE: &str = "alice@example.org SCRAM-SHA-256 15000 oK161Q7AhYrk4ef0pZziGA== \
VyBhGvI+go7/IxijT1HJJcV5Hu0dkXTPSeT9jqs08y8= YAEshuVBDkOSdYMk1aAadkdgeI8ZI0LN5JqLVhsVbdE=";
/// The password is `pass word-` followed by U+00AA and `Utf`, which `SASLprep` makes `a`.
const BOB: &str = "bob@example.org SCRAM-SHA-256 15000 unVxBr3XAjLlRMNvguKnFA== \
VvkjG9mK4uY6/8VGpjDPCvI1GmxJGgTmeovWsiZgL1w= N9gXPfFMJEfLwznA90Sz5+I6zJFdVf6A3GA3T5P/QLo=";

fn alice() -> Account {
    Account::new("alice", "example.org").unwrap()
}

/// A line made with the calls `smtpkit-server` makes.
fn line(account: &str, password: &str, iterations: u32) -> String {
    let c = ScramCredentials::derive(ScramHash::Sha256, password, &[3; 16], iterations).unwrap();
    format!(
        "{account} SCRAM-SHA-256 {iterations} {} {} {}",
        base64::encode(c.salt()),
        base64::encode(c.stored_key()),
        base64::encode(c.server_key())
    )
}

#[test]
fn lines_smtpkit_wrote_are_accepted() {
    // Comments, blank lines and CRLF as smtpkit-server takes them.
    let users = UsersFile::parse(&format!("# users\r\n\r\n{ALICE}\r\n  {BOB}  \r\n")).unwrap();
    assert_eq!(
        users.check_password("alice@example.org", b"test-only-password"),
        Verdict::Accepted(alice())
    );
    // Without regard to ASCII case, and giving the lower-case account.
    assert_eq!(
        users.check_password("Alice@EXAMPLE.ORG", b"test-only-password"),
        Verdict::Accepted(alice())
    );
    for spelled in ["pass word-\u{aa}Utf", "pass word-aUtf"] {
        assert!(matches!(
            users.check_password("bob@example.org", spelled.as_bytes()),
            Verdict::Accepted(_)
        ));
    }
    let offered = users.mechanisms();
    assert!(offered.password && offered.scram.is_empty() && !offered.token);
}

#[test]
fn a_wrong_password_or_unknown_name_is_refused() {
    let users = UsersFile::parse(ALICE).unwrap();
    for (name, password) in [
        ("alice@example.org", &b"test-only-passwor"[..]),
        ("alice@example.org", b""),
        ("alice@example.org", b"\xff\xfe"),
        ("alice", b"test-only-password"),
        ("carol@example.org", b"test-only-password"),
        ("../alice@example.org", b"test-only-password"),
    ] {
        assert_eq!(users.check_password(name, password), Verdict::Refused);
    }
}

#[test]
fn a_line_that_is_not_an_entry_is_named_and_not_quoted() {
    let mut words: Vec<&str> = ALICE.split(' ').collect();
    words[1] = "SCRAM-SHA-1";
    let other_mechanism = words.join(" ");
    let cases = [
        format!("{ALICE} extra"),
        ALICE.replacen("15000", "4095", 1),
        ALICE.replacen("15000", "1000001", 1),
        ALICE.replacen("alice@example.org", "alice", 1),
        ALICE.replacen("alice@", "al/ice@", 1),
        ALICE.replacen("==", "!!", 1),
        other_mechanism,
        "alice@example.org hunter2".to_owned(),
        // A second entry for the account, however it is written.
        ALICE.replacen("alice@", "ALICE@", 1),
    ];
    for case in cases {
        let error = UsersFile::parse(&format!("{ALICE}\n{case}\n")).unwrap_err();
        assert_eq!(error, UsersError::Line { line: 2 }, "{case}");
        let shown = format!("{error} {error:?}");
        assert!(
            !shown.contains("hunter2") && !shown.contains("alice"),
            "{shown}"
        );
    }
}

#[test]
fn the_file_is_bounded() {
    let directory = std::env::temp_dir().join(format!("mxkit-host-users-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("users");
    let mut text = format!("{ALICE}\n#");
    text.push_str(&" ".repeat(usize::try_from(MAX_USERS_FILE).unwrap() - text.len()));
    std::fs::write(&path, &text).unwrap();
    assert_eq!(UsersFile::open(&path).unwrap().accounts().count(), 1);
    // Cutting it short would sign some accounts out without a word.
    text.push(' ');
    std::fs::write(&path, &text).unwrap();
    assert_eq!(UsersFile::open(&path).unwrap_err(), UsersError::TooLarge);
    assert_eq!(UsersFile::parse(&text).unwrap_err(), UsersError::TooLarge);
    std::fs::write(&path, b"\xff\xfe").unwrap();
    assert_eq!(UsersFile::open(&path).unwrap_err(), UsersError::NotText);
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(matches!(
        UsersFile::open(&path),
        Err(UsersError::Read(std::io::ErrorKind::NotFound))
    ));
}

#[test]
fn debug_output_holds_no_secret() {
    let users = UsersFile::parse(ALICE).unwrap();
    assert_eq!(format!("{users:?}"), "UsersFile(1 accounts)");
}

/// An unknown name, and a cheap account, take as long to refuse as the dearest account. Ten times the iterations
/// apart, so that a check that did not even them out would fail this by a wide margin.
#[test]
fn an_unknown_name_costs_what_a_wrong_password_does() {
    let users = UsersFile::parse(&format!(
        "{}\n{}\n",
        line("cheap@example.org", "test-only", 4096),
        line("dear@example.org", "test-only", 40_960)
    ))
    .unwrap();
    let cost = |name: &str| {
        (0..5)
            .map(|_| {
                let start = Instant::now();
                assert_eq!(users.check_password(name, b"wrong"), Verdict::Refused);
                start.elapsed()
            })
            .min()
            .unwrap_or(Duration::ZERO)
    };
    let (unknown, cheap, dear) = (
        cost("nobody@example.org"),
        cost("cheap@example.org"),
        cost("dear@example.org"),
    );
    for known in [cheap, dear] {
        assert!(
            known < unknown * 2 && unknown < known * 2,
            "unknown {unknown:?}, cheap {cheap:?}, dear {dear:?}"
        );
    }
}
