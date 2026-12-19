//! Renaming folders, copying and appending messages, and the conditional expunge, through the public traits.

mod common;

use std::fs;
use std::io::Cursor;
use std::str::FromStr;

use common::{Scratch, ada, content, inbox, snapshot};
use mxkit_host::{Flags, Folder, MailStore, StoreError};

fn folder(name: &str) -> Folder {
    Folder::new(name).unwrap()
}

#[test]
fn renaming_refuses_the_inbox_missing_folders_and_names_in_use() {
    let scratch = Scratch::new();
    let store = scratch.open();
    let (work, mail) = (folder("Work"), folder("Mail"));
    store.create_folder(&ada(), &work).unwrap();
    store.create_folder(&ada(), &mail).unwrap();
    let rename = |from: &Folder, to: &Folder| store.rename_folder(&ada(), from, to);
    assert_eq!(
        rename(&Folder::inbox(), &folder("Old")),
        Err(StoreError::InvalidFolder)
    );
    assert_eq!(
        rename(&folder("iNbOx"), &folder("Old")),
        Err(StoreError::InvalidFolder)
    );
    assert_eq!(
        rename(&work, &Folder::inbox()),
        Err(StoreError::FolderExists)
    );
    assert_eq!(
        rename(&work, &folder("INBOX")),
        Err(StoreError::FolderExists)
    );
    assert_eq!(rename(&work, &mail), Err(StoreError::FolderExists));
    assert_eq!(rename(&work, &work), Err(StoreError::FolderExists));
    assert_eq!(
        rename(&folder("Nowhere"), &folder("Else")),
        Err(StoreError::NoSuchFolder)
    );
    // A missing source is reported before anything about the target.
    assert_eq!(
        rename(&folder("Nowhere"), &mail),
        Err(StoreError::NoSuchFolder)
    );
    assert_eq!(
        store.folders(&ada()).unwrap(),
        [Folder::inbox(), work, mail],
        "a refused rename changed something"
    );
    // The inbox is still the inbox.
    assert_eq!(inbox(&store).messages, []);
}

/// Folder names are flat: a delimiter is a character like any other, and renaming `a` leaves `a/b` alone.
#[test]
fn a_rename_does_not_touch_folders_whose_names_start_the_same_way() {
    let scratch = Scratch::new();
    let store = scratch.open();
    for name in ["a", "a/b", "a/b/c", "ab"] {
        store.create_folder(&ada(), &folder(name)).unwrap();
    }
    store
        .rename_folder(&ada(), &folder("a"), &folder("z"))
        .unwrap();
    assert_eq!(
        store.folders(&ada()).unwrap(),
        [
            Folder::inbox(),
            folder("z"),
            folder("a/b"),
            folder("a/b/c"),
            folder("ab")
        ]
    );
    // A name with a delimiter is a name, and may be the target.
    store
        .rename_folder(&ada(), &folder("z"), &folder("x/y"))
        .unwrap();
    assert!(store.list(&ada(), &folder("x/y")).is_ok());
    assert_eq!(
        store.rename_folder(&ada(), &folder("x/y"), &folder("a/b")),
        Err(StoreError::FolderExists)
    );
}

