//! What the store does on disk, counted: how often state is read, saved and made durable, and which locks are
//! held while it is. Counts are per thread (see `probe`), so no test waits on wall time.

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::probe;
use super::{DirMailStore, Slot};
use crate::{Account, Flags, Folder, MailStore, Maildrop, MessageId, StoreError};

struct Dirs {
    base: PathBuf,
}

impl Dirs {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "mxkit-host-unit-{tag}-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        let base = PathBuf::from(base.to_string_lossy().replace(['(', ')'], ""));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("mail")).unwrap();
        Self { base }
    }

    fn open(&self) -> DirMailStore {
        DirMailStore::open(self.base.join("mail"), self.base.join("state")).unwrap()
    }

    /// Deliver `count` messages to the account, the first at second 1000.
    fn deliver(&self, account: &Account, count: u64) {
        let new = self
            .base
            .join("mail")
            .join(account.domain())
            .join(account.local())
            .join("new");
        fs::create_dir_all(&new).unwrap();
        for n in 0..count {
            let name = format!("{:012}.000000000.7.0", 1000 + n);
            fs::write(new.join(name), format!("message {n}\r\n")).unwrap();
        }
    }
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn ada() -> Account {
    Account::new("ada", "example.org").unwrap()
}

fn ids(store: &DirMailStore, account: &Account) -> Vec<MessageId> {
    let listing = store.list(account, &Folder::inbox()).unwrap();
    listing.messages.iter().map(|m| m.id).collect()
}

#[test]
fn a_held_maildrop_reads_state_and_lists_the_directories_once() {
    let dirs = Dirs::new("cache");
    dirs.deliver(&ada(), 20);
    // Its state exists, and a store that has not read it is the one that does.
    let first = dirs.open();
    first.folders(&ada()).unwrap();
    drop(first);
    let store = dirs.open();
    let _lock = store.lock_maildrop(&ada()).unwrap();
    let before = probe::counts();
    let ids = ids(&store, &ada());
    let after_list = probe::counts();
    assert_eq!(after_list.state_reads, before.state_reads + 1);

    for id in &ids {
        store.open(&ada(), *id).unwrap();
        store.open(&ada(), *id).unwrap();
    }
    store
        .update_flags(&ada(), ids[0], Flags::SEEN, Flags::NONE)
        .unwrap();
    store.folders(&ada()).unwrap();
    let now = probe::counts();
    assert_eq!(
        now.state_reads, after_list.state_reads,
        "state was read again"
    );
    // The flag change is the one save, and the directory names were checked by the listing, once.
    assert_eq!(now.state_saves, after_list.state_saves + 1);
    assert_eq!(now.listings, after_list.listings);

    // Listing again scans the delivery store, and does not read what the file still says it holds.
    store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(probe::counts().state_reads, after_list.state_reads);
}

/// Without a held maildrop the state of an account is kept too, for a burst of calls, but the directories of
/// the delivery store, which another program writes, are looked at each time.
#[test]
fn without_a_held_maildrop_a_burst_of_calls_reads_state_once() {
    let dirs = Dirs::new("nocache");
    dirs.deliver(&ada(), 3);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    let before = probe::counts();
    for _ in 0..4 {
        for id in &ids {
            store.open(&ada(), *id).unwrap();
        }
    }
    let spent = probe::counts();
    assert_eq!(spent.state_reads, before.state_reads, "read again");
    assert_eq!(spent.state_checks - before.state_checks, 12);
    assert_eq!(spent.state_saves, before.state_saves);
    assert_eq!(spent.listings, before.listings + 36);
}

