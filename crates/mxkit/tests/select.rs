//! Choosing a mechanism from an advertised list.

use mxkit::sasl::{ScramHash, ScramMechanism, Selected, Selector};

const ALL: [&str; 11] = [
    "ANONYMOUS",
    "PLAIN",
    "LOGIN",
    "XOAUTH2",
    "CRAM-MD5",
    "OAUTHBEARER",
    "SCRAM-SHA-1",
    "SCRAM-SHA-256",
    "SCRAM-SHA-1-PLUS",
    "SCRAM-SHA-256-PLUS",
    "EXTERNAL",
];

fn everything() -> Selector {
    Selector::new()
        .password()
        .oauth_token()
        .external()
        .anonymous()
}

/// The names chosen one after another as each is struck from the list.
fn order(selector: Selector) -> Vec<&'static str> {
    let mut left = ALL.to_vec();
    let mut chosen = Vec::new();
    while let Some(best) = selector.select(left.iter().copied()) {
        chosen.push(best.name());
        left.retain(|n| *n != best.name());
    }
    chosen
}

#[test]
fn mechanism_selection() {
    assert_eq!(
        order(everything().tls().channel_binding()),
        [
            "EXTERNAL",
            "SCRAM-SHA-256-PLUS",
            "SCRAM-SHA-1-PLUS",
            "SCRAM-SHA-256",
            "SCRAM-SHA-1",
            "OAUTHBEARER",
            "PLAIN",
            "ANONYMOUS"
        ]
    );
    // Without TLS nothing that sends a secret as it is, and no binding to a channel there is not.
    for selector in [everything(), everything().channel_binding()] {
        assert_eq!(
            order(selector),
            ["EXTERNAL", "SCRAM-SHA-256", "SCRAM-SHA-1", "ANONYMOUS"]
        );
    }
    let passwords = Selector::new().password().oauth_token();
    assert_eq!(passwords.select(["PLAIN", "LOGIN", "OAUTHBEARER"]), None);
    // Without channel binding data there is no -PLUS.
    assert_eq!(
        order(everything().tls())[1..3],
        ["SCRAM-SHA-256", "SCRAM-SHA-1"]
    );
    // Nothing is chosen that the client has nothing for.
    assert_eq!(order(Selector::new().tls()), [""; 0]);
    assert_eq!(
        order(Selector::new().tls().password()).last(),
        Some(&"PLAIN")
    );
    assert_eq!(order(Selector::new().tls().oauth_token()), ["OAUTHBEARER"]);
    assert_eq!(order(Selector::new().tls().anonymous()), ["ANONYMOUS"]);
    assert_eq!(order(Selector::new().tls().external()), ["EXTERNAL"]);

    // RFC 5802 section 6: `y` only when no -PLUS mechanism at all was shown.
    let binding = Selector::new().tls().channel_binding().password();
    let not_offered = |advertised: &[&str]| match binding.select(advertised.iter().copied()) {
        Some(Selected::Scram {
            mechanism,
            binding_not_offered,
        }) => (mechanism, binding_not_offered),
        other => panic!("{other:?}"),
    };
    let sha256 = ScramMechanism {
        hash: ScramHash::Sha256,
        plus: false,
    };
    assert_eq!(not_offered(&["SCRAM-SHA-256"]), (sha256, true));
    assert_eq!(
        not_offered(&["SCRAM-SHA-512-PLUS", "SCRAM-SHA-256"]),
        (sha256, false)
    );
    assert!(!not_offered(&["SCRAM-SHA-256", "SCRAM-SHA-1-PLUS"]).1);
    let without = Selector::new().tls().password().select(["SCRAM-SHA-256"]);
    assert_eq!(
        without,
        Some(Selected::Scram {
            mechanism: sha256,
            binding_not_offered: false
        })
    );

    // Names are exact; anything else is passed over, however much of it there is.
    assert_eq!(
        everything()
            .tls()
            .select(["plain", " PLAIN", "PLAIN\r\n", ""]),
        None
    );
    let many = std::iter::repeat_n("X-UNKNOWN", 100_000).chain(["PLAIN"]);
    assert_eq!(everything().tls().select(many), Some(Selected::Plain));
}

fn allowing() -> Selector {
    everything().allow_login().allow_xoauth2().allow_cram_md5()
}

/// LOGIN, XOAUTH2 and CRAM-MD5 are chosen only when the caller allows them, and each after anything better.
#[test]
fn older_mechanisms_are_opted_into() {
    let old = ["LOGIN", "XOAUTH2", "CRAM-MD5"];
    assert_eq!(everything().tls().channel_binding().select(old), None);
    for (selector, name) in [
        (everything().tls().allow_login(), "LOGIN"),
        (everything().tls().allow_xoauth2(), "XOAUTH2"),
        (everything().tls().allow_cram_md5(), "CRAM-MD5"),
    ] {
        assert_eq!(selector.select(old).map(Selected::name), Some(name));
    }
    assert_eq!(
        order(allowing().tls().channel_binding()),
        [
            "EXTERNAL",
            "SCRAM-SHA-256-PLUS",
            "SCRAM-SHA-1-PLUS",
            "SCRAM-SHA-256",
            "SCRAM-SHA-1",
            "OAUTHBEARER",
            "XOAUTH2",
            "PLAIN",
            "CRAM-MD5",
            "LOGIN",
            "ANONYMOUS"
        ]
    );
    // Without TLS, of the three only CRAM-MD5, which does not send the password.
    assert_eq!(
        order(allowing()),
        [
            "EXTERNAL",
            "SCRAM-SHA-256",
            "SCRAM-SHA-1",
            "CRAM-MD5",
            "ANONYMOUS"
        ]
    );
    // Allowing a mechanism does not supply what it needs.
    let empty = Selector::new()
        .tls()
        .allow_login()
        .allow_xoauth2()
        .allow_cram_md5();
    assert_eq!(empty.select(ALL), None);
    assert_eq!(order(empty.oauth_token()), ["OAUTHBEARER", "XOAUTH2"]);
    assert_eq!(
        order(empty.password()),
        ["SCRAM-SHA-256", "SCRAM-SHA-1", "PLAIN", "CRAM-MD5", "LOGIN"]
    );
}
