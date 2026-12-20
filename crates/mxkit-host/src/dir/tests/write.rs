//! What the store changes besides flags and removals: folder names, copies, appended messages and the
//! conditional expunge. Counts and hooks are per thread (see `probe`); nothing here waits on wall time.

use super::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

fn work() -> Folder {
    Folder::new("Work").unwrap()
}

fn folder(name: &str) -> Folder {
    Folder::new(name).unwrap()
}

/// A store that has only what the traits require, so that every default shows.
pub(super) struct Bare;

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

/// A held maildrop that has only what the trait requires.
struct Plain;

impl Maildrop for Plain {
    fn remove(&mut self, _: MessageId) -> Result<(), StoreError> {
        Ok(())
    }
}

#[test]
fn the_defaults_of_the_new_methods_say_not_supported() {
    let store = Bare;
    assert_eq!(
        store.rename_folder(&ada(), &work(), &folder("Other")),
        Err(StoreError::NotSupported)
    );
    assert_eq!(
        store.append(&ada(), &work(), Flags::NONE, &mut std::io::empty(), 10),
        Err(StoreError::NotSupported)
    );
    let id = MessageId {
        epoch: 1,
        sequence: 1,
    };
    assert_eq!(
        store.copy_to(&ada(), id, &work()),
        Err(StoreError::NotSupported)
    );
    assert_eq!(
        store.expunge(&ada(), &work(), None),
        Err(StoreError::NotSupported)
    );
    assert_eq!(
        Plain.expunge(&Folder::inbox(), None),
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

// ---- append -------------------------------------------------------------------------------------------------

use std::io::{self, Cursor, Read};

impl Dirs {
    fn new_dir(&self, account: &Account) -> PathBuf {
        self.base
            .join("mail")
            .join(account.domain())
            .join(account.local())
            .join("new")
    }

    /// The names in the account's `new`, sorted.
    fn names(&self, account: &Account) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.new_dir(account))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn read_all(store: &DirMailStore, account: &Account, id: MessageId) -> Vec<u8> {
    let mut out = Vec::new();
    store
        .open(account, id)
        .unwrap()
        .read_to_end(&mut out)
        .unwrap();
    out
}

fn drafts() -> Folder {
    folder("Drafts")
}

/// A reader that says how much was asked of it, and fails after `fail_at` octets if told to.
struct Counting {
    left: usize,
    asked: usize,
    fail_at: Option<usize>,
}

impl Read for Counting {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.fail_at.is_some_and(|at| self.asked >= at) {
            return Err(io::Error::new(io::ErrorKind::ConnectionReset, "gone"));
        }
        let n = buf.len().min(self.left);
        buf[..n].fill(b'x');
        self.left -= n;
        self.asked += n;
        Ok(n)
    }
}

#[test]
fn an_appended_message_is_listed_read_and_kept_with_its_flags() {
    let dirs = Dirs::new("append");
    dirs.deliver(&ada(), 2);
    let store = dirs.open();
    store.create_folder(&ada(), &drafts()).unwrap();
    let before = store.list(&ada(), &drafts()).unwrap();
    let flags = Flags::SEEN | Flags::DRAFT;

    let counts = probe::counts();
    let id = store
        .append(
            &ada(),
            &drafts(),
            flags,
            &mut Cursor::new(b"Subject: hi\r\n\r\nbody\r\n"),
            1000,
        )
        .unwrap();
    let spent = probe::counts();
    assert_eq!(spent.state_saves - counts.state_saves, 1);
    assert_eq!(spent.state_reads, counts.state_reads);
    assert!(
        spent.syncs - counts.syncs <= 8,
        "{spent:?} after {counts:?}"
    );

    let listing = store.list(&ada(), &drafts()).unwrap();
    assert_eq!(listing.uid_validity, before.uid_validity);
    assert_eq!(listing.uid_next, before.uid_next + 1);
    assert_eq!(listing.messages.len(), 1);
    let message = listing.messages[0];
    assert_eq!(
        (message.id, message.uid, message.flags, message.size),
        (id, before.uid_next, flags, 21)
    );
    assert_eq!(read_all(&store, &ada(), id), b"Subject: hi\r\n\r\nbody\r\n");
    // The inbox has only what was delivered.
    assert_eq!(ids(&store, &ada()).len(), 2);

    // The file has a name the delivery store's contract gives, and nothing else is left in the directory.
    let names = dirs.names(&ada());
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(
        names
            .iter()
            .all(|n| super::super::delivered::is_message_name(n))
    );
    // The same after a restart: the name is one the state accepts.
    drop(store);
    let store = dirs.open();
    assert_eq!(store.list(&ada(), &drafts()).unwrap().messages[0].id, id);
    assert_eq!(read_all(&store, &ada(), id), b"Subject: hi\r\n\r\nbody\r\n");
}

#[test]
fn an_account_that_has_had_no_mail_gets_its_directories_and_nothing_else() {
    let dirs = Dirs::new("append-fresh");
    let store = dirs.open();
    let bob = Account::new("bob", "example.org").unwrap();
    let id = store
        .append(
            &bob,
            &Folder::inbox(),
            Flags::NONE,
            &mut Cursor::new(b"x"),
            10,
        )
        .unwrap();
    assert_eq!(read_all(&store, &bob, id), b"x");
    let mailbox = dirs.base.join("mail/example.org/bob");
    let entries: Vec<_> = fs::read_dir(&mailbox)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(entries, ["new"], "the writer's tmp is the writer's to make");
    // Mail that arrives after goes on from there.
    fs::write(mailbox.join("new/000000000001.000000000.7.0"), "late").unwrap();
    assert_eq!(
        store.list(&bob, &Folder::inbox()).unwrap().messages.len(),
        2
    );
}

#[test]
fn a_message_over_the_bound_or_with_a_nul_is_refused_and_leaves_nothing() {
    let dirs = Dirs::new("append-refuse");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    let before = dirs.names(&ada());
    let append =
        |data: &mut dyn Read, max| store.append(&ada(), &Folder::inbox(), Flags::NONE, data, max);

    assert!(append(&mut Cursor::new(vec![b'x'; 100]), 100).is_ok());
    assert_eq!(
        append(&mut Cursor::new(vec![b'x'; 101]), 100),
        Err(StoreError::TooLarge)
    );
    // The reader is not read past one octet more than the bound.
    let mut endless = Counting {
        left: usize::MAX,
        asked: 0,
        fail_at: None,
    };
    assert_eq!(append(&mut endless, 70_000), Err(StoreError::TooLarge));
    assert!(endless.asked <= 70_001, "{}", endless.asked);
    // A NUL in the first piece, and in a later one.
    assert_eq!(
        append(&mut Cursor::new(b"ab\0cd".to_vec()), 100),
        Err(StoreError::InvalidMessage)
    );
    let mut late = vec![b'x'; 200_000];
    late[150_000] = 0;
    assert_eq!(
        append(&mut Cursor::new(late), 1 << 20),
        Err(StoreError::InvalidMessage)
    );
    // The reader failing is a failure of the store's, with nothing of the reader in it.
    let mut broken = Counting {
        left: 1000,
        asked: 0,
        fail_at: Some(10),
    };
    assert_eq!(
        append(&mut broken, 5000),
        Err(StoreError::Io(io::ErrorKind::ConnectionReset))
    );
    // An empty message is a message.
    assert!(append(&mut Cursor::new(Vec::new()), 0).is_ok());

    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(listing.messages.len(), 3);
    assert_eq!(listing.uid_next, 4, "a refused message used a UID");
    // Only the two that were taken, and what was delivered.
    assert_eq!(dirs.names(&ada()).len(), before.len() + 2);
}

#[test]
fn a_folder_that_is_missing_is_known_before_the_data_is_read() {
    struct Untouched;
    impl Read for Untouched {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("read");
        }
    }
    let dirs = Dirs::new("append-nofolder");
    let store = dirs.open();
    assert_eq!(
        store.append(&ada(), &drafts(), Flags::NONE, &mut Untouched, 10),
        Err(StoreError::NoSuchFolder)
    );
    assert!(!dirs.new_dir(&ada()).exists(), "made a mailbox for nothing");
}

