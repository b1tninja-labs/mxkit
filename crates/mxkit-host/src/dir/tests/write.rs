//! What the store changes besides flags and removals: folder names, copies, appended messages and the
//! conditional expunge. Counts and hooks are per thread (see `probe`); nothing here waits on wall time.

use super::*;

fn work() -> Folder {
    Folder::new("Work").unwrap()
}

fn folder(name: &str) -> Folder {
    Folder::new(name).unwrap()
}

/// A store that has only what the traits require, so that every default shows.
struct Bare;

impl MailStore for Bare {
    fn folders(&self, _: &Account) -> Result<Vec<Folder>, StoreError> {
        Err(StoreError::Locked)
    }
    fn create_folder(&self, _: &Account, _: &Folder) -> Result<(), StoreError> {
        Err(StoreError::Locked)
    }
    fn remove_folder(&self, _: &Account, _: &Folder) -> Result<(), StoreError> {
        Err(StoreError::Locked)
    }
    fn list(&self, _: &Account, _: &Folder) -> Result<crate::Listing, StoreError> {
        Err(StoreError::Locked)
    }
    fn open(&self, _: &Account, _: MessageId) -> Result<Box<dyn std::io::Read + Send>, StoreError> {
        Err(StoreError::Locked)
    }
    fn update_flags(
        &self,
        _: &Account,
        _: MessageId,
        _: Flags,
        _: Flags,
    ) -> Result<Flags, StoreError> {
        Err(StoreError::Locked)
    }
    fn move_to(&self, _: &Account, _: MessageId, _: &Folder) -> Result<u32, StoreError> {
        Err(StoreError::Locked)
    }
    fn remove(&self, _: &Account, _: MessageId) -> Result<(), StoreError> {
        Err(StoreError::Locked)
    }
    fn lock_maildrop(&self, _: &Account) -> Result<Box<dyn Maildrop>, StoreError> {
        Err(StoreError::Locked)
    }
}

#[test]
fn the_defaults_of_the_new_methods_say_not_supported() {
    let store = Bare;
    assert_eq!(
        store.rename_folder(&ada(), &work(), &folder("Other")),
        Err(StoreError::NotSupported)
    );
}

#[test]
fn renaming_changes_the_name_and_nothing_else_in_one_save() {
    let dirs = Dirs::new("rename");
    dirs.deliver(&ada(), 3);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    store.move_to(&ada(), ids[0], &work()).unwrap();
    store.move_to(&ada(), ids[1], &work()).unwrap();
    store
        .update_flags(&ada(), ids[1], Flags::SEEN | Flags::FLAGGED, Flags::NONE)
        .unwrap();
    let before = store.list(&ada(), &work()).unwrap();

    let counts = probe::counts();
    store
        .rename_folder(&ada(), &work(), &folder("Archive"))
        .unwrap();
    let spent = probe::counts();
    assert_eq!(spent.state_saves - counts.state_saves, 1);
    // The state file only, and its directory: no message file is touched.
    assert!(
        spent.syncs - counts.syncs <= 3,
        "{spent:?} after {counts:?}"
    );

    assert_eq!(
        store.list(&ada(), &work()).err(),
        Some(StoreError::NoSuchFolder)
    );
    let after = store.list(&ada(), &folder("Archive")).unwrap();
    assert_eq!(after, before);
    assert_eq!(
        store.folders(&ada()).unwrap(),
        [Folder::inbox(), folder("Archive")]
    );
    // Same after a restart, and the next UID there goes on from where it was.
    drop(store);
    let store = dirs.open();
    assert_eq!(store.list(&ada(), &folder("Archive")).unwrap(), after);
    assert_eq!(
        store.move_to(&ada(), ids[2], &folder("Archive")),
        Ok(before.uid_next)
    );
}

#[test]
fn a_rename_that_cannot_be_saved_changes_nothing() {
    let dirs = Dirs::new("rename-fail");
    let store = dirs.open();
    store.create_folder(&ada(), &work()).unwrap();
    probe::fail_saves(true);
    let failed = store.rename_folder(&ada(), &work(), &folder("Archive"));
    probe::fail_saves(false);
    assert!(failed.is_err());
    assert_eq!(
        store.folders(&ada()).unwrap(),
        [Folder::inbox(), work()],
        "the name in memory outlived the failed save"
    );
    drop(store);
    assert_eq!(
        dirs.open().folders(&ada()).unwrap(),
        [Folder::inbox(), work()]
    );
}

#[test]
fn a_folder_made_again_under_the_old_name_is_a_new_one() {
    let dirs = Dirs::new("rename-again");
    dirs.deliver(&ada(), 2);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    store.move_to(&ada(), ids[0], &work()).unwrap();
    let first = store.list(&ada(), &work()).unwrap();
    store
        .rename_folder(&ada(), &work(), &folder("Archive"))
        .unwrap();
    store.create_folder(&ada(), &work()).unwrap();
    let again = store.list(&ada(), &work()).unwrap();
    let moved = store.list(&ada(), &folder("Archive")).unwrap();
    assert_eq!(moved.uid_validity, first.uid_validity);
    assert!(again.uid_validity > first.uid_validity);
    assert_eq!(again.messages.len(), 0);
    // A UID of the former incarnation is not the new folder's: the validity says so.
    store.move_to(&ada(), ids[1], &work()).unwrap();
    let again = store.list(&ada(), &work()).unwrap();
    assert_eq!(again.messages[0].uid, first.messages[0].uid);
    assert_ne!(again.uid_validity, first.uid_validity);
    // Nothing the account has made shares a validity, however the folders were named and renamed.
    store
        .rename_folder(&ada(), &folder("Archive"), &folder("Older"))
        .unwrap();
    store.create_folder(&ada(), &folder("Archive")).unwrap();
    let mut seen = std::collections::HashSet::new();
    for name in [Folder::inbox(), work(), folder("Older"), folder("Archive")] {
        assert!(seen.insert(store.list(&ada(), &name).unwrap().uid_validity));
    }
}
