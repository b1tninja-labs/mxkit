//! The identity trait, with a source that knows one user by password only.

use mxkit_host::{Account, Identity, Mechanisms, ScramHash, ScramLookup, Verdict};

struct OneUser(Account);

impl Identity for OneUser {
    fn mechanisms(&self) -> Mechanisms {
        Mechanisms {
            password: true,
            ..Mechanisms::default()
        }
    }

    fn check_password(&self, username: &str, password: &[u8]) -> Verdict {
        if username == self.0.to_string() && password == b"test-only" {
            Verdict::Accepted(self.0.clone())
        } else {
            Verdict::Refused
        }
    }
}

/// What a source does not provide fails closed.
#[test]
fn a_password_only_source_offers_nothing_else() {
    let account = Account::new("ada", "example.org").unwrap();
    let identity: Box<dyn Identity> = Box::new(OneUser(account.clone()));
    assert_eq!(
        identity.check_password("ada@example.org", b"test-only"),
        Verdict::Accepted(account)
    );
    assert_eq!(identity.check_token(b"anything"), Verdict::Refused);
    assert!(matches!(
        identity.scram("ada@example.org", ScramHash::Sha256),
        ScramLookup::Unavailable
    ));
    let offered = identity.mechanisms();
    assert!(offered.scram.is_empty() && !offered.token);
}
