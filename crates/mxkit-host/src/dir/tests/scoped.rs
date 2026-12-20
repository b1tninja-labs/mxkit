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
        let after = store.list(&a, &work()).unwrap();
        let record = after.messages.iter().find(|m| m.id == target).unwrap();
        let want = if kind == "open" {
            Flags::NONE
        } else {
            Flags::DELETED
        };
        assert_eq!(record.flags, want, "{kind}");
    }
}

fn mail_folder(name: &str) -> Folder {
    Folder::new(name).unwrap()
}

#[test]
fn moving_and_copying_from_the_right_folder_cost_what_the_unscoped_calls_cost() {
    let (_dirs, store, a, ids) = set_up("scopedxfer");
    let (inbox, w, other) = (Folder::inbox(), work(), mail_folder("Other"));
    store.create_folder(&a, &other).unwrap();
    store
        .update_flags(&a, ids[1], Flags::SEEN | Flags::FLAGGED, Flags::NONE)
        .unwrap();

    // move: one save each, and the same UIDs in the same order.
    let before = probe::counts();
    let plain = store.move_to(&a, ids[1], &other).unwrap();
    let mid = probe::counts();
    let scoped = store.move_to_from(&a, &inbox, ids[2], &other).unwrap();
    let end = probe::counts();
    assert_eq!((plain, scoped), (1, 2));
    assert_eq!(mid.state_saves - before.state_saves, 1);
    assert_eq!(end.state_saves - mid.state_saves, 1);
    assert_eq!(end.state_reads, mid.state_reads);
    assert_eq!(end.syncs - mid.syncs, mid.syncs - before.syncs);
    // To the folder it is in: its UID, no save.
    assert_eq!(store.move_to_from(&a, &other, ids[2], &other).unwrap(), 2);
    assert_eq!(probe::counts().state_saves, end.state_saves);
    let listing = store.list(&a, &other).unwrap();
    assert_eq!(listing.messages.len(), 2);
    assert_eq!(listing.messages[0].flags, Flags::SEEN | Flags::FLAGGED);

    // copy: one save each, a copy of its own with the flags and arrival of the original.
    let original = listing.messages[0];
    let before = probe::counts();
    let one = store.copy_to(&a, ids[1], &w).unwrap();
    let mid = probe::counts();
    let two = store.copy_to_from(&a, &other, ids[1], &w).unwrap();
    let end = probe::counts();
    assert_eq!(mid.state_saves - before.state_saves, 1);
    assert_eq!(end.state_saves - mid.state_saves, 1);
    assert_eq!(end.state_reads, mid.state_reads);
    assert_eq!(end.syncs - mid.syncs, mid.syncs - before.syncs);
    let there = store.list(&a, &w).unwrap();
    let (c1, c2) = (
        there.messages.iter().find(|m| m.id == one).unwrap(),
        there.messages.iter().find(|m| m.id == two).unwrap(),
    );
    assert_ne!(one, two);
    assert_eq!(
        (c1.flags, c1.size, c1.arrived),
        (c2.flags, c2.size, c2.arrived)
    );
    assert_eq!(c2.flags, original.flags);
    assert_eq!(c2.arrived, original.arrived);
    assert_eq!(c2.uid, c1.uid + 1);
    assert_eq!(
        read_all(store.open(&a, two).unwrap()),
        read_all(store.open(&a, ids[1]).unwrap())
    );
    // The original stays where it was.
    assert!(
        store
            .list(&a, &other)
            .unwrap()
            .messages
            .iter()
            .any(|m| m.id == ids[1])
    );
}

#[test]
fn a_held_inbox_is_not_moved_out_by_the_scoped_call_either() {
    let (_dirs, store, a, ids) = set_up("scopedheld");
    let _lock = store.lock_maildrop(&a).unwrap();
    assert_eq!(
        store.move_to_from(&a, &Folder::inbox(), ids[1], &work()),
        Err(StoreError::Locked)
    );
    // A copy leaves the original, and is allowed.
    store
        .copy_to_from(&a, &Folder::inbox(), ids[1], &work())
        .unwrap();
}

