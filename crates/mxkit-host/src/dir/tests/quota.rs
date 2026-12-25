//! The byte quota under two writers at once.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use super::probe;
use super::*;

/// How many writers have found room, and word of each.
type Arrivals = Arc<(Mutex<usize>, Condvar)>;

/// Hold the first writer that has found room until a second one has found room too, or for a while if none
/// does. Under the account's lock the second cannot look before the first has published, so it never arrives
/// and finds no room after; a check that is not one step with the publishing lets both in, and both publish.
fn rendezvous(local: &str) -> Arrivals {
    let arrived = Arrivals::default();
    let seen = Arc::clone(&arrived);
    probe::on_quota_window(local, move || {
        let (count, changed) = &*seen;
        let mut count = count.lock().unwrap_or_else(PoisonError::into_inner);
        *count += 1;
        changed.notify_all();
        let _ = changed
            .wait_timeout_while(count, Duration::from_secs(3), |n| *n < 2)
            .unwrap_or_else(PoisonError::into_inner);
    });
    arrived
}

fn append(store: &DirMailStore, account: &Account, octets: usize) -> Result<MessageId, StoreError> {
    let data = vec![b'x'; octets];
    store.append(account, &Folder::inbox(), Flags::NONE, &mut &data[..], 1000)
}

/// Exactly one of two writes that each fit, and do not fit together, is taken. The second starts when the first
/// has found room and not yet published.
fn one_of_two(
    arrived: &Arrivals,
    store: &DirMailStore,
    account: &Account,
    other: impl FnOnce(&DirMailStore, &Account) -> Result<MessageId, StoreError> + Send + 'static,
) {
    let (a, who) = (store.clone(), account.clone());
    let (b, whom) = (store.clone(), account.clone());
    let first = thread::spawn(move || append(&a, &who, 40));
    let (count, changed) = &**arrived;
    drop(
        changed
            .wait_while(count.lock().unwrap(), |n| *n < 1)
            .unwrap(),
    );
    let second = thread::spawn(move || other(&b, &whom));
    let answers = [first.join().unwrap(), second.join().unwrap()];
    assert_eq!(
        answers.iter().filter(|a| a.is_ok()).count(),
        1,
        "{answers:?}"
    );
    assert!(answers.contains(&Err(StoreError::OverQuota)), "{answers:?}");
}

#[test]
fn two_writers_cannot_jointly_pass_the_quota() {
    for (tag, copying) in [
        ("quota-append", false),
        ("quota-copy", true),
        ("quota-from", true),
    ] {
        let dirs = Dirs::new(tag);
        let account = Account::new(tag, "example.org").unwrap();
        let store = dirs.open().with_byte_quota(100);
        let id = append(&store, &account, 40).unwrap();
        let arrived = rendezvous(tag);
        match (tag, copying) {
            (_, false) => one_of_two(&arrived, &store, &account, |s, a| append(s, a, 40)),
            ("quota-copy", _) => one_of_two(&arrived, &store, &account, move |s, a| {
                s.copy_to(a, id, &Folder::inbox())
            }),
            _ => one_of_two(&arrived, &store, &account, move |s, a| {
                s.copy_to_from(a, &Folder::inbox(), id, &Folder::inbox())
            }),
        }
        assert_eq!(store.quota_room(&account), Ok(Some(20)), "{tag}");
    }
}