#[test]
fn an_account_at_its_limit_takes_no_more_until_a_message_is_gone() {
    let dirs = Dirs::new("append-limit");
    dirs.deliver(&ada(), 2);
    let limits = crate::Limits {
        max_messages: 2,
        max_folders: 10,
    };
    let store =
        DirMailStore::with_limits(dirs.base.join("mail"), dirs.base.join("state"), limits).unwrap();
    let ids = ids(&store, &ada());
    let append = || {
        store.append(
            &ada(),
            &Folder::inbox(),
            Flags::NONE,
            &mut Cursor::new(b"x"),
            10,
        )
    };
    assert_eq!(append(), Err(StoreError::TooManyMessages));
    assert_eq!(dirs.names(&ada()).len(), 2);
    store.remove(&ada(), ids[0]).unwrap();
    assert!(append().is_ok());
    assert_eq!(append(), Err(StoreError::TooManyMessages));
}

/// A crash is a failure at one step and nothing after it. Before the state is saved nothing was kept, not even
/// a UID; the written file is not a message and goes with the error.
#[test]
fn a_failure_before_the_state_is_saved_leaves_no_trace() {
    let dirs = Dirs::new("append-early");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    store.create_folder(&ada(), &drafts()).unwrap();
    let before = store.list(&ada(), &drafts()).unwrap();
    let names = dirs.names(&ada());

    probe::fail_saves(true);
    let failed = store.append(&ada(), &drafts(), Flags::NONE, &mut Cursor::new(b"x"), 10);
    probe::fail_saves(false);
    assert!(failed.is_err());
    assert_eq!(dirs.names(&ada()), names);
    drop(store);
    let store = dirs.open();
    assert_eq!(store.list(&ada(), &drafts()).unwrap(), before);
    // The next one has the UID the failed one would have had: nothing was given out.
    store
        .append(&ada(), &drafts(), Flags::NONE, &mut Cursor::new(b"y"), 10)
        .unwrap();
    assert_eq!(
        store.list(&ada(), &drafts()).unwrap().messages[0].uid,
        before.uid_next
    );
}

/// After the state is saved and before the file is a message: a record of a file that is not there, which the
/// next scan drops, and a UID that is used up and never given again.
#[test]
fn a_failure_after_the_state_is_saved_burns_the_uid_and_shows_no_message() {
    let dirs = Dirs::new("append-late");
    let store = dirs.open();
    store.create_folder(&ada(), &drafts()).unwrap();
    let first = store
        .append(&ada(), &drafts(), Flags::NONE, &mut Cursor::new(b"one"), 10)
        .unwrap();
    let before = store.list(&ada(), &drafts()).unwrap();

    probe::fail_renames(true);
    let failed = store.append(&ada(), &drafts(), Flags::NONE, &mut Cursor::new(b"two"), 10);
    probe::fail_renames(false);
    assert!(failed.is_err());
    // No second message, no file besides the first, and no leftover of the write.
    assert_eq!(dirs.names(&ada()).len(), 1, "{:?}", dirs.names(&ada()));
    drop(store);

    let store = dirs.open();
    let listing = store.list(&ada(), &drafts()).unwrap();
    assert_eq!(
        listing.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        [first]
    );
    assert_eq!(listing.uid_validity, before.uid_validity);
    assert!(listing.uid_next > before.uid_next, "the UID was given back");
    let third = store
        .append(
            &ada(),
            &drafts(),
            Flags::NONE,
            &mut Cursor::new(b"three"),
            10,
        )
        .unwrap();
    let listing = store.list(&ada(), &drafts()).unwrap();
    let uids: Vec<_> = listing.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [1, 3], "a UID was repeated or moved");
    assert_ne!(third, first);
    assert_eq!(read_all(&store, &ada(), third), b"three");
}

/// After the rename the message is stored and recorded. A flush that fails then (a scanner that holds the file
/// open, a directory that cannot be flushed) does not make the append a failure: a client told so retries, and
/// the message is there twice.
#[test]
fn a_flush_that_fails_after_the_rename_does_not_fail_the_append() {
    let dirs = Dirs::new("append-post");
    let store = dirs.open();
    store.create_folder(&ada(), &drafts()).unwrap();
    let before = store.list(&ada(), &drafts()).unwrap();

    probe::fail_post_rename(true);
    let stored = store.append(&ada(), &drafts(), Flags::NONE, &mut Cursor::new(b"one"), 10);
    probe::fail_post_rename(false);
    let id = stored.expect("the message was stored");

    assert_eq!(dirs.names(&ada()).len(), 1, "{:?}", dirs.names(&ada()));
    let listing = store.list(&ada(), &drafts()).unwrap();
    assert_eq!(
        listing.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        [id]
    );
    assert_eq!(listing.uid_next, before.uid_next + 1);
    assert_eq!(read_all(&store, &ada(), id), b"one");
    drop(store);
    let listing = dirs.open().list(&ada(), &drafts()).unwrap();
    assert_eq!(listing.messages.len(), 1);
    assert_eq!(listing.uid_next, before.uid_next + 1);
}

