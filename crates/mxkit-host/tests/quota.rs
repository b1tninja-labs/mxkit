//! The byte quota of `DirMailStore`: what it counts, what it refuses, and what stays possible over it.

mod common;

use std::fs;

use common::{Scratch, ada, content, inbox};
use mxkit_host::{Account, DirMailStore, Flags, Folder, MailStore, MessageId, StoreError};

fn work() -> Folder {
    Folder::new("Work").unwrap()
}

fn put(store: &DirMailStore, account: &Account, octets: usize) -> Result<MessageId, StoreError> {
    let data = vec![b'x'; octets];
    store.append(account, &Folder::inbox(), Flags::NONE, &mut &data[..], 1000)
}

/// Every file of the account's `new`, staged ones included.
fn files(scratch: &Scratch) -> usize {
    fs::read_dir(scratch.new_dir()).map_or(0, Iterator::count)
}

#[test]
fn without_a_quota_nothing_is_refused_and_there_is_no_room_to_tell() {
    let scratch = Scratch::new();
    let store = scratch.open();
    put(&store, &ada(), 900).unwrap();
    assert_eq!(store.quota_room(&ada()), Ok(None));
}

#[test]
fn an_append_may_reach_the_quota_and_not_pass_it() {
    let scratch = Scratch::new();
    let store = scratch.open().with_byte_quota(100);
    assert_eq!(store.quota_room(&ada()), Ok(Some(100)));
    put(&store, &ada(), 60).unwrap();
    assert_eq!(store.quota_room(&ada()), Ok(Some(40)));
    let before = (files(&scratch), fs::read(scratch.state_file()).unwrap());
    assert_eq!(put(&store, &ada(), 41), Err(StoreError::OverQuota));
    // Nothing is left of the refused one, not a file and not a UID.
    assert_eq!(
        (files(&scratch), fs::read(scratch.state_file()).unwrap()),
        before
    );
    put(&store, &ada(), 40).unwrap();
    assert_eq!(store.quota_room(&ada()), Ok(Some(0)));
    assert_eq!(put(&store, &ada(), 1), Err(StoreError::OverQuota));
    // Each account has the quota to itself.
    let bob = Account::new("bob", "example.org").unwrap();
    put(&store, &bob, 100).unwrap();
}

#[test]
fn a_copy_that_does_not_fit_is_refused_and_leaves_nothing() {
    let scratch = Scratch::new();
    let store = scratch.open().with_byte_quota(100);
    let id = put(&store, &ada(), 60).unwrap();
    store.create_folder(&ada(), &work()).unwrap();
    let before = (files(&scratch), fs::read(scratch.state_file()).unwrap());
    assert_eq!(
        store.copy_to(&ada(), id, &work()),
        Err(StoreError::OverQuota)
    );
    assert_eq!(
        store.copy_to_from(&ada(), &Folder::inbox(), id, &work()),
        Err(StoreError::OverQuota)
    );
    assert_eq!(
        (files(&scratch), fs::read(scratch.state_file()).unwrap()),
        before
    );
    let small = put(&store, &ada(), 20).unwrap();
    store.copy_to(&ada(), small, &work()).unwrap();
    assert_eq!(store.quota_room(&ada()), Ok(Some(0)));
}

#[test]
fn delivered_mail_counts_and_an_account_over_quota_is_still_read_moved_and_emptied() {
    let scratch = Scratch::new();
    scratch.deliver(1000, &"a".repeat(80));
    scratch.deliver(1001, &"b".repeat(80));
    scratch.deliver(1002, &"c".repeat(80));
    let store = scratch.open().with_byte_quota(100);
    // Counted before any listing has put them in the state.
    assert_eq!(store.quota_room(&ada()), Ok(Some(0)));
    assert_eq!(put(&store, &ada(), 1), Err(StoreError::OverQuota));

    let listing = inbox(&store);
    let ids: Vec<_> = listing.messages.iter().map(|m| m.id).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(content(&store, ids[0]), "a".repeat(80));
    store.create_folder(&ada(), &work()).unwrap();
    store.move_to(&ada(), ids[0], &work()).unwrap();
    store
        .update_flags(&ada(), ids[1], Flags::DELETED, Flags::NONE)
        .unwrap();
    assert_eq!(
        store.expunge(&ada(), &Folder::inbox(), None),
        Ok(vec![ids[1]])
    );
    assert_eq!(put(&store, &ada(), 1), Err(StoreError::OverQuota));
    store.remove(&ada(), ids[2]).unwrap();
    store.remove(&ada(), ids[0]).unwrap();
    put(&store, &ada(), 100).unwrap();
}