#[test]
fn appended_mail_is_a_message_of_the_delivery_store_that_changes_nothing_else_there() {
    let scratch = Scratch::new();
    let delivered = scratch.deliver(1000, "one");
    let store = scratch.open();
    let before = snapshot(&scratch.root);
    store.create_folder(&ada(), &folder("Sent")).unwrap();
    let flags = Flags::SEEN | Flags::ANSWERED;
    let id = store
        .append(
            &ada(),
            &folder("Sent"),
            flags,
            &mut Cursor::new(&b"From: a\r\n\r\nhello\r\n"[..]),
            1 << 20,
        )
        .unwrap();
    // The one thing the delivery store gained is one file in `new`; what was there is as it was.
    let after = snapshot(&scratch.root);
    let added: Vec<_> = after.iter().filter(|e| !before.contains(e)).collect();
    assert_eq!(added.len(), 1, "{added:?}");
    assert_eq!(added[0].0.parent(), delivered.parent());
    assert_eq!(added[0].3, b"From: a\r\n\r\nhello\r\n");
    let name = added[0].0.file_name().unwrap().to_str().unwrap().to_owned();
    let parts: Vec<_> = name.split('.').collect();
    assert_eq!(parts.len(), 4, "{name}");
    assert!(parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())));
    assert!(parts[0].len() >= 12 && parts[1].len() == 9);

    // A held maildrop does not stop new mail, and a message appended to the inbox is new mail.
    let lock = store.lock_maildrop(&ada()).unwrap();
    let to_inbox = store
        .append(
            &ada(),
            &Folder::inbox(),
            Flags::NONE,
            &mut Cursor::new(&b"x"[..]),
            10,
        )
        .unwrap();
    drop(lock);
    let listing = inbox(&store);
    assert_eq!(listing.messages.len(), 2);
    assert!(listing.messages.iter().any(|m| m.id == to_inbox));
    assert_eq!(content(&store, id), "From: a\r\n\r\nhello\r\n");
    let sent = store.list(&ada(), &folder("Sent")).unwrap();
    assert_eq!(sent.messages.len(), 1);
    assert_eq!(sent.messages[0].flags, flags);
}

#[test]
fn append_errors_say_what_is_wrong_and_nothing_of_the_message() {
    let scratch = Scratch::new();
    let store = scratch.open();
    let mut secret = Cursor::new(&b"hunter2\0"[..]);
    let error = store
        .append(&ada(), &Folder::inbox(), Flags::NONE, &mut secret, 100)
        .unwrap_err();
    assert_eq!(error, StoreError::InvalidMessage);
    for text in [format!("{error}"), format!("{error:?}")] {
        assert!(!text.contains("hunter2"), "{text}");
    }
    assert_eq!(
        store
            .append(
                &ada(),
                &Folder::inbox(),
                Flags::NONE,
                &mut Cursor::new(&b"abc"[..]),
                2
            )
            .unwrap_err(),
        StoreError::TooLarge
    );
}