#[test]
fn a_flush_that_fails_after_the_rename_does_not_fail_the_copy() {
    let dirs = Dirs::new("copy-post");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    let source = ids(&store, &ada())[0];
    store.create_folder(&ada(), &work()).unwrap();

    probe::fail_post_rename(true);
    let copied = store.copy_to(&ada(), source, &work());
    probe::fail_post_rename(false);
    let copy = copied.expect("the copy was stored");

    assert_eq!(dirs.names(&ada()).len(), 2, "{:?}", dirs.names(&ada()));
    let listing = store.list(&ada(), &work()).unwrap();
    assert_eq!(
        listing.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        [copy]
    );
    assert_eq!(listing.uid_next, 2);
    assert_eq!(read_all(&store, &ada(), copy), b"message 0\r\n");
}

/// While A's data is read, A's file is staged, and B appends under the very same first name.
struct Meanwhile<'a> {
    other: &'a DirMailStore,
    got: &'a std::cell::RefCell<Option<Result<MessageId, StoreError>>>,
    sent: bool,
}
impl Read for Meanwhile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.sent {
            return Ok(0);
        }
        self.sent = true;
        let theirs = self.other.append(
            &ada(),
            &Folder::inbox(),
            Flags::NONE,
            &mut Cursor::new(b"BBBB"),
            100,
        );
        *self.got.borrow_mut() = Some(theirs);
        buf[..4].copy_from_slice(b"AAAA");
        Ok(4)
    }
}

/// Two stores with state directories of their own over one delivery store draw the same staging name (the
/// same process number, each counting from 0 in its own `made`). Neither may remove or write through the
/// other's live file.
#[test]
fn two_stores_that_draw_the_same_staging_name_keep_each_others_data() {
    let dirs = Dirs::new("append-two");
    let a = dirs.open();
    let b = DirMailStore::open(dirs.base.join("mail"), dirs.base.join("state-b")).unwrap();

    let got = std::cell::RefCell::new(None);
    probe::force_staging_name(Some("~append.same.tmp"));
    let mine = a.append(
        &ada(),
        &Folder::inbox(),
        Flags::NONE,
        &mut Meanwhile {
            other: &b,
            got: &got,
            sent: false,
        },
        100,
    );
    probe::force_staging_name(None);

    let theirs = got.borrow_mut().take().unwrap().expect("B's append");
    let mine = mine.expect("A's append");
    assert_eq!(read_all(&a, &ada(), mine), b"AAAA");
    assert_eq!(read_all(&b, &ada(), theirs), b"BBBB");
    assert_eq!(dirs.names(&ada()).len(), 2, "{:?}", dirs.names(&ada()));
}

/// The name of a message is taken in the moment that it is given: a writer that makes the name between a look
/// and the act must not be replaced, and the record that named it is taken back.
#[test]
fn a_name_that_appears_as_the_message_takes_it_is_not_replaced() {
    let dirs = Dirs::new("append-race");
    let store = dirs.open();
    store.create_folder(&ada(), &drafts()).unwrap();
    probe::on_publish_window(Some(Rc::new(|target: &Path| {
        fs::write(target, "theirs").unwrap();
    })));
    let failed = store.append(
        &ada(),
        &drafts(),
        Flags::NONE,
        &mut Cursor::new(b"mine"),
        10,
    );
    probe::on_publish_window(None);
    assert_eq!(failed, Err(StoreError::Io(io::ErrorKind::AlreadyExists)));

    let names = dirs.names(&ada());
    assert_eq!(names.len(), 1, "{names:?}: the staged file stayed");
    assert_eq!(
        fs::read(dirs.new_dir(&ada()).join(&names[0])).unwrap(),
        b"theirs"
    );
    // Not in the folder: the file is not ours. It has a name that this crate makes and no record, so it is an
    // orphan, not new mail.
    assert_eq!(store.list(&ada(), &drafts()).unwrap().messages.len(), 0);
    assert_eq!(ids(&store, &ada()).len(), 0);
    assert_eq!(store.orphaned(&ada()), Ok(1));
}

impl Dirs {
    fn state_file(&self, account: &Account) -> PathBuf {
        self.base
            .join("state")
            .join(account.domain())
            .join(account.local())
            .join("state")
    }
}

/// With the state file gone, the next one starts above every validity the account ever gave, so a client's
/// cache of a folder that was there is never taken for the new INBOX's or another folder's.
#[test]
fn a_lost_state_file_does_not_take_validities_back() {
    let dirs = Dirs::new("validity-floor");
    let store = dirs.open();
    let mut greatest = 0;
    for name in ["A", "B", "C", "D"] {
        store.create_folder(&ada(), &folder(name)).unwrap();
        greatest = greatest.max(store.list(&ada(), &folder(name)).unwrap().uid_validity);
    }
    drop(store);
    fs::remove_file(dirs.state_file(&ada())).unwrap();

    let store = dirs.open();
    let inbox = store.list(&ada(), &Folder::inbox()).unwrap().uid_validity;
    assert!(inbox > greatest, "{inbox} after {greatest}");
    store.create_folder(&ada(), &folder("A")).unwrap();
    assert!(store.list(&ada(), &folder("A")).unwrap().uid_validity > inbox);
}

/// A state put back from a backup holds fewer validities than were given since; it does not take them back.
#[test]
fn a_state_restored_from_a_backup_does_not_take_validities_back() {
    let dirs = Dirs::new("validity-backup");
    let store = dirs.open();
    store.list(&ada(), &Folder::inbox()).unwrap();
    let backup = fs::read(dirs.state_file(&ada())).unwrap();
    store.create_folder(&ada(), &folder("X")).unwrap();
    let given = store.list(&ada(), &folder("X")).unwrap().uid_validity;
    drop(store);
    fs::write(dirs.state_file(&ada()), backup).unwrap();

    let store = dirs.open();
    store.create_folder(&ada(), &folder("Y")).unwrap();
    assert!(store.list(&ada(), &folder("Y")).unwrap().uid_validity > given);
}