#[test]
fn a_move_or_copy_from_the_wrong_folder_is_refused_and_nothing_changes() {
    let (dirs, store, a, ids) = set_up("scopedxwrong");
    let (inbox, w, other) = (Folder::inbox(), work(), mail_folder("Other"));
    store.create_folder(&a, &other).unwrap();
    // ids[0] is in Work, ids[1] and ids[2] in the inbox.
    let mail = tree(&dirs.base.join("mail"));
    let state = tree(&dirs.base.join("state"));
    let listings = [&inbox, &w, &other].map(|f| store.list(&a, f).unwrap());
    let before = probe::counts();

    assert_eq!(
        store.move_to_from(&a, &inbox, ids[0], &other),
        Err(StoreError::NoSuchMessage)
    );
    assert_eq!(
        store.move_to_from(&a, &w, ids[1], &other),
        Err(StoreError::NoSuchMessage)
    );
    // Moving to the folder it is in does not make the wrong folder right.
    assert_eq!(
        store.move_to_from(&a, &inbox, ids[0], &w),
        Err(StoreError::NoSuchMessage)
    );
    assert!(matches!(
        store.copy_to_from(&a, &inbox, ids[0], &other),
        Err(StoreError::NoSuchMessage)
    ));
    assert!(matches!(
        store.copy_to_from(&a, &w, ids[1], &other),
        Err(StoreError::NoSuchMessage)
    ));
    // A folder that is not there, either side.
    let nowhere = mail_folder("Nowhere");
    assert_eq!(
        store.move_to_from(&a, &nowhere, ids[1], &other),
        Err(StoreError::NoSuchFolder)
    );
    assert_eq!(
        store.move_to_from(&a, &inbox, ids[1], &nowhere),
        Err(StoreError::NoSuchFolder)
    );
    assert!(matches!(
        store.copy_to_from(&a, &nowhere, ids[1], &other),
        Err(StoreError::NoSuchFolder)
    ));
    assert!(matches!(
        store.copy_to_from(&a, &inbox, ids[1], &nowhere),
        Err(StoreError::NoSuchFolder)
    ));

    let spent = probe::counts();
    assert_eq!(spent.state_saves, before.state_saves);
    assert_eq!(spent.syncs, before.syncs);
    assert_eq!(
        [&inbox, &w, &other].map(|f| store.list(&a, f).unwrap()),
        listings
    );
    assert_eq!(tree(&dirs.base.join("mail")), mail);
    assert_eq!(tree(&dirs.base.join("state")), state);
}

/// As the race above, for move and copy: the message has been moved to `Work` between the caller's listing and
/// its call, and the call must neither move it on to `Other` nor copy it there.
#[test]
fn a_message_moved_between_the_listing_and_the_move_or_copy_is_left_alone() {
    for (n, kind) in ["move", "copy"].into_iter().enumerate() {
        let tag = format!("scopedxrace{n}");
        let (dirs, store, a, ids) = set_up(&tag);
        let (inbox, w, other) = (Folder::inbox(), work(), mail_folder("Other"));
        store.create_folder(&a, &other).unwrap();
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
        let files = tree(&dirs.base.join("mail"));
        let saves = probe::counts().state_saves;
        let answer = if kind == "move" {
            store.move_to_from(&a, &inbox, target, &other).map(|_| ())
        } else {
            store.copy_to_from(&a, &inbox, target, &other).map(|_| ())
        };
        assert_eq!(answer, Err(StoreError::NoSuchMessage), "{kind}");
        assert_eq!(probe::counts().state_saves, saves, "{kind}");
        assert_eq!(tree(&dirs.base.join("mail")), files, "{kind}");
        assert_eq!(store.list(&a, &other).unwrap().messages.len(), 0);
        let there = store.list(&a, &w).unwrap();
        assert!(there.messages.iter().any(|m| m.id == target));
        assert_eq!(there.messages.len(), 2);
    }
}

#[test]
fn the_check_and_the_move_or_copy_are_one_step_under_the_lock() {
    for (n, kind) in ["move", "copy"].into_iter().enumerate() {
        let tag = format!("scopedxlock{n}");
        let (_dirs, store, a, ids) = set_up(&tag);
        let (inbox, w, other) = (Folder::inbox(), work(), mail_folder("Other"));
        store.create_folder(&a, &other).unwrap();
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
                *blocked.lock().unwrap() = Some(store.0.slot(&a).inner.try_lock().is_err());
                *mover.lock().unwrap() = Some(handle);
            });
        }
        if kind == "move" {
            store.move_to_from(&a, &inbox, target, &other).unwrap();
        } else {
            store.copy_to_from(&a, &inbox, target, &other).unwrap();
        }
        assert_eq!(*blocked.lock().unwrap(), Some(true), "{kind}");
        let handle = mover.lock().unwrap().take().unwrap();
        handle.join().unwrap();
        // The call acted on the message while it was in the inbox; the mover came after it.
        // A move took it to Other first and the mover then took it on to Work; a copy is in Other, and the
        // mover moved the original.
        let in_other = store.list(&a, &other).unwrap().messages.len();
        assert_eq!(in_other, usize::from(kind == "copy"), "{kind}");
        let in_work = store.list(&a, &w).unwrap().messages;
        assert!(in_work.iter().any(|m| m.id == target), "{kind}");
    }
}