/// What is kept is only what the file still says: a change made to the file by another writer is seen, by
/// whichever of the file's marks it moves.
#[test]
fn a_change_made_behind_the_kept_state_is_read() {
    let dirs = Dirs::new("behind");
    dirs.deliver(&ada(), 3);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    let file = dirs.base.join("state/example.org/ada/state");
    let edit = |generation_up: bool, flags: &str| {
        let text = fs::read_to_string(&file).unwrap();
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        if generation_up {
            let mut head: Vec<String> = lines[1].split(' ').map(str::to_owned).collect();
            let generation: u64 = head[3].parse().unwrap();
            head[3] = (generation + 1).to_string();
            lines[1] = head.join(" ");
        }
        let at = lines.iter().position(|l| l.starts_with("m ")).unwrap();
        let mut fields: Vec<String> = lines[at].split(' ').map(str::to_owned).collect();
        fields[4] = flags.to_owned();
        lines[at] = fields.join(" ");
        fs::write(&file, lines.join("\n") + "\n").unwrap();
    };
    let first_flags =
        |store: &DirMailStore| store.list(&ada(), &Folder::inbox()).unwrap().messages[0].flags;
    assert_eq!(first_flags(&store), Flags::NONE);
    let reads = probe::counts().state_reads;
    // Nothing changed: not read.
    assert_eq!(first_flags(&store), Flags::NONE);
    assert_eq!(probe::counts().state_reads, reads);

    // Same length, a generation more (another writer of this format).
    edit(true, &Flags::SEEN.bits().to_string());
    assert_eq!(first_flags(&store), Flags::SEEN);
    assert_eq!(probe::counts().state_reads, reads + 1);

    // The generation as it was, and a longer file: the length moves.
    edit(false, &Flags::ALL.bits().to_string());
    open_flag_check(&store, ids[0]);
    assert_eq!(first_flags(&store), Flags::ALL);
    assert_eq!(probe::counts().state_reads, reads + 2);

    // And what this store saves is what it keeps: no read after its own change.
    store
        .update_flags(&ada(), ids[1], Flags::SEEN, Flags::NONE)
        .unwrap();
    assert_eq!(first_flags(&store), Flags::ALL);
    assert_eq!(probe::counts().state_reads, reads + 2);
}

fn open_flag_check(store: &DirMailStore, id: MessageId) {
    store.open(&ada(), id).unwrap();
}

#[test]
fn a_state_file_taken_away_or_replaced_is_not_served_from_memory() {
    let dirs = Dirs::new("replaced");
    dirs.deliver(&ada(), 2);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    let file = dirs.base.join("state/example.org/ada/state");
    fs::write(&file, "not a state\n").unwrap();
    assert_eq!(
        store.open(&ada(), ids[0]).err(),
        Some(StoreError::CorruptState)
    );
    fs::remove_file(&file).unwrap();
    // A state made anew has an epoch of its own: the old identifiers mean nothing in it.
    assert_eq!(
        store.open(&ada(), ids[0]).err(),
        Some(StoreError::NoSuchMessage)
    );
}

#[test]
fn only_a_few_accounts_keep_state_without_a_held_maildrop() {
    let dirs = Dirs::new("budget");
    let store = dirs.open();
    let accounts: Vec<Account> = (0..20)
        .map(|n| Account::new(&format!("budget{n}"), "example.org").unwrap())
        .collect();
    for account in &accounts {
        store.folders(account).unwrap();
    }
    let kept = || {
        let table = store.0.accounts.lock().unwrap();
        table
            .slots
            .values()
            .filter(|slot| slot.lock().state.is_some())
            .count()
    };
    assert_eq!(kept(), super::IDLE_KEPT);
    assert_eq!(
        store.0.idle_kept.load(std::sync::atomic::Ordering::SeqCst),
        super::IDLE_KEPT
    );
    // A held maildrop is not one of them, and gives up what it had.
    let lock = store.lock_maildrop(&accounts[19]).unwrap();
    store.folders(&accounts[19]).unwrap();
    assert!(kept() >= super::IDLE_KEPT);
    let reads = probe::counts().state_reads;
    store.folders(&accounts[19]).unwrap();
    assert_eq!(probe::counts().state_reads, reads);
    drop(lock);
    // A place that was given back is taken again.
    for _ in 0..2 {
        for account in &accounts {
            store.folders(account).unwrap();
        }
    }
    assert!(kept() <= super::IDLE_KEPT + 1);
    drop(store);
}