/// What the inbox is given by the store of the delivery writer, every folder has too: flags, identifiers,
/// UIDs that go up and are not reused, and a listing in order of UID, across a restart.
#[test]
fn a_folder_other_than_the_inbox_lists_opens_and_keeps_flags_and_uids_across_restarts() {
    let scratch = Scratch::new();
    for (n, text) in ["one", "two", "three", "four"].iter().enumerate() {
        scratch.deliver(1000 + n as u64, text);
    }
    let store = scratch.open();
    let ids: Vec<_> = inbox(&store).messages.iter().map(|m| m.id).collect();
    let (work, archive) = (folder("Work"), folder("Archive"));
    store.create_folder(&ada(), &work).unwrap();
    store.create_folder(&ada(), &archive).unwrap();
    // Moved in an order that is not the order of arrival: the listing goes by UID.
    assert_eq!(store.move_to(&ada(), ids[2], &work), Ok(1));
    assert_eq!(store.move_to(&ada(), ids[0], &work), Ok(2));
    assert_eq!(store.move_to(&ada(), ids[3], &archive), Ok(1));
    // Flags: one at a time and as a batch, in a folder that is not the inbox.
    assert_eq!(
        store.update_flags(&ada(), ids[2], Flags::SEEN, Flags::NONE),
        Ok(Flags::SEEN)
    );
    let unknown = mxkit_host::MessageId::from_str("0000000000000001-1").unwrap();
    let answers = store
        .update_flags_many(
            &ada(),
            &[
                (ids[0], Flags::FLAGGED | Flags::DELETED, Flags::NONE),
                (unknown, Flags::SEEN, Flags::NONE),
                (ids[0], Flags::NONE, Flags::DELETED),
            ],
        )
        .unwrap();
    assert_eq!(
        answers,
        [
            Ok(Flags::FLAGGED | Flags::DELETED),
            Err(StoreError::NoSuchMessage),
            Ok(Flags::FLAGGED)
        ]
    );
    drop(store);

    let store = scratch.open();
    let listing = store.list(&ada(), &work).unwrap();
    let summary: Vec<_> = listing
        .messages
        .iter()
        .map(|m| (m.id, m.uid, m.flags))
        .collect();
    assert_eq!(
        summary,
        [(ids[2], 1, Flags::SEEN), (ids[0], 2, Flags::FLAGGED)]
    );
    assert_eq!(listing.uid_next, 3);
    assert_eq!(content(&store, ids[2]), "three");
    assert_eq!(content(&store, ids[3]), "four");
    // The inbox is empty of what moved, and the other folder is its own.
    assert_eq!(inbox(&store).messages.len(), 1);
    assert_eq!(store.list(&ada(), &archive).unwrap().messages.len(), 1);
    // Between folders the UID is new each time and above every one the folder gave.
    assert_eq!(store.move_to(&ada(), ids[2], &archive), Ok(2));
    assert_eq!(store.move_to(&ada(), ids[2], &work), Ok(3));
    assert_eq!(store.list(&ada(), &work).unwrap().uid_next, 4);
    // A message removed from a folder is gone for good, and its UID is not given again.
    store.remove(&ada(), ids[2]).unwrap();
    assert_eq!(store.remove(&ada(), ids[2]), Err(StoreError::NoSuchMessage));
    assert_eq!(store.move_to(&ada(), ids[0], &work), Ok(2));
    assert_eq!(store.move_to(&ada(), ids[3], &work), Ok(4));
}

#[test]
fn a_message_that_went_from_the_store_leaves_its_folder_and_keeps_its_uid_taken() {
    let scratch = Scratch::new();
    let path = scratch.deliver(1000, "one");
    scratch.deliver(2000, "two");
    let store = scratch.open();
    let ids: Vec<_> = inbox(&store).messages.iter().map(|m| m.id).collect();
    store.create_folder(&ada(), &folder("Work")).unwrap();
    store.move_to(&ada(), ids[0], &folder("Work")).unwrap();
    store.move_to(&ada(), ids[1], &folder("Work")).unwrap();
    fs::remove_file(path).unwrap();
    let listing = store.list(&ada(), &folder("Work")).unwrap();
    assert_eq!(listing.messages.len(), 1);
    assert_eq!((listing.messages[0].id, listing.uid_next), (ids[1], 3));
    assert_eq!(
        store.open(&ada(), ids[0]).err(),
        Some(StoreError::NoSuchMessage)
    );
}

/// The limit is the account's, folders together.
#[test]
fn messages_of_every_folder_count_against_the_account() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    scratch.deliver(2000, "two");
    let store = scratch.open_with(2, 10);
    let work = folder("Work");
    store.create_folder(&ada(), &work).unwrap();
    for message in inbox(&store).messages {
        store.move_to(&ada(), message.id, &work).unwrap();
    }
    let refused = store.append(
        &ada(),
        &Folder::inbox(),
        Flags::NONE,
        &mut Cursor::new(&b"x"[..]),
        10,
    );
    assert_eq!(refused, Err(StoreError::TooManyMessages));
    let ids: Vec<_> = store
        .list(&ada(), &work)
        .unwrap()
        .messages
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(
        store.copy_to(&ada(), ids[0], &Folder::inbox()),
        Err(StoreError::TooManyMessages)
    );
    assert_eq!(store.expunge(&ada(), &work, None), Ok(vec![]));
    store.remove(&ada(), ids[0]).unwrap();
    assert!(store.copy_to(&ada(), ids[1], &work).is_ok());
}