/// What `append` and `copy_to` make has a name that tells it from delivered mail, so that a lost state file
/// does not turn Sent and Drafts into new mail of the inbox.
#[test]
fn what_append_and_copy_make_is_not_new_mail_when_the_state_is_lost() {
    let dirs = Dirs::new("orphans");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    store.create_folder(&ada(), &drafts()).unwrap();
    store.create_folder(&ada(), &work()).unwrap();
    store
        .append(
            &ada(),
            &drafts(),
            Flags::SEEN,
            &mut Cursor::new(b"draft"),
            100,
        )
        .unwrap();
    let delivered = ids(&store, &ada())[0];
    store.copy_to(&ada(), delivered, &work()).unwrap();
    // The two names are the crate's, and the delivered one is not.
    let names = dirs.names(&ada());
    let marked: Vec<_> = names
        .iter()
        .filter(|n| super::super::delivered::is_appended(n))
        .collect();
    assert_eq!((names.len(), marked.len()), (3, 2), "{names:?}");
    assert!(
        names
            .iter()
            .all(|n| super::super::delivered::is_message_name(n))
    );
    assert_eq!(store.orphaned(&ada()), Ok(0));
    drop(store);

    fs::remove_file(dirs.state_file(&ada())).unwrap();
    let store = dirs.open();
    // Delivered mail is the inbox's again; the others are not.
    assert_eq!(ids(&store, &ada()).len(), 1);
    assert_eq!(store.orphaned(&ada()), Ok(2));

    let recovered = folder("Recovered");
    assert_eq!(
        store.recover_orphans(&ada(), &recovered),
        Err(StoreError::NoSuchFolder)
    );
    store.create_folder(&ada(), &recovered).unwrap();
    assert_eq!(store.recover_orphans(&ada(), &recovered), Ok(2));
    assert_eq!(store.orphaned(&ada()), Ok(0));
    assert_eq!(store.recover_orphans(&ada(), &recovered), Ok(0));
    let listing = store.list(&ada(), &recovered).unwrap();
    let mut bodies: Vec<_> = listing
        .messages
        .iter()
        .map(|m| read_all(&store, &ada(), m.id))
        .collect();
    bodies.sort();
    assert_eq!(bodies, [b"draft".to_vec(), b"message 0\r\n".to_vec()]);
    assert_eq!(ids(&store, &ada()).len(), 1);
}

#[test]
fn the_corrupt_state_error_names_the_file() {
    let text = StoreError::CorruptState.to_string();
    assert!(text.contains("`state`"), "{text}");
    // Only the name of the file: no directory, account or domain.
    assert!(!text.contains(['/', '\\']), "{text}");
}

/// The staged files that a crash left are cleared when the account is next written, once they are old; one that
/// is young may be a write that is under way, and nothing else of the directory is touched.
#[test]
fn old_staged_files_are_swept_when_the_account_is_written_to() {
    let dirs = Dirs::new("append-sweep");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    let new = dirs.new_dir(&ada());
    let age = |name: &str, by: Duration| {
        let file = fs::OpenOptions::new()
            .write(true)
            .open(new.join(name))
            .unwrap();
        file.set_modified(SystemTime::now() - by).unwrap();
    };
    for name in ["~append.1.old.tmp", "~append.1.young.tmp", "~other.tmp"] {
        fs::write(new.join(name), "x").unwrap();
    }
    age("~append.1.old.tmp", Duration::from_secs(2 * 3600));
    age("~other.tmp", Duration::from_secs(2 * 3600));
    age("~append.1.young.tmp", Duration::from_secs(60));
    // A directory of that name is not a staged file.
    fs::create_dir(new.join("~append.1.dir.tmp")).unwrap();

    store
        .append(
            &ada(),
            &Folder::inbox(),
            Flags::NONE,
            &mut Cursor::new(b"x"),
            10,
        )
        .unwrap();
    assert!(!new.join("~append.1.old.tmp").exists());
    for kept in ["~append.1.young.tmp", "~other.tmp", "~append.1.dir.tmp"] {
        assert!(new.join(kept).exists(), "{kept}");
    }
    assert_eq!(ids(&store, &ada()).len(), 2);

    // Not on every write: a second sweep waits.
    fs::write(new.join("~append.2.old.tmp"), "x").unwrap();
    age("~append.2.old.tmp", Duration::from_secs(2 * 3600));
    let append = || {
        store
            .append(
                &ada(),
                &Folder::inbox(),
                Flags::NONE,
                &mut Cursor::new(b"x"),
                10,
            )
            .unwrap()
    };
    append();
    assert!(new.join("~append.2.old.tmp").exists());
    // And when the time comes, the young one has become old too, by the store's clock.
    probe::skew_clock(Duration::from_secs(2 * 3600));
    append();
    probe::skew_clock(Duration::ZERO);
    assert!(!new.join("~append.2.old.tmp").exists());
    assert!(!new.join("~append.1.young.tmp").exists());
    assert!(new.join("~other.tmp").exists());
    // A copy sweeps as well.
    fs::write(new.join("~append.3.old.tmp"), "x").unwrap();
    age("~append.3.old.tmp", Duration::from_secs(2 * 3600));
    probe::skew_clock(Duration::from_secs(4 * 3600));
    let source = ids(&store, &ada())[0];
    store.copy_to(&ada(), source, &Folder::inbox()).unwrap();
    probe::skew_clock(Duration::ZERO);
    assert!(!new.join("~append.3.old.tmp").exists());
}

/// However large a `max` the caller gives, no more than the store's own bound is kept.
#[test]
fn append_keeps_no_more_than_the_stores_own_bound() {
    let dirs = Dirs::new("append-cap");
    let store = dirs.open();
    assert_eq!(
        store
            .0
            .append_cap
            .load(std::sync::atomic::Ordering::Relaxed),
        crate::MAX_APPEND_BYTES as u64
    );
    assert_eq!(crate::MAX_APPEND_BYTES, 256 << 20);
    store
        .0
        .append_cap
        .store(100, std::sync::atomic::Ordering::Relaxed);
    let append = |len: usize| {
        store.append(
            &ada(),
            &Folder::inbox(),
            Flags::NONE,
            &mut Cursor::new(vec![b'x'; len]),
            usize::MAX,
        )
    };
    assert!(append(100).is_ok());
    assert_eq!(append(101), Err(StoreError::TooLarge));
    let mut endless = Counting {
        left: usize::MAX,
        asked: 0,
        fail_at: None,
    };
    assert_eq!(
        store.append(
            &ada(),
            &Folder::inbox(),
            Flags::NONE,
            &mut endless,
            usize::MAX
        ),
        Err(StoreError::TooLarge)
    );
    assert!(endless.asked <= 101, "{}", endless.asked);
    assert_eq!(dirs.names(&ada()).len(), 1, "{:?}", dirs.names(&ada()));
}

/// A copy is no longer than its original, so no more than that is read.
#[test]
fn a_copy_is_bounded_by_the_size_of_its_original() {
    let dirs = Dirs::new("copy-size");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    let source = ids(&store, &ada())[0];
    store.copy_to(&ada(), source, &Folder::inbox()).unwrap();
    assert_eq!(probe::last_stage_max(), "message 0\r\n".len() as u64);
}