/// A batch asks for the state once and saves it once, whatever its size; one at a time saves for each.
#[test]
fn updating_many_flags_reads_and_saves_state_once() {
    let dirs = Dirs::new("flags-many");
    dirs.deliver(&ada(), 60);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    let unknown = MessageId {
        epoch: 1,
        sequence: 999,
    };
    let mut changes: Vec<_> = ids
        .iter()
        .map(|&id| (id, Flags::SEEN, Flags::NONE))
        .collect();
    changes.insert(5, (unknown, Flags::SEEN, Flags::NONE));
    // Named twice: the second sees the first.
    changes.push((ids[0], Flags::DELETED, Flags::SEEN));
    let before = probe::counts();
    let answers = store.update_flags_many(&ada(), &changes).unwrap();
    let spent = probe::counts();
    assert_eq!(spent.state_saves - before.state_saves, 1);
    assert_eq!(spent.state_reads, before.state_reads);
    assert!(
        spent.syncs - before.syncs <= 4,
        "{spent:?} after {before:?}"
    );
    assert_eq!(answers.len(), changes.len());
    assert_eq!(answers[5], Err(StoreError::NoSuchMessage));
    assert_eq!(answers[0], Ok(Flags::SEEN));
    assert_eq!(answers[61], Ok(Flags::DELETED));
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(listing.messages[0].flags, Flags::DELETED);
    assert!(listing.messages[1..].iter().all(|m| m.flags == Flags::SEEN));
    // Nothing to change is nothing to save.
    let before = probe::counts();
    store.update_flags_many(&ada(), &changes[1..4]).unwrap();
    assert_eq!(probe::counts().state_saves, before.state_saves);
    assert_eq!(store.update_flags_many(&ada(), &[]).unwrap(), []);

    // The control: one at a time is a save each.
    let before = probe::counts();
    for &id in &ids[..10] {
        store
            .update_flags(&ada(), id, Flags::FLAGGED, Flags::NONE)
            .unwrap();
    }
    assert_eq!(probe::counts().state_saves - before.state_saves, 10);
}

/// A save that fails fails the whole batch, and what was changed in memory is not served afterwards.
#[test]
fn a_batch_that_cannot_be_saved_changes_nothing() {
    let dirs = Dirs::new("flags-fail");
    dirs.deliver(&ada(), 3);
    let store = dirs.open();
    let ids = ids(&store, &ada());
    let changes: Vec<_> = ids
        .iter()
        .map(|&id| (id, Flags::SEEN, Flags::NONE))
        .collect();
    probe::fail_saves(true);
    let failed = store.update_flags_many(&ada(), &changes);
    probe::fail_saves(false);
    assert!(failed.is_err());
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    assert!(listing.messages.iter().all(|m| m.flags == Flags::NONE));
}

