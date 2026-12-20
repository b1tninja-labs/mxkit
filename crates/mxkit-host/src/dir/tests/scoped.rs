//! The folder-scoped calls: a message that is not in the folder named is no message, and nothing changes.
//! Counts and hooks are per thread or per local part (see `probe`); nothing here waits on wall time.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::SystemTime;

use super::probe::{self, Scoped};
use super::write::Bare;
use super::*;

fn work() -> Folder {
    Folder::new("Work").unwrap()
}

/// Every file under `dir` with its name, length, modification time and content, in order of name.
fn tree(dir: &Path) -> Vec<(String, u64, Option<SystemTime>, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u64, Option<SystemTime>, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            let meta = fs::metadata(&path).unwrap();
            let name = path.strip_prefix(root).unwrap().display().to_string();
            if meta.is_dir() {
                out.push((name, 0, None, Vec::new()));
                walk(root, &path, out);
            } else {
                out.push((
                    name,
                    meta.len(),
                    meta.modified().ok(),
                    fs::read(&path).unwrap_or_default(),
                ));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

fn read_all(mut r: Box<dyn Read + Send>) -> Vec<u8> {
    let mut v = Vec::new();
    r.read_to_end(&mut v).unwrap();
    v
}

/// An account with three messages in the inbox, the first moved to `Work`.
fn set_up(tag: &str) -> (Dirs, DirMailStore, Account, Vec<MessageId>) {
    let dirs = Dirs::new(tag);
    let account = Account::new(tag, "example.org").unwrap();
    dirs.deliver(&account, 3);
    let store = dirs.open();
    let ids = ids(&store, &account);
    store.create_folder(&account, &work()).unwrap();
    store.move_to(&account, ids[0], &work()).unwrap();
    (dirs, store, account, ids)
}

#[test]
fn the_defaults_of_the_scoped_calls_say_not_supported() {
    let store = Bare;
    let id = MessageId {
        epoch: 1,
        sequence: 1,
    };
    let (a, w, i) = (ada(), work(), Folder::inbox());
    assert!(matches!(
        store.open_in(&a, &w, id),
        Err(StoreError::NotSupported)
    ));
    assert_eq!(
        store.update_flags_in(&a, &w, id, Flags::SEEN, Flags::NONE),
        Err(StoreError::NotSupported)
    );
    assert!(matches!(
        store.update_flags_many_in(&a, &w, &[(id, Flags::SEEN, Flags::NONE)]),
        Err(StoreError::NotSupported)
    ));
    assert_eq!(
        store.move_to_from(&a, &w, id, &i),
        Err(StoreError::NotSupported)
    );
    assert_eq!(
        store.copy_to_from(&a, &w, id, &i),
        Err(StoreError::NotSupported)
    );
}

#[test]
fn reading_and_flagging_in_the_right_folder_cost_what_the_unscoped_calls_cost() {
    let (_dirs, store, a, ids) = set_up("scopedok");
    let (inbox, w) = (Folder::inbox(), work());

    // open: no state save, same reads and syncs.
    let before = probe::counts();
    let plain = read_all(store.open(&a, ids[1]).unwrap());
    let plain_cost = probe::counts();
    let scoped = read_all(store.open_in(&a, &inbox, ids[1]).unwrap());
    let scoped_cost = probe::counts();
    assert_eq!(plain, scoped);
    assert_eq!(
        (
            scoped_cost.state_saves - plain_cost.state_saves,
            scoped_cost.state_reads - plain_cost.state_reads,
            scoped_cost.syncs - plain_cost.syncs,
        ),
        (
            plain_cost.state_saves - before.state_saves,
            plain_cost.state_reads - before.state_reads,
            plain_cost.syncs - before.syncs,
        )
    );
    assert_eq!(
        read_all(store.open_in(&a, &w, ids[0]).unwrap()),
        read_all(store.open(&a, ids[0]).unwrap())
    );

    // one flag change: one save each, and the answers agree.
    let before = probe::counts();
    let one = store
        .update_flags(&a, ids[1], Flags::SEEN, Flags::NONE)
        .unwrap();
    let mid = probe::counts();
    let two = store
        .update_flags_in(&a, &inbox, ids[2], Flags::SEEN, Flags::NONE)
        .unwrap();
    let end = probe::counts();
    assert_eq!(one, two);
    assert_eq!(mid.state_saves - before.state_saves, 1);
    assert_eq!(end.state_saves - mid.state_saves, 1);
    assert_eq!(end.syncs - mid.syncs, mid.syncs - before.syncs);
    // a change that changes nothing saves nothing.
    store
        .update_flags_in(&a, &inbox, ids[2], Flags::SEEN, Flags::NONE)
        .unwrap();
    assert_eq!(probe::counts().state_saves, end.state_saves);

    // a batch: one save each.
    let changes = [
        (ids[1], Flags::FLAGGED, Flags::SEEN),
        (ids[2], Flags::FLAGGED, Flags::NONE),
    ];
    let before = probe::counts();
    let plain = store.update_flags_many(&a, &changes).unwrap();
    let mid = probe::counts();
    let changes_back = [
        (ids[1], Flags::SEEN, Flags::FLAGGED),
        (ids[2], Flags::NONE, Flags::FLAGGED),
    ];
    let scoped = store
        .update_flags_many_in(&a, &inbox, &changes_back)
        .unwrap();
    let end = probe::counts();
    assert_eq!(
        plain,
        vec![Ok(Flags::FLAGGED), Ok(Flags::FLAGGED | Flags::SEEN)]
    );
    assert_eq!(scoped, vec![Ok(Flags::SEEN), Ok(Flags::SEEN)]);
    assert_eq!(mid.state_saves - before.state_saves, 1);
    assert_eq!(end.state_saves - mid.state_saves, 1);
    assert_eq!(end.state_reads, mid.state_reads);
    assert_eq!(end.syncs - mid.syncs, mid.syncs - before.syncs);
}

#[test]
fn a_message_of_another_folder_is_no_message_and_nothing_changes() {
    let (dirs, store, a, ids) = set_up("scopedwrong");
    let (inbox, w) = (Folder::inbox(), work());
    // ids[0] is in Work, ids[1] in the inbox.
    let mail = tree(&dirs.base.join("mail"));
    let state = tree(&dirs.base.join("state"));
    let inbox_listing = store.list(&a, &inbox).unwrap();
    let work_listing = store.list(&a, &w).unwrap();
    let before = probe::counts();

    assert!(matches!(
        store.open_in(&a, &inbox, ids[0]),
        Err(StoreError::NoSuchMessage)
    ));
    assert!(matches!(
        store.open_in(&a, &w, ids[1]),
        Err(StoreError::NoSuchMessage)
    ));
    assert_eq!(
        store.update_flags_in(
            &a,
            &inbox,
            ids[0],
            Flags::SEEN | Flags::DELETED,
            Flags::NONE
        ),
        Err(StoreError::NoSuchMessage)
    );
    assert_eq!(
        store.update_flags_in(&a, &w, ids[1], Flags::DELETED, Flags::NONE),
        Err(StoreError::NoSuchMessage)
    );
    // The batch fails entry by entry, in order, and the entry that fits is applied by itself.
    let answers = store
        .update_flags_many_in(
            &a,
            &inbox,
            &[
                (ids[0], Flags::DELETED, Flags::NONE),
                (ids[1], Flags::NONE, Flags::NONE),
            ],
        )
        .unwrap();
    assert_eq!(
        answers,
        vec![Err(StoreError::NoSuchMessage), Ok(Flags::NONE)]
    );
    // An identifier of another store's epoch, and a folder that is not there.
    let strange = MessageId {
        epoch: 5,
        sequence: 5,
    };
    assert!(matches!(
        store.open_in(&a, &inbox, strange),
        Err(StoreError::NoSuchMessage)
    ));
    let nowhere = Folder::new("Nowhere").unwrap();
    assert!(matches!(
        store.open_in(&a, &nowhere, ids[1]),
        Err(StoreError::NoSuchFolder)
    ));
    assert_eq!(
        store.update_flags_in(&a, &nowhere, ids[1], Flags::SEEN, Flags::NONE),
        Err(StoreError::NoSuchFolder)
    );
    assert!(matches!(
        store.update_flags_many_in(&a, &nowhere, &[(ids[1], Flags::SEEN, Flags::NONE)]),
        Err(StoreError::NoSuchFolder)
    ));

    let spent = probe::counts();
    assert_eq!(spent.state_saves, before.state_saves);
    assert_eq!(spent.syncs, before.syncs);
    assert_eq!(store.list(&a, &inbox).unwrap(), inbox_listing);
    assert_eq!(store.list(&a, &w).unwrap(), work_listing);
    assert_eq!(tree(&dirs.base.join("mail")), mail);
    assert_eq!(tree(&dirs.base.join("state")), state);
}

/// The caller listed the folder, then another session moved the message, then the caller acts. The move is
/// done in the moment before the account's lock is taken, by a second thread that is waited for, so the order
/// is the same on every run.
#[test]
fn a_message_moved_between_the_listing_and_the_call_is_not_acted_on() {
    for (n, kind) in ["open", "flags", "batch"].into_iter().enumerate() {
        let tag = format!("scopedrace{n}");
        let (_dirs, store, a, ids) = set_up(&tag);
        let inbox = Folder::inbox();
        // The caller's view: ids[1] is in the inbox.
        let target = store.list(&a, &inbox).unwrap().messages[0].id;
        assert_eq!(target, ids[1]);
        {
            let (store, a) = (store.clone(), a.clone());
            let fired = Arc::new(Mutex::new(false));
            probe::on_scoped(&tag, Scoped::Entry, move || {
                let mut fired = fired.lock().unwrap();
                if !*fired {
                    *fired = true;
                    let (store, a) = (store.clone(), a.clone());
                    thread::spawn(move || store.move_to(&a, target, &work()).unwrap())
                        .join()
                        .unwrap();
                }
            });
        }
        let saves = probe::counts().state_saves;
        match kind {
            "open" => assert!(matches!(
                store.open_in(&a, &inbox, target),
                Err(StoreError::NoSuchMessage)
            )),
            "flags" => assert_eq!(
                store.update_flags_in(&a, &inbox, target, Flags::DELETED, Flags::NONE),
                Err(StoreError::NoSuchMessage)
            ),
            _ => assert_eq!(
                store
                    .update_flags_many_in(&a, &inbox, &[(target, Flags::DELETED, Flags::NONE)])
                    .unwrap(),
                vec![Err(StoreError::NoSuchMessage)]
            ),
        }
        assert_eq!(probe::counts().state_saves, saves, "{kind}");
        // The message is where the mover put it, as it was.
        let there = store.list(&a, &work()).unwrap();
        let moved = there.messages.iter().find(|m| m.id == target).unwrap();
        assert_eq!(moved.flags, Flags::NONE, "{kind}");
        assert!(
            store
                .list(&a, &inbox)
                .unwrap()
                .messages
                .iter()
                .all(|m| m.id != target)
        );
    }
}

/// A mover that starts after the folder check passed waits for the account's lock: the call acts on the
/// message while it is in the folder, and the move comes after.
#[test]
fn the_check_and_the_change_are_one_step_under_the_lock() {
    for (n, kind) in ["open", "flags", "batch"].into_iter().enumerate() {
        let tag = format!("scopedlock{n}");
        let (_dirs, store, a, ids) = set_up(&tag);
        let inbox = Folder::inbox();
        let target = ids[1];
        let mover = Arc::new(Mutex::new(None));
        let blocked = Arc::new(Mutex::new(None));
        {
            let (store, a) = (store.clone(), a.clone());
            let (mover, blocked) = (Arc::clone(&mover), Arc::clone(&blocked));
            probe::on_scoped(&tag, Scoped::Checked, move || {
                let handle = {
                    let (store, a) = (store.clone(), a.clone());
                    thread::spawn(move || store.move_to(&a, target, &work()).unwrap())
                };
                // The account is locked by the caller: the mover cannot have finished.
                *blocked.lock().unwrap() = Some(store.0.slot(&a).inner.try_lock().is_err());
                *mover.lock().unwrap() = Some(handle);
            });
        }
        match kind {
            "open" => {
                read_all(store.open_in(&a, &inbox, target).unwrap());
            }
            "flags" => {
                store
                    .update_flags_in(&a, &inbox, target, Flags::DELETED, Flags::NONE)
                    .unwrap();
            }
            _ => {
                let answers = store
                    .update_flags_many_in(&a, &inbox, &[(target, Flags::DELETED, Flags::NONE)])
                    .unwrap();
                assert_eq!(answers, vec![Ok(Flags::DELETED)]);
            }
        }
        assert_eq!(*blocked.lock().unwrap(), Some(true), "{kind}");
        let handle = mover.lock().unwrap().take().unwrap();
        handle.join().unwrap();
        let moved = store.list(&a, &work()).unwrap();
        let record = moved.messages.iter().find(|m| m.id == target).unwrap();
        let want = if kind == "open" {
            Flags::NONE
        } else {
            Flags::DELETED
        };
        assert_eq!(record.flags, want, "{kind}");
    }
}