/// A reader that is interrupted without end is an error, not a loop; one that says it gave more than it was
/// given room for is an error, not a panic or a longer file. Nothing is left, and the store works after.
#[test]
fn a_reader_that_misbehaves_is_an_error() {
    struct Interrupting(u32);
    impl Read for Interrupting {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            self.0 += 1;
            Err(io::ErrorKind::Interrupted.into())
        }
    }
    struct Liar;
    impl Read for Liar {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            Ok(buf.len() + 1)
        }
    }
    struct Now(u8);
    impl Read for Now {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0 += 1;
            match self.0 {
                1..=3 => Err(io::ErrorKind::Interrupted.into()),
                4 => {
                    buf[0] = b'y';
                    Ok(1)
                }
                _ => Ok(0),
            }
        }
    }
    let dirs = Dirs::new("append-reader");
    let store = dirs.open();
    let append =
        |data: &mut dyn Read| store.append(&ada(), &Folder::inbox(), Flags::NONE, data, 1000);
    let mut interrupting = Interrupting(0);
    assert_eq!(
        append(&mut interrupting),
        Err(StoreError::Io(io::ErrorKind::Interrupted))
    );
    assert!(
        interrupting.0 > 1 && interrupting.0 < 10_000,
        "{}",
        interrupting.0
    );
    assert_eq!(
        append(&mut Liar),
        Err(StoreError::Io(io::ErrorKind::InvalidData))
    );
    // An interruption now and then is not an error.
    let id = append(&mut Now(0)).unwrap();
    assert_eq!(read_all(&store, &ada(), id), b"y");
    assert_eq!(dirs.names(&ada()).len(), 1, "{:?}", dirs.names(&ada()));
}

/// What a crash leaves in `new` before the rename is a file no reader takes for a message. A write never
/// removes or writes through a name that exists: it may be another writer's live file.
#[test]
fn a_file_a_crash_left_aside_is_not_a_message_and_is_left_be() {
    let dirs = Dirs::new("append-stale");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    let stale = dirs
        .new_dir(&ada())
        .join(format!("~append.{}.0.tmp", std::process::id()));
    fs::write(&stale, "half a mess").unwrap();
    assert_eq!(ids(&store, &ada()).len(), 1);
    let id = store
        .append(
            &ada(),
            &Folder::inbox(),
            Flags::NONE,
            &mut Cursor::new(b"whole"),
            10,
        )
        .unwrap();
    assert_eq!(read_all(&store, &ada(), id), b"whole");
    assert_eq!(fs::read(&stale).unwrap(), b"half a mess");
}

/// The data is read with no lock held, so that a slow peer holds nobody else up; and while the state is
/// changed the lock is held.
#[test]
fn the_data_is_read_without_the_accounts_lock() {
    struct Probing<'a> {
        store: &'a DirMailStore,
        free: &'a std::cell::Cell<Option<bool>>,
        done: bool,
    }
    impl Read for Probing<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.done {
                return Ok(0);
            }
            self.done = true;
            let slot = self.store.0.slot(&ada());
            self.free.set(Some(slot.inner.try_lock().is_ok()));
            buf[0] = b'x';
            Ok(1)
        }
    }
    let dirs = Dirs::new("append-lock");
    let store = dirs.open();
    let free = std::cell::Cell::new(None);
    let mut reader = Probing {
        store: &store,
        free: &free,
        done: false,
    };
    store
        .append(&ada(), &Folder::inbox(), Flags::NONE, &mut reader, 10)
        .unwrap();
    assert_eq!(free.get(), Some(true), "the lock was held while reading");
}

#[test]
fn appends_from_many_threads_give_every_message_a_name_an_identifier_and_a_uid_of_its_own() {
    let dirs = Dirs::new("append-threads");
    let store = dirs.open();
    let mut handles = Vec::new();
    for t in 0..4_u8 {
        let store = store.clone();
        handles.push(thread::spawn(move || {
            (0..15_u8)
                .map(|n| {
                    store
                        .append(
                            &ada(),
                            &Folder::inbox(),
                            Flags::NONE,
                            &mut Cursor::new(vec![t + 1, n + 1]),
                            10,
                        )
                        .unwrap()
                })
                .collect::<Vec<_>>()
        }));
    }
    let mut all: Vec<MessageId> = handles
        .into_iter()
        .flat_map(|h| h.join().unwrap())
        .collect();
    all.sort_by_key(|id| id.sequence);
    all.dedup();
    assert_eq!(all.len(), 60);
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    let mut uids: Vec<_> = listing.messages.iter().map(|m| m.uid).collect();
    uids.dedup();
    assert_eq!(uids.len(), 60);
    assert_eq!(dirs.names(&ada()).len(), 60);
}

// ---- copy ---------------------------------------------------------------------------------------------------

#[test]
fn a_copy_has_the_flags_and_arrival_of_the_original_and_a_uid_and_identifier_of_its_own() {
    let dirs = Dirs::new("copy");
    dirs.deliver(&ada(), 2);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    let flags = Flags::SEEN | Flags::FLAGGED | Flags::DELETED;
    store
        .update_flags(&ada(), ids[1], flags, Flags::NONE)
        .unwrap();
    let source = store.list(&ada(), &Folder::inbox()).unwrap();

    let counts = probe::counts();
    let copy = store.copy_to(&ada(), ids[1], &work()).unwrap();
    let spent = probe::counts();
    assert_eq!(spent.state_saves - counts.state_saves, 1);
    assert_eq!(spent.state_reads, counts.state_reads);

    assert_ne!(copy, ids[1]);
    let there = store.list(&ada(), &work()).unwrap();
    assert_eq!(there.messages.len(), 1);
    let made = there.messages[0];
    assert_eq!((made.id, made.uid, made.flags), (copy, 1, flags));
    assert_eq!(made.size, source.messages[1].size);
    assert_eq!(made.arrived, source.messages[1].arrived);
    assert_eq!(
        read_all(&store, &ada(), copy),
        read_all(&store, &ada(), ids[1])
    );
    // The original is as it was, in the folder it was in.
    assert_eq!(store.list(&ada(), &Folder::inbox()).unwrap(), source);
    // A file of its own: the original can go and the copy stays, and flags are not shared.
    assert_eq!(dirs.names(&ada()).len(), 3);
    store.remove(&ada(), ids[1]).unwrap();
    assert_eq!(read_all(&store, &ada(), copy), b"message 1\r\n");
    store
        .update_flags(&ada(), copy, Flags::SEEN, Flags::DELETED)
        .unwrap();
    // After a restart.
    drop(store);
    let store = dirs.open();
    let there = store.list(&ada(), &work()).unwrap();
    assert_eq!(there.messages[0].flags, Flags::SEEN | Flags::FLAGGED);
    assert_eq!(there.uid_next, 2);
}