/// The default of the trait is the one-at-a-time answer.
#[test]
fn the_default_update_flags_many_calls_update_flags_for_each() {
    use std::sync::Mutex;
    struct Recording(Mutex<Vec<(u64, Flags, Flags)>>);
    impl MailStore for Recording {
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
        fn open(
            &self,
            _: &Account,
            _: MessageId,
        ) -> Result<Box<dyn std::io::Read + Send>, StoreError> {
            Err(StoreError::Locked)
        }
        fn update_flags(
            &self,
            _: &Account,
            id: MessageId,
            add: Flags,
            remove: Flags,
        ) -> Result<Flags, StoreError> {
            self.0.lock().unwrap().push((id.sequence, add, remove));
            if id.sequence == 2 {
                Err(StoreError::NoSuchMessage)
            } else {
                Ok(add)
            }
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
    let id = |sequence| MessageId { epoch: 1, sequence };
    let store = Recording(Mutex::new(Vec::new()));
    let answers = store
        .update_flags_many(
            &ada(),
            &[
                (id(1), Flags::SEEN, Flags::NONE),
                (id(2), Flags::SEEN, Flags::NONE),
                (id(1), Flags::FLAGGED, Flags::SEEN),
            ],
        )
        .unwrap();
    assert_eq!(
        answers,
        [
            Ok(Flags::SEEN),
            Err(StoreError::NoSuchMessage),
            Ok(Flags::FLAGGED)
        ]
    );
    assert_eq!(store.0.lock().unwrap().len(), 3);
}

#[test]
fn the_kept_state_follows_its_own_changes_and_a_new_listing_sees_new_mail() {
    let dirs = Dirs::new("follow");
    dirs.deliver(&ada(), 4);
    let store = dirs.open();
    let mut lock = store.lock_maildrop(&ada()).unwrap();
    let ids = ids(&store, &ada());
    store
        .update_flags(&ada(), ids[1], Flags::SEEN, Flags::NONE)
        .unwrap();
    lock.remove(ids[0]).unwrap();
    let reads = probe::counts().state_reads;
    assert!(matches!(
        store.open(&ada(), ids[0]),
        Err(StoreError::NoSuchMessage)
    ));
    // Removed from the kept state, not only from the disk.
    assert_eq!(probe::counts().state_reads, reads);

    let new = dirs.base.join("mail/example.org/ada/new");
    fs::write(new.join("000000002000.000000000.7.0"), "late\r\n").unwrap();
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(listing.messages.len(), 4);
    assert_eq!(listing.messages[0].flags, Flags::SEEN);
    assert_eq!(listing.messages[3].uid, 5);
    // What was kept is what a fresh reader of the file would see.
    drop(lock);
    let again = store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(again, listing);
}

#[test]
fn an_error_drops_what_was_kept() {
    let dirs = Dirs::new("error");
    dirs.deliver(&ada(), 2);
    let store = dirs.open();
    let _lock = store.lock_maildrop(&ada()).unwrap();
    let ids = ids(&store, &ada());
    probe::fail_saves(true);
    let failed = store.update_flags(&ada(), ids[0], Flags::SEEN, Flags::NONE);
    probe::fail_saves(false);
    assert!(failed.is_err());
    let reads = probe::counts().state_reads;
    // The flag changed in memory only; what is shown now is what the disk has.
    store.open(&ada(), ids[0]).unwrap();
    assert_eq!(probe::counts().state_reads, reads + 1);
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(listing.messages[0].flags, Flags::NONE);
}

/// With one mutex over the whole store, the second thread would wait for the first until the test gave up.
#[test]
fn an_account_whose_state_is_being_read_does_not_hold_up_another() {
    let dirs = Dirs::new("scope");
    let slow = Account::new("slow-reader", "example.org").unwrap();
    let quick = Account::new("quick-reader", "example.org").unwrap();
    // Their state files exist, and a store that has not read them is where the gate is.
    let first = dirs.open();
    first.folders(&slow).unwrap();
    first.folders(&quick).unwrap();
    drop(first);
    let store = dirs.open();
    let gate = probe::gate_reads_of("slow-reader");

    let blocked = {
        let (store, slow) = (store.clone(), slow.clone());
        thread::spawn(move || store.folders(&slow))
    };
    gate.wait_entered();

    let (sender, receiver) = mpsc::channel();
    let other = {
        let store = store.clone();
        thread::spawn(move || {
            let listed = store.list(&quick, &Folder::inbox());
            let locked = store.lock_maildrop(&quick).map(drop);
            let _ = sender.send((listed.is_ok(), locked.is_ok()));
        })
    };
    // Only a failure waits this long.
    let outcome = receiver.recv_timeout(Duration::from_secs(20));
    gate.release();
    assert_eq!(
        outcome,
        Ok((true, true)),
        "another account waited for the first"
    );
    other.join().unwrap();
    assert!(blocked.join().unwrap().is_ok());
}

#[test]
fn operations_on_one_account_follow_one_another() {
    let dirs = Dirs::new("serial");
    let account = Account::new("serial-reader", "example.org").unwrap();
    let first = dirs.open();
    first.folders(&account).unwrap();
    drop(first);
    let store = dirs.open();
    let gate = probe::gate_reads_of("serial-reader");
    let first = {
        let (store, account) = (store.clone(), account.clone());
        thread::spawn(move || store.folders(&account))
    };
    gate.wait_entered();
    // The maildrop of the account cannot be taken while its state is read: it waits, and then gets it.
    let second = {
        let (store, account) = (store.clone(), account.clone());
        thread::spawn(move || store.lock_maildrop(&account).map(drop))
    };
    thread::sleep(Duration::from_millis(50));
    assert!(!second.is_finished());
    gate.release();
    assert!(first.join().unwrap().is_ok());
    assert!(second.join().unwrap().is_ok());
}

#[test]
fn removing_many_saves_state_once_and_makes_the_deletions_durable_once() {
    let dirs = Dirs::new("batch");
    dirs.deliver(&ada(), 50);
    let store = dirs.open();
    let mut lock = store.lock_maildrop(&ada()).unwrap();
    let ids = ids(&store, &ada());
    let before = probe::counts();
    lock.remove_many(&ids).unwrap();
    let spent = probe::counts();
    assert_eq!(spent.state_saves - before.state_saves, 1);
    assert_eq!(spent.state_reads, before.state_reads);
    // The mailbox directory once, then the state file (and its directory, or the flush after a rename).
    assert!(
        spent.syncs - before.syncs <= 4,
        "{spent:?} after {before:?}"
    );

    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(listing.messages.len(), 0);
    assert_eq!(listing.uid_next, 51);
    let new = dirs.base.join("mail/example.org/ada/new");
    assert_eq!(fs::read_dir(new).unwrap().count(), 0);
}

/// The control: one at a time costs a save and the syncs for each message.
#[test]
fn removing_one_by_one_costs_a_save_each() {
    let dirs = Dirs::new("single");
    dirs.deliver(&ada(), 10);
    let store = dirs.open();
    let mut lock = store.lock_maildrop(&ada()).unwrap();
    let ids = ids(&store, &ada());
    let before = probe::counts();
    for id in ids {
        lock.remove(id).unwrap();
    }
    assert_eq!(probe::counts().state_saves - before.state_saves, 10);
}

#[test]
fn removing_many_tries_every_identifier_and_reports_the_first_failure() {
    let dirs = Dirs::new("partial");
    dirs.deliver(&ada(), 5);
    let store = dirs.open();
    let mut lock = store.lock_maildrop(&ada()).unwrap();
    let ids = ids(&store, &ada());
    let unknown = MessageId {
        epoch: 1,
        sequence: 99,
    };
    let result = lock.remove_many(&[ids[0], unknown, ids[2], ids[0], ids[4]]);
    assert_eq!(result, Err(StoreError::NoSuchMessage));
    let left: Vec<_> = store
        .list(&ada(), &Folder::inbox())
        .unwrap()
        .messages
        .iter()
        .map(|m| m.uid)
        .collect();
    assert_eq!(left, [2, 4]);
    assert_eq!(lock.remove_many(&[]), Ok(()));
    // Named twice is removed once, and is not a failure.
    assert_eq!(lock.remove_many(&[ids[1], ids[1]]), Ok(()));
}

/// A crash after the files are gone and before the state is saved, as a failing save stands for it.
#[test]
fn a_crash_in_a_batch_leaves_listed_messages_that_scan_drops_and_reuses_no_uid() {
    let dirs = Dirs::new("crash");
    dirs.deliver(&ada(), 6);
    let store = dirs.open();
    let mut lock = store.lock_maildrop(&ada()).unwrap();
    let ids = ids(&store, &ada());
    probe::fail_saves(true);
    let failed = lock.remove_many(&ids[..3]);
    probe::fail_saves(false);
    assert!(failed.is_err());
    drop(lock);
    drop(store);

    // A new process: the state still has the three, their files are gone.
    let store = dirs.open();
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    let uids: Vec<_> = listing.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [4, 5, 6]);
    assert_eq!(listing.uid_next, 7);
    assert_eq!(
        listing.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        ids[3..]
    );
    // What arrives next is given a UID and an identifier nobody had.
    let new = dirs.base.join("mail/example.org/ada/new");
    fs::write(new.join("000000009999.000000000.7.0"), "late\r\n").unwrap();
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    let last = listing.messages.last().unwrap();
    assert_eq!(last.uid, 7);
    assert!(!ids.contains(&last.id));
}

/// What is saved is never a record without its message having gone first: the state of a batch that did
/// succeed holds none of the removed, and the files of none of the kept are touched.
#[test]
fn a_finished_batch_leaves_the_kept_messages_whole() {
    let dirs = Dirs::new("whole");
    dirs.deliver(&ada(), 4);
    let store = dirs.open();
    let mut lock = store.lock_maildrop(&ada()).unwrap();
    let ids = ids(&store, &ada());
    lock.remove_many(&[ids[1], ids[3]]).unwrap();
    drop(lock);
    drop(store);
    let store = dirs.open();
    let listing = store.list(&ada(), &Folder::inbox()).unwrap();
    assert_eq!(
        listing.messages.iter().map(|m| m.uid).collect::<Vec<_>>(),
        [1, 3]
    );
    let mut text = String::new();
    std::io::Read::read_to_string(&mut store.open(&ada(), ids[2]).unwrap(), &mut text).unwrap();
    assert_eq!(text, "message 2\r\n");
}

/// A trait implementation that has only `remove` gets `remove_many` for free.
#[test]
fn the_default_remove_many_removes_one_by_one() {
    struct Counting(Vec<MessageId>);
    impl Maildrop for Counting {
        fn remove(&mut self, id: MessageId) -> Result<(), StoreError> {
            self.0.push(id);
            if id.sequence == 2 {
                Err(StoreError::Locked)
            } else {
                Ok(())
            }
        }
    }
    let id = |sequence| MessageId { epoch: 1, sequence };
    let mut drop_ = Counting(Vec::new());
    let result = drop_.remove_many(&[id(1), id(2), id(1), id(3), id(2)]);
    assert_eq!(result, Err(StoreError::Locked));
    assert_eq!(drop_.0, [id(1), id(2), id(3)]);
}

/// The default too: whichever order, a real error is what comes back, and "no such message" only alone.
#[test]
fn the_default_remove_many_ranks_a_real_error_above_a_missing_message() {
    struct Mixed;
    impl Maildrop for Mixed {
        fn remove(&mut self, id: MessageId) -> Result<(), StoreError> {
            match id.sequence {
                1 => Ok(()),
                2 | 4 => Err(StoreError::NoSuchMessage),
                3 => Err(StoreError::Locked),
                _ => Err(StoreError::Io(std::io::ErrorKind::Other)),
            }
        }
    }
    let id = |sequence| MessageId { epoch: 1, sequence };
    let mut drop_ = Mixed;
    for order in [&[2, 3, 1][..], &[3, 2, 1], &[2, 4, 3, 5], &[5, 2, 3]] {
        let ids: Vec<_> = order.iter().copied().map(id).collect();
        let first_real = order.iter().copied().find(|n| *n == 3 || *n == 5).unwrap();
        let expected = if first_real == 3 {
            StoreError::Locked
        } else {
            StoreError::Io(std::io::ErrorKind::Other)
        };
        assert_eq!(drop_.remove_many(&ids), Err(expected), "{order:?}");
    }
    assert_eq!(
        drop_.remove_many(&[id(2), id(1), id(4)]),
        Err(StoreError::NoSuchMessage)
    );
    assert_eq!(drop_.remove_many(&[id(1)]), Ok(()));
}

#[test]
fn an_account_in_a_domain_called_lock_has_a_directory_of_its_own() {
    let dirs = Dirs::new("lockdomain");
    let account = Account::new("ada", "lock").unwrap();
    dirs.deliver(&account, 2);
    let store = dirs.open();
    assert_eq!(ids(&store, &account).len(), 2);
    // Whichever of the two lock files this build uses, it is a file beside the domains, not one of them.
    assert!(
        dirs.base.join("state/~lock").is_file() || dirs.base.join("state/~lock.create").is_file()
    );
    assert!(dirs.base.join("state/lock/ada/state").is_file());
}

#[test]
fn the_table_of_accounts_drops_entries_nobody_uses() {
    let dirs = Dirs::new("prune");
    let store = dirs.open();
    let held = Account::new("held", "example.org").unwrap();
    let _lock = store.lock_maildrop(&held).unwrap();
    for n in 0..300 {
        let account = Account::new(&format!("user{n}"), "example.org").unwrap();
        store.slot_for_test(&account);
    }
    let accounts = store.0.accounts.lock().unwrap();
    assert!(accounts.slots.len() <= super::PRUNE_ABOVE + 1);
    assert!(accounts.slots.contains_key(&held));
}

/// A table whose entries are all in use is not searched on every call.
#[test]
fn a_table_of_busy_accounts_is_searched_now_and_then() {
    let dirs = Dirs::new("prune-cost");
    let store = dirs.open();
    let mut locks = Vec::new();
    for n in 0..1000 {
        let account = Account::new(&format!("busy{n}"), "example.org").unwrap();
        locks.push(store.slot_for_test(&account));
    }
    let after_fill = store.0.accounts.lock().unwrap().prunes;
    for _ in 0..2000 {
        let account = Account::new("busy1", "example.org").unwrap();
        store.slot_for_test(&account);
    }
    let table = store.0.accounts.lock().unwrap();
    assert_eq!(table.slots.len(), 1000);
    assert_eq!(table.prunes, after_fill, "searched on each call");
    // Filling it from empty took a handful of searches, not one for each entry above the bound.
    assert!(after_fill <= 6, "{after_fill}");
}

impl DirMailStore {
    fn slot_for_test(&self, account: &Account) -> std::sync::Arc<Slot> {
        self.0.slot(account)
    }
}

mod write;

mod scoped;

mod quota;
