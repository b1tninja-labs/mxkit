//! Renaming folders, copying and appending messages, and the conditional expunge, through the public traits.

mod common;

use common::{Scratch, ada, inbox};
use mxkit_host::{Folder, MailStore, StoreError};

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