#[test]
fn a_copy_may_go_to_the_folder_it_is_in_or_the_inbox_and_never_repeats_a_uid() {
    let dirs = Dirs::new("copy-where");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    let id = ids(&store, &ada())[0];
    store.create_folder(&ada(), &work()).unwrap();
    let in_work = store.move_to(&ada(), id, &work()).unwrap();
    assert_eq!(in_work, 1);
    let twice = [
        store.copy_to(&ada(), id, &work()).unwrap(),
        store.copy_to(&ada(), id, &work()).unwrap(),
    ];
    store.remove(&ada(), twice[1]).unwrap();
    let again = store.copy_to(&ada(), id, &work()).unwrap();
    let uids: Vec<_> = store
        .list(&ada(), &work())
        .unwrap()
        .messages
        .iter()
        .map(|m| m.uid)
        .collect();
    assert_eq!(uids, [1, 2, 4]);
    // Into the inbox while another session holds the maildrop: new mail, which is allowed.
    let lock = store.lock_maildrop(&ada()).unwrap();
    let home = store.copy_to(&ada(), again, &Folder::inbox()).unwrap();
    drop(lock);
    assert_eq!(ids_in(&store, &Folder::inbox()), [home]);
}

fn ids_in(store: &DirMailStore, folder: &Folder) -> Vec<MessageId> {
    let listing = store.list(&ada(), folder).unwrap();
    listing.messages.iter().map(|m| m.id).collect()
}

#[test]
fn copying_what_is_not_there_is_refused_and_leaves_nothing() {
    let dirs = Dirs::new("copy-refuse");
    dirs.deliver(&ada(), 2);
    let limits = crate::Limits {
        max_messages: 2,
        max_folders: 10,
    };
    let store =
        DirMailStore::with_limits(dirs.base.join("mail"), dirs.base.join("state"), limits).unwrap();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    let unknown = MessageId {
        epoch: 1,
        sequence: 99,
    };
    assert_eq!(
        store.copy_to(&ada(), unknown, &work()),
        Err(StoreError::NoSuchMessage)
    );
    assert_eq!(
        store.copy_to(&ada(), ids[0], &folder("Nowhere")),
        Err(StoreError::NoSuchFolder)
    );
    // At the limit.
    assert_eq!(
        store.copy_to(&ada(), ids[0], &work()),
        Err(StoreError::TooManyMessages)
    );
    // The file went from under the state: the message is gone, and no copy of nothing is made.
    fs::remove_file(dirs.new_dir(&ada()).join("000000001000.000000000.7.0")).unwrap();
    assert_eq!(
        store.copy_to(&ada(), ids[0], &work()),
        Err(StoreError::NoSuchMessage)
    );
    // Another account's identifier means nothing here.
    let bob = Account::new("bob", "example.org").unwrap();
    assert_eq!(
        store.copy_to(&bob, ids[1], &Folder::inbox()),
        Err(StoreError::NoSuchMessage)
    );
    assert_eq!(dirs.names(&ada()).len(), 1);
    assert_eq!(store.list(&ada(), &work()).unwrap().uid_next, 1);
}

#[test]
fn a_copy_that_fails_early_leaves_no_trace_and_one_that_fails_late_burns_only_its_uid() {
    let dirs = Dirs::new("copy-crash");
    dirs.deliver(&ada(), 1);
    let store = dirs.open();
    let id = ids(&store, &ada())[0];
    store.create_folder(&ada(), &work()).unwrap();
    let names = dirs.names(&ada());

    probe::fail_saves(true);
    let early = store.copy_to(&ada(), id, &work());
    probe::fail_saves(false);
    assert!(early.is_err());
    assert_eq!(dirs.names(&ada()), names);
    assert_eq!(store.list(&ada(), &work()).unwrap().uid_next, 1);

    probe::fail_renames(true);
    let late = store.copy_to(&ada(), id, &work());
    probe::fail_renames(false);
    assert!(late.is_err());
    assert_eq!(dirs.names(&ada()), names, "a partial or a stray file");
    drop(store);

    let store = dirs.open();
    let listing = store.list(&ada(), &work()).unwrap();
    assert_eq!(listing.messages.len(), 0);
    assert_eq!(listing.uid_next, 2, "the UID was given back, or not kept");
    let copy = store.copy_to(&ada(), id, &work()).unwrap();
    let listing = store.list(&ada(), &work()).unwrap();
    assert_eq!((listing.messages[0].id, listing.messages[0].uid), (copy, 2));
    assert_eq!(read_all(&store, &ada(), copy), b"message 0\r\n");
}

/// Making room drops the records of messages that have gone, which moves the ones after them: the message to
/// copy is looked for after that.
#[test]
fn a_copy_at_the_limit_copies_the_message_asked_for_when_an_earlier_one_has_gone() {
    let dirs = Dirs::new("copy-shift");
    dirs.deliver(&ada(), 3);
    let limits = crate::Limits {
        max_messages: 3,
        max_folders: 10,
    };
    let store =
        DirMailStore::with_limits(dirs.base.join("mail"), dirs.base.join("state"), limits).unwrap();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    fs::remove_file(dirs.new_dir(&ada()).join("000000001000.000000000.7.0")).unwrap();
    let copy = store.copy_to(&ada(), ids[2], &work()).unwrap();
    assert_eq!(read_all(&store, &ada(), copy), b"message 2\r\n");
    assert_eq!(ids_in(&store, &work()), [copy]);
}

// ---- expunge ------------------------------------------------------------------------------------------------

fn mark_deleted(store: &DirMailStore, ids: &[MessageId]) {
    for &id in ids {
        store
            .update_flags(&ada(), id, Flags::DELETED, Flags::NONE)
            .unwrap();
    }
}

