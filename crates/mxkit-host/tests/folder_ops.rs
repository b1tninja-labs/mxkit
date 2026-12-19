//! Renaming folders, copying and appending messages, and the conditional expunge, through the public traits.

mod common;

use std::io::Cursor;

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