#[test]
fn expunging_removes_exactly_the_deleted_in_one_save_and_one_directory_sync() {
    let dirs = Dirs::new("expunge");
    dirs.deliver(&ada(), 8);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    // A flag that is not \Deleted does not make a message go.
    store
        .update_flags(&ada(), ids[3], Flags::SEEN | Flags::FLAGGED, Flags::NONE)
        .unwrap();
    mark_deleted(&store, &[ids[5], ids[1], ids[6]]);

    let counts = probe::counts();
    let removed = store.expunge(&ada(), &Folder::inbox(), None).unwrap();
    let spent = probe::counts();
    assert_eq!(removed, [ids[1], ids[5], ids[6]], "in order of UID");
    assert_eq!(spent.state_saves - counts.state_saves, 1);
    assert_eq!(spent.state_reads, counts.state_reads);
    assert!(
        spent.syncs - counts.syncs <= 4,
        "{spent:?} after {counts:?}"
    );

    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    let left: Vec<_> = listing.messages.iter().map(|m| m.uid).collect();
    assert_eq!(left, [1, 3, 4, 5, 8]);
    assert_eq!(listing.uid_next, 9, "a UID was given back");
    assert_eq!(dirs.names(&ada()).len(), 5);
    // Nothing to do is nothing saved and nothing made durable.
    let counts = probe::counts();
    assert_eq!(store.expunge(&ada(), &Folder::inbox(), None), Ok(vec![]));
    assert_eq!(probe::counts().state_saves, counts.state_saves);
    assert_eq!(probe::counts().syncs, counts.syncs);
    // After a restart the same.
    drop(store);
    let store = dirs.open();
    assert_eq!(
        store.list(&ada(), &Folder::inbox()).unwrap().messages.len(),
        5
    );
}

#[test]
fn expunging_the_named_ones_leaves_the_other_deleted_and_ignores_what_does_not_fit() {
    let dirs = Dirs::new("expunge-only");
    dirs.deliver(&ada(), 6);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    store.move_to(&ada(), ids[5], &work()).unwrap();
    mark_deleted(&store, &[ids[0], ids[1], ids[2], ids[5]]);
    let unknown = MessageId {
        epoch: 1,
        sequence: 99,
    };
    // ids[3] is not deleted, ids[5] is in another folder, ids[1] is named twice, and one is unknown.
    let named = [ids[2], ids[3], ids[5], ids[1], ids[1], unknown];
    let removed = store
        .expunge(&ada(), &Folder::inbox(), Some(&named))
        .unwrap();
    assert_eq!(removed, [ids[1], ids[2]]);
    let left = ids_in(&store, &Folder::inbox());
    assert_eq!(left, [ids[0], ids[3], ids[4]]);
    // The one in the other folder is still deleted and still there; the empty list names nothing.
    assert_eq!(ids_in(&store, &work()), [ids[5]]);
    assert_eq!(
        store.expunge(&ada(), &Folder::inbox(), Some(&[])),
        Ok(vec![])
    );
    assert_eq!(
        store.expunge(&ada(), &folder("Nowhere"), None),
        Err(StoreError::NoSuchFolder)
    );
    // A folder of its own: its deleted go, the inbox's do not.
    let removed = store.expunge(&ada(), &work(), None).unwrap();
    assert_eq!(removed, [ids[5]]);
    assert_eq!(ids_in(&store, &Folder::inbox()), [ids[0], ids[3], ids[4]]);
    let flags = store
        .update_flags(&ada(), ids[0], Flags::NONE, Flags::NONE)
        .unwrap();
    assert_eq!(flags, Flags::DELETED);
}

#[test]
fn the_holder_of_the_maildrop_expunges_and_others_are_kept_out_of_the_inbox() {
    let dirs = Dirs::new("expunge-lock");
    dirs.deliver(&ada(), 4);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    store.move_to(&ada(), ids[3], &work()).unwrap();
    mark_deleted(&store, &ids);

    let mut lock = store.lock_maildrop(&ada()).unwrap();
    assert_eq!(
        store.expunge(&ada(), &Folder::inbox(), None),
        Err(StoreError::Locked)
    );
    // Not the maildrop's business: another folder.
    assert_eq!(store.expunge(&ada(), &work(), None), Ok(vec![ids[3]]));
    let before = probe::counts();
    let removed = lock.expunge(&Folder::inbox(), Some(&ids[..2])).unwrap();
    assert_eq!(removed, [ids[0], ids[1]]);
    assert_eq!(probe::counts().state_saves - before.state_saves, 1);
    // The holder may name another folder of the account too.
    store.move_to(&ada(), ids[2], &work()).unwrap_err();
    assert_eq!(lock.expunge(&work(), None), Ok(vec![]));
    assert_eq!(lock.expunge(&Folder::inbox(), None), Ok(vec![ids[2]]));
    assert_eq!(
        lock.expunge(&folder("Nowhere"), None),
        Err(StoreError::NoSuchFolder)
    );
    drop(lock);
    assert_eq!(store.expunge(&ada(), &Folder::inbox(), None), Ok(vec![]));
}

/// A crash after the files are gone and before the state is saved: records of files that are not there, which
/// the next scan drops, and no UID given twice.
#[test]
fn an_expunge_that_cannot_save_leaves_what_a_scan_cleans_and_reuses_no_uid() {
    let dirs = Dirs::new("expunge-crash");
    dirs.deliver(&ada(), 5);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    mark_deleted(&store, &[ids[0], ids[2]]);
    probe::fail_saves(true);
    let failed = store.expunge(&ada(), &Folder::inbox(), None);
    probe::fail_saves(false);
    assert!(failed.is_err());
    drop(store);

    let store = dirs.open();
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    let uids: Vec<_> = listing.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [2, 4, 5]);
    assert_eq!(listing.uid_next, 6);
    // Arrivals go on from there.
    fs::write(
        dirs.new_dir(&ada()).join("000000009999.000000000.7.0"),
        "late",
    )
    .unwrap();
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(listing.messages.last().unwrap().uid, 6);
}

/// What the account's lock is for: the flags are read in the same step that removes. While the messages are
/// chosen and not yet removed nobody else may change a flag, so the account's lock is held then.
#[test]
fn the_account_is_locked_between_choosing_the_deleted_and_removing_them() {
    let dirs = Dirs::new("expunge-window");
    // A local part of its own: the hook is found by it.
    let account = Account::new("windowed", "example.org").unwrap();
    dirs.deliver(&account, 2);
    let store = dirs.open();
    let id = ids(&store, &account)[0];
    store
        .update_flags(&account, id, Flags::DELETED, Flags::NONE)
        .unwrap();

    let free = Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let (store, free, account) = (store.clone(), Arc::clone(&free), account.clone());
        probe::on_expunge_window(account.clone().local(), move || {
            let slot = store.0.slot(&account);
            free.lock().unwrap().push(slot.inner.try_lock().is_ok());
        });
    }
    assert_eq!(
        store.expunge(&account, &Folder::inbox(), None),
        Ok(vec![id])
    );
    assert_eq!(*free.lock().unwrap(), [false], "the window was open");
}

/// A session that clears `\Deleted` while another expunges: whichever comes first, the store never removes
/// a message after saying that it is no longer deleted.
///
/// The window of the expunge is where the second session's change is tried. If the account were not locked
/// there, the change would be told it was made and the message would then go.
#[test]
fn a_flag_cleared_while_an_expunge_runs_never_loses_the_message() {
    for (batch, local) in [(false, "racesingle"), (true, "racebatch")] {
        let dirs = Dirs::new(local);
        let account = Account::new(local, "example.org").unwrap();
        dirs.deliver(&account, 3);
        let store = dirs.open();
        let ids = ids(&store, &account);
        for &id in &ids {
            store
                .update_flags(&account, id, Flags::DELETED, Flags::NONE)
                .unwrap();
        }

        // Session B, started in the window: it clears \Deleted on the middle message. If the account is free
        // in the window it is done there and then; if it is locked, B waits, and is done after.
        let outcome = Arc::new(std::sync::Mutex::new(None));
        let waiting = Arc::new(std::sync::Mutex::new(None));
        {
            let (store, outcome, waiting) =
                (store.clone(), Arc::clone(&outcome), Arc::clone(&waiting));
            let (target, account) = (ids[1], account.clone());
            probe::on_expunge_window(local, move || {
                let b = {
                    let (store, account) = (store.clone(), account.clone());
                    thread::spawn(move || {
                        if batch {
                            store
                                .update_flags_many(
                                    &account,
                                    &[(target, Flags::NONE, Flags::DELETED)],
                                )
                                .unwrap()
                                .remove(0)
                        } else {
                            store.update_flags(&account, target, Flags::NONE, Flags::DELETED)
                        }
                    })
                };
                if store.0.slot(&account).inner.try_lock().is_ok() {
                    // Not locked: B can finish now.
                    *outcome.lock().unwrap() = Some(b.join().unwrap());
                } else {
                    *waiting.lock().unwrap() = Some(b);
                }
            });
        }
        let removed = store.expunge(&account, &Folder::inbox(), None).unwrap();
        let late = waiting.lock().unwrap().take();
        if let Some(b) = late {
            *outcome.lock().unwrap() = Some(b.join().unwrap());
        }
        let outcome = outcome.lock().unwrap().take().unwrap();
        let there = store
            .list(&account, &Folder::inbox())
            .unwrap()
            .messages
            .iter()
            .any(|m| m.id == ids[1]);
        match outcome {
            // B was told the flag is cleared: the message is there, and was not removed.
            Ok(flags) => {
                assert_eq!(flags, Flags::NONE);
                assert!(there, "batch={batch}: told it is not deleted, and it went");
                assert!(!removed.contains(&ids[1]));
            }
            // B came after: the message had gone, and B was told so.
            Err(e) => {
                assert_eq!(e, StoreError::NoSuchMessage);
                assert!(!there);
                assert!(removed.contains(&ids[1]));
            }
        }
    }
}

/// And when the flag was cleared before the expunge looked, the message stays.
#[test]
fn a_message_whose_deleted_flag_was_cleared_before_the_expunge_stays() {
    let dirs = Dirs::new("expunge-before");
    dirs.deliver(&ada(), 2);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    mark_deleted(&store, &ids);
    store
        .update_flags(&ada(), ids[0], Flags::NONE, Flags::DELETED)
        .unwrap();
    assert_eq!(
        store.expunge(&ada(), &Folder::inbox(), Some(&ids)),
        Ok(vec![ids[1]])
    );
    assert_eq!(ids_in(&store, &Folder::inbox()), [ids[0]]);
}

#[test]
fn the_removed_are_listed_in_order_of_uid_whatever_order_the_state_keeps() {
    let dirs = Dirs::new("expunge-order");
    dirs.deliver(&ada(), 3);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    // UIDs in the folder follow the moves, not the order of arrival.
    for &id in &[ids[2], ids[0], ids[1]] {
        store.move_to(&ada(), id, &work()).unwrap();
    }
    mark_deleted(&store, &ids);
    assert_eq!(
        store.expunge(&ada(), &work(), None),
        Ok(vec![ids[2], ids[0], ids[1]])
    );
}

// ---- folders other than the inbox ---------------------------------------------------------------------------

/// The costs the inbox has are the costs of every folder: a batch of flags is one save, a move is one save, and
/// looking at a folder saves nothing.
#[test]
fn operations_in_another_folder_cost_what_they_cost_in_the_inbox() {
    let dirs = Dirs::new("folder-costs");
    dirs.deliver(&ada(), 20);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    let before = probe::counts();
    for &id in &ids {
        store.move_to(&ada(), id, &work()).unwrap();
    }
    assert_eq!(probe::counts().state_saves - before.state_saves, 20);

    let before = probe::counts();
    let changes: Vec<_> = ids
        .iter()
        .map(|&id| (id, Flags::SEEN, Flags::NONE))
        .collect();
    let answers = store.update_flags_many(&ada(), &changes).unwrap();
    assert!(answers.iter().all(Result::is_ok));
    let spent = probe::counts();
    assert_eq!(spent.state_saves - before.state_saves, 1);
    assert_eq!(spent.state_reads, before.state_reads);
    assert!(
        spent.syncs - before.syncs <= 4,
        "{spent:?} after {before:?}"
    );

    let before = probe::counts();
    let listing = store.list(&ada(), &work()).unwrap();
    for message in &listing.messages {
        assert_eq!(message.flags, Flags::SEEN);
        store.open(&ada(), message.id).unwrap();
    }
    let spent = probe::counts();
    assert_eq!(spent.state_saves, before.state_saves);
    assert_eq!(spent.syncs, before.syncs);
    assert_eq!(listing.messages.len(), 20);
    // A change that changes nothing saves nothing, here as in the inbox.
    store.update_flags_many(&ada(), &changes).unwrap();
    assert_eq!(probe::counts().state_saves, spent.state_saves);
}

/// A move that cannot be saved moves nothing, and what is listed after is what the file holds.
#[test]
fn a_move_that_cannot_be_saved_moves_nothing_and_burns_no_uid() {
    let dirs = Dirs::new("move-fail");
    dirs.deliver(&ada(), 2);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    store.create_folder(&ada(), &work()).unwrap();
    probe::fail_saves(true);
    let failed = store.move_to(&ada(), ids[0], &work());
    probe::fail_saves(false);
    assert!(failed.is_err());
    assert_eq!(store.list(&ada(), &work()).unwrap().messages.len(), 0);
    assert_eq!(store.move_to(&ada(), ids[1], &work()), Ok(1));
    assert_eq!(
        store.list(&ada(), &Folder::inbox()).unwrap().messages.len(),
        1
    );
}
