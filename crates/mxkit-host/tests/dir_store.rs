//! What the store reads and deletes in the delivery store, and what it leaves alone.

mod common;

use std::fs;
use std::path::PathBuf;

use common::{Scratch, ada, content, inbox, link_directory, name, snapshot};
use mxkit_host::{Account, DirMailStore, Flags, Folder, MailStore, MessageId, StoreError};

fn work() -> Folder {
    Folder::new("Work").unwrap()
}

#[test]
fn delivered_messages_are_listed_oldest_first_and_read() {
    let scratch = Scratch::new();
    scratch.deliver(2000, "second\r\n");
    scratch.deliver(1000, "first message\r\n");
    let store = scratch.open();
    let listing = inbox(&store);
    assert!(!listing.more);
    let [first, second] = listing.messages[..] else {
        panic!("{listing:?}");
    };
    assert_eq!(content(&store, first.id), "first message\r\n");
    assert_eq!(content(&store, second.id), "second\r\n");
    assert_eq!((first.size, second.size), (15, 8));
    assert_eq!((first.uid, second.uid, listing.uid_next), (1, 2, 3));
    assert_ne!(listing.uid_validity, 0);
    assert_eq!(first.flags, Flags::NONE);
    assert_eq!(
        first.arrived,
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000)
    );
}

#[test]
fn a_mailbox_without_directories_is_empty_and_none_is_made() {
    let scratch = Scratch::new();
    let store = scratch.open();
    assert_eq!(inbox(&store).messages, []);
    assert_eq!(fs::read_dir(&scratch.root).unwrap().count(), 0);
}

#[test]
fn only_message_files_of_new_are_listed() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "real");
    let new = scratch.new_dir();
    let mailbox = new.parent().unwrap();
    for name in [
        "notes.txt",
        "000000001000.000000000.7.0.bak",
        ".000000001001.000000000.7.0",
        "1000.000000000.7.0",
    ] {
        fs::write(new.join(name), "no").unwrap();
    }
    fs::create_dir(new.join(name(1002))).unwrap();
    fs::create_dir(mailbox.join("tmp")).unwrap();
    fs::write(mailbox.join("tmp").join(name(1003)), "half written").unwrap();
    fs::create_dir(scratch.root.join(".spool")).unwrap();
    fs::write(scratch.root.join(".spool").join(name(1004)), "spool").unwrap();
    fs::write(mailbox.join(name(1005)), "beside new").unwrap();

    let store = scratch.open();
    let listing = inbox(&store);
    assert_eq!(listing.messages.len(), 1);
    assert_eq!(content(&store, listing.messages[0].id), "real");
}

/// Everything a reader does, short of deleting, leaves the delivery store as it was.
#[test]
fn the_delivery_store_is_only_ever_changed_by_deleting() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    let two = scratch.deliver(2000, "two");
    fs::create_dir(scratch.new_dir().parent().unwrap().join("tmp")).unwrap();
    let before = snapshot(&scratch.root);

    let store = scratch.open();
    let listing = inbox(&store);
    let [one, other] = listing.messages[..] else {
        panic!("{listing:?}");
    };
    store.create_folder(&ada(), &work()).unwrap();
    store
        .update_flags(&ada(), one.id, Flags::SEEN, Flags::NONE)
        .unwrap();
    store.move_to(&ada(), one.id, &work()).unwrap();
    store.list(&ada(), &work()).unwrap();
    content(&store, one.id);
    drop(store.lock_maildrop(&ada()).unwrap());
    assert_eq!(snapshot(&scratch.root), before);

    store.remove(&ada(), other.id).unwrap();
    let mut expected = before;
    expected.retain(|entry| entry.0.file_name() != two.file_name());
    assert_eq!(snapshot(&scratch.root), expected);
}

#[test]
fn identifiers_last_across_restarts_and_are_not_reused() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    scratch.deliver(2000, "two");
    let store = scratch.open();
    let first = inbox(&store);
    store
        .update_flags(&ada(), first.messages[0].id, Flags::FLAGGED, Flags::NONE)
        .unwrap();
    drop(store);

    let store = scratch.open();
    let again = inbox(&store);
    assert_eq!(again.uid_validity, first.uid_validity);
    assert_eq!(again.messages[0].id, first.messages[0].id);
    assert_eq!(again.messages[1].id, first.messages[1].id);
    assert_eq!(again.messages[0].flags, Flags::FLAGGED);

    // The newest goes, and another arrives under the very same name.
    store.remove(&ada(), first.messages[1].id).unwrap();
    drop(store);
    scratch.deliver(2000, "new");
    let store = scratch.open();
    let after = inbox(&store);
    let new = after.messages[1];
    assert_eq!((new.uid, after.uid_next), (3, 4));
    assert_ne!(new.id, first.messages[1].id);
    assert_eq!(
        store.remove(&ada(), first.messages[1].id),
        Err(StoreError::NoSuchMessage)
    );
}

#[test]
fn a_message_that_disappears_is_deleted() {
    let scratch = Scratch::new();
    let path = scratch.deliver(1000, "one");
    let store = scratch.open();
    let id = inbox(&store).messages[0].id;
    fs::remove_file(path).unwrap();
    assert!(matches!(
        store.open(&ada(), id),
        Err(StoreError::NoSuchMessage)
    ));
    let listing = inbox(&store);
    assert_eq!((listing.messages.len(), listing.uid_next), (0, 2));
    assert_eq!(
        store.update_flags(&ada(), id, Flags::SEEN, Flags::NONE),
        Err(StoreError::NoSuchMessage)
    );
}

/// A store that goes away, such as a disk that is not mounted, must not lose what was done with its mail.
#[test]
fn a_missing_mailbox_or_store_keeps_the_state() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    let store = scratch.open();
    let id = inbox(&store).messages[0].id;
    store
        .update_flags(&ada(), id, Flags::SEEN, Flags::NONE)
        .unwrap();

    let domain = scratch.root.join("example.org");
    fs::rename(&domain, scratch.path("away")).unwrap();
    assert_eq!(inbox(&store).messages, []);
    fs::rename(scratch.path("away"), &domain).unwrap();
    let back = inbox(&store).messages[0];
    assert_eq!((back.id, back.flags), (id, Flags::SEEN));

    fs::rename(&scratch.root, scratch.path("away")).unwrap();
    assert!(matches!(
        store.list(&ada(), &Folder::inbox()),
        Err(StoreError::Io(_))
    ));
    fs::rename(scratch.path("away"), &scratch.root).unwrap();
    assert_eq!(inbox(&store).messages[0].id, id);
}

#[test]
fn links_and_junctions_are_not_followed() {
    for linked in ["example.org", "example.org/ada", "example.org/ada/new"] {
        let scratch = Scratch::new();
        scratch.deliver(1000, "elsewhere");
        let store = scratch.open();
        let id = inbox(&store).messages[0].id;

        // Joined part by part: `mklink` takes a `/` for a switch.
        let place = linked
            .split('/')
            .fold(scratch.root.clone(), |p, part| p.join(part));
        let outside = scratch.path("outside");
        fs::rename(&place, &outside).unwrap();
        link_directory(&outside, &place);
        let before = snapshot(&outside);

        assert_eq!(inbox(&store).messages, [], "{linked}");
        assert!(
            matches!(store.open(&ada(), id), Err(StoreError::NoSuchMessage)),
            "{linked}"
        );
        // Deleting through it would delete what lies outside the store, and it is not reported as done.
        assert!(
            matches!(store.remove(&ada(), id), Err(StoreError::Io(_))),
            "{linked}"
        );
        assert_eq!(snapshot(&outside), before, "{linked}");
    }
}

#[test]
fn a_junction_named_as_a_message_is_not_one() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "real");
    let outside = scratch.path("outside");
    fs::create_dir(&outside).unwrap();
    link_directory(&outside, &scratch.new_dir().join(name(2000)));
    let store = scratch.open();
    assert_eq!(inbox(&store).messages.len(), 1);
}

/// Only a regular file is deleted, whatever has taken a message's name.
#[test]
fn what_took_the_place_of_a_message_is_not_deleted() {
    let scratch = Scratch::new();
    let path = scratch.deliver(1000, "one");
    let store = scratch.open();
    let id = inbox(&store).messages[0].id;
    fs::remove_file(&path).unwrap();
    let outside = scratch.path("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("kept"), "kept").unwrap();
    link_directory(&outside, &path);
    store.remove(&ada(), id).unwrap();
    assert!(fs::symlink_metadata(&path).is_ok());
    assert_eq!(fs::read_to_string(outside.join("kept")).unwrap(), "kept");
}

/// Making a link to a file needs a privilege on Windows, so this is for the others.
#[cfg(unix)]
#[test]
fn a_link_to_a_file_is_not_a_message() {
    let scratch = Scratch::new();
    let path = scratch.deliver(1000, "real");
    let secret = scratch.path("secret");
    fs::write(&secret, "not mail").unwrap();
    std::os::unix::fs::symlink(&secret, scratch.new_dir().join(name(2000))).unwrap();
    let store = scratch.open();
    let listing = inbox(&store);
    assert_eq!(listing.messages.len(), 1);

    // A link put where a listed message was is neither read nor deleted.
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&secret, &path).unwrap();
    let id = listing.messages[0].id;
    assert!(matches!(
        store.open(&ada(), id),
        Err(StoreError::NoSuchMessage)
    ));
    store.remove(&ada(), id).unwrap();
    assert!(fs::symlink_metadata(&path).is_ok());
    assert_eq!(fs::read_to_string(secret).unwrap(), "not mail");
}

/// A file system that ignores case would open these under the lower-case name.
#[test]
fn a_directory_in_another_case_is_not_the_mailbox() {
    for (made, _) in [
        ("Example.org/ada/new", 0),
        ("example.org/Ada/new", 1),
        ("example.org/ada/New", 2),
    ] {
        let scratch = Scratch::new();
        let new = scratch.root.join(made);
        fs::create_dir_all(&new).unwrap();
        fs::write(new.join(name(1000)), "other").unwrap();
        let store = scratch.open();
        assert_eq!(inbox(&store).messages, [], "{made}");
    }
}

#[test]
fn folders_are_kept_and_moving_gives_a_new_uid() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    scratch.deliver(2000, "two");
    let store = scratch.open();
    let listing = inbox(&store);
    let id = listing.messages[1].id;
    assert_eq!(
        store.move_to(&ada(), id, &work()),
        Err(StoreError::NoSuchFolder)
    );
    store.create_folder(&ada(), &work()).unwrap();
    assert_eq!(
        store.create_folder(&ada(), &work()),
        Err(StoreError::FolderExists)
    );
    assert_eq!(
        store.create_folder(&ada(), &Folder::new("iNbOx").unwrap()),
        Err(StoreError::FolderExists)
    );
    assert_eq!(store.move_to(&ada(), id, &work()), Ok(1));
    assert_eq!(store.move_to(&ada(), id, &work()), Ok(1));
    drop(store);

    let store = scratch.open();
    assert_eq!(store.folders(&ada()).unwrap(), [Folder::inbox(), work()]);
    let there = store.list(&ada(), &work()).unwrap();
    assert_eq!(there.messages.len(), 1);
    assert_eq!((there.messages[0].id, there.uid_next), (id, 2));
    assert_eq!(inbox(&store).messages.len(), 1);
    assert_eq!(
        store.remove_folder(&ada(), &work()),
        Err(StoreError::FolderNotEmpty)
    );
    assert_eq!(
        store.remove_folder(&ada(), &Folder::inbox()),
        Err(StoreError::InvalidFolder)
    );
    // Back again, above every UID the inbox has given out.
    assert_eq!(store.move_to(&ada(), id, &Folder::inbox()), Ok(3));

    store.remove_folder(&ada(), &work()).unwrap();
    store.create_folder(&ada(), &work()).unwrap();
    let again = store.list(&ada(), &work()).unwrap();
    assert!(again.uid_validity > there.uid_validity);
}

#[test]
fn a_folder_whose_messages_have_gone_can_be_removed() {
    let scratch = Scratch::new();
    let path = scratch.deliver(1000, "one");
    let store = scratch.open();
    let id = inbox(&store).messages[0].id;
    store.create_folder(&ada(), &work()).unwrap();
    store.move_to(&ada(), id, &work()).unwrap();
    fs::remove_file(path).unwrap();
    store.remove_folder(&ada(), &work()).unwrap();
}

#[test]
fn folder_names_are_bounded_and_never_paths() {
    for bad in [
        String::new(),
        "a\nb".into(),
        "a\r".into(),
        "a\0".into(),
        "a\u{2028}b".into(),
        "a\u{202e}b".into(),
        "a\u{2066}b".into(),
        "x".repeat(Folder::MAX_NAME + 1),
    ] {
        assert_eq!(Folder::new(&bad), Err(StoreError::InvalidFolder), "{bad:?}");
    }
    let scratch = Scratch::new();
    let store = scratch.open();
    for odd in [
        "../../x",
        "a b  ",
        " end",
        "m 1 1 1 0 x",
        "end",
        "\u{e9}/&#",
    ] {
        store
            .create_folder(&ada(), &Folder::new(odd).unwrap())
            .unwrap();
    }
    drop(store);
    let store = scratch.open();
    assert_eq!(store.folders(&ada()).unwrap().len(), 7);
    assert!(!scratch.path("x").exists() && !scratch.state.join("x").exists());
}

#[test]
fn listing_and_folders_are_bounded() {
    let scratch = Scratch::new();
    for seconds in [5000, 3000, 1000, 4000, 2000] {
        scratch.deliver(seconds, &seconds.to_string());
    }
    let store = scratch.open_with(3, 2);
    let listing = inbox(&store);
    assert!(listing.more);
    let held: Vec<_> = listing
        .messages
        .iter()
        .map(|m| content(&store, m.id))
        .collect();
    assert_eq!(held, ["1000", "2000", "3000"]);

    // One that is listed stays listed when an older name turns up; room is made only by removing.
    scratch.deliver(500, "500");
    assert_eq!(inbox(&store).messages, listing.messages);
    store.remove(&ada(), listing.messages[0].id).unwrap();
    let next = inbox(&store);
    assert_eq!(next.messages.len(), 3);
    assert_eq!(content(&store, next.messages[2].id), "500");
    assert_eq!(next.messages[2].uid, 4);
    assert!(next.more);

    store.create_folder(&ada(), &work()).unwrap();
    assert_eq!(
        store.create_folder(&ada(), &Folder::new("More").unwrap()),
        Err(StoreError::TooManyFolders)
    );
}

#[test]
fn flags_are_set_and_cleared_in_one_step() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    let store = scratch.open();
    let id = inbox(&store).messages[0].id;
    let both = Flags::SEEN | Flags::DELETED;
    assert_eq!(store.update_flags(&ada(), id, both, Flags::NONE), Ok(both));
    assert_eq!(
        store.update_flags(&ada(), id, Flags::ANSWERED, Flags::DELETED),
        Ok(Flags::SEEN | Flags::ANSWERED)
    );
    drop(store);
    assert_eq!(
        inbox(&scratch.open()).messages[0].flags,
        Flags::SEEN | Flags::ANSWERED
    );
}

#[test]
fn a_locked_maildrop_loses_no_message_to_others() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    scratch.deliver(2000, "two");
    scratch.deliver(3000, "three");
    let store = scratch.open();
    store.create_folder(&ada(), &work()).unwrap();
    let ids: Vec<_> = inbox(&store).messages.iter().map(|m| m.id).collect();
    store.move_to(&ada(), ids[2], &work()).unwrap();

    let mut lock = store.lock_maildrop(&ada()).unwrap();
    assert!(matches!(
        store.lock_maildrop(&ada()),
        Err(StoreError::Locked)
    ));
    assert!(matches!(
        store.clone().lock_maildrop(&ada()),
        Err(StoreError::Locked)
    ));
    assert_eq!(store.remove(&ada(), ids[0]), Err(StoreError::Locked));
    assert_eq!(
        store.move_to(&ada(), ids[0], &work()),
        Err(StoreError::Locked)
    );
    // Not the maildrop's business: flags, other folders, another account, new mail.
    store
        .update_flags(&ada(), ids[0], Flags::SEEN, Flags::NONE)
        .unwrap();
    drop(
        store
            .lock_maildrop(&Account::new("bob", "example.org").unwrap())
            .unwrap(),
    );
    scratch.deliver(4000, "four");
    assert_eq!(inbox(&store).messages.len(), 3);
    assert_eq!(lock.remove(ids[2]), Err(StoreError::NoSuchMessage));
    store.remove(&ada(), ids[2]).unwrap();

    lock.remove(ids[0]).unwrap();
    assert_eq!(inbox(&store).messages.len(), 2);
    drop(lock);
    store.remove(&ada(), ids[1]).unwrap();
    drop(store.lock_maildrop(&ada()).unwrap());
}

/// Makes the removal of the messages `names` fail with a real error, for as long as the result lives.
/// `None` where this cannot be done here (Unix as a user who may write anywhere).
#[cfg(windows)]
#[allow(clippy::unnecessary_wraps)]
fn block_removal(paths: &[PathBuf]) -> Option<Vec<fs::File>> {
    use std::os::windows::fs::OpenOptionsExt;
    // Open with sharing that excludes deletion.
    Some(
        paths
            .iter()
            .map(|p| {
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(p)
                    .unwrap()
            })
            .collect(),
    )
}

#[cfg(unix)]
fn block_removal(paths: &[PathBuf]) -> Option<Vec<PermissionsGuard>> {
    use std::os::unix::fs::PermissionsExt;
    let dir = paths[0].parent().unwrap().to_owned();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
    let guard = PermissionsGuard(dir.clone());
    // A user who may write in a directory without the permission bit (root) cannot make this fail.
    if fs::File::create(dir.join("probe")).is_ok() {
        let _ = fs::remove_file(dir.join("probe"));
        return None;
    }
    Some(vec![guard])
}

#[cfg(unix)]
struct PermissionsGuard(PathBuf);

#[cfg(unix)]
impl Drop for PermissionsGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

/// A real failure outranks "no such message", in whatever order the identifiers come and whichever the
/// implementation meets first.
#[test]
fn removing_many_reports_a_real_error_before_a_missing_message() {
    let scratch = Scratch::new();
    let stuck = scratch.deliver(1000, "stuck");
    scratch.deliver(2000, "also stuck");
    let store = scratch.open();
    let ids: Vec<_> = inbox(&store).messages.iter().map(|m| m.id).collect();
    let unknown: MessageId = "0000000000000001-63".parse().unwrap();
    let mut lock = store.lock_maildrop(&ada()).unwrap();
    let Some(_blocked) = block_removal(std::slice::from_ref(&stuck)) else {
        return;
    };
    for order in [
        vec![unknown, ids[0], ids[1]],
        vec![ids[0], unknown, ids[1]],
        vec![ids[0], ids[1], unknown],
    ] {
        let failed = lock.remove_many(&order).unwrap_err();
        assert_ne!(failed, StoreError::NoSuchMessage, "{order:?}");
        assert!(matches!(failed, StoreError::Io(_)), "{failed:?}");
    }
    // Nothing that was blocked is gone, and only missing messages left: that alone is what is reported.
    assert!(stuck.exists());
    assert_eq!(lock.remove_many(&[unknown]), Err(StoreError::NoSuchMessage));
}

#[test]
fn an_identifier_belongs_to_one_account() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "for ada");
    let store = scratch.open();
    let id = inbox(&store).messages[0].id;
    let bob = Account::new("bob", "example.org").unwrap();
    assert!(matches!(
        store.open(&bob, id),
        Err(StoreError::NoSuchMessage)
    ));
    assert_eq!(store.remove(&bob, id), Err(StoreError::NoSuchMessage));
}

#[test]
fn identifiers_are_fit_for_a_unique_id() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    let id = inbox(&scratch.open()).messages[0].id;
    let text = id.to_string();
    assert!((1..=70).contains(&text.len()));
    assert!(text.bytes().all(|b| (0x21..=0x7e).contains(&b)));
    assert_eq!(text.parse(), Ok(id));
    for bad in ["", "1", "1-1", &format!("+{text}"), &format!("{text} ")] {
        assert_eq!(
            bad.parse::<mxkit_host::MessageId>(),
            Err(StoreError::NoSuchMessage),
            "{bad:?}"
        );
    }
}

/// State made anew after a loss must not hand out an identifier a client has seen.
#[test]
fn state_made_anew_repeats_no_identifier() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    let store = scratch.open();
    let first = inbox(&store);
    fs::remove_file(scratch.state_file()).unwrap();
    let second = inbox(&store);
    assert_ne!(second.messages[0].id, first.messages[0].id);
    assert!(second.uid_validity >= first.uid_validity);
}

#[test]
fn state_that_cannot_be_read_is_left_alone() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    scratch.deliver(2000, "two");
    let store = scratch.open();
    inbox(&store);
    let good = fs::read_to_string(scratch.state_file()).unwrap();
    let lines: Vec<&str> = good.lines().collect();
    let [heading, head, folder, one, two, end] = lines[..] else {
        panic!("{good}");
    };
    let with = |a: &str, b: &str| format!("{heading}\n{head}\n{folder}\n{a}\n{b}\n{end}\n");
    let field = |line: &str, at: usize, value: &str| {
        let mut parts: Vec<&str> = line.split(' ').collect();
        parts[at] = value;
        parts.join(" ")
    };
    let bad = [
        String::new(),
        "junk".into(),
        good[..good.len() - 4].into(),
        good.replace("mxkit-mailstore 1", "mxkit-mailstore 2"),
        format!("{heading}\n{head}\n{end}\n"),
        // A UID, a sequence number or a name given twice, or one not yet given out.
        with(one, &field(two, 3, "1")),
        with(one, &field(two, 1, "1")),
        with(one, &field(two, 5, &name(1000))),
        with(one, &field(two, 3, "3")),
        with(one, &field(two, 1, "3")),
        with(one, &field(two, 2, "7")),
        with(one, &field(two, 4, "32")),
        with(one, &field(two, 5, "../../x")),
        with(one, &format!("{two} more")),
        // A folder name or validity given twice, or one not yet given out.
        format!(
            "{heading}\n{head}\n{folder}\n{}\n{end}\n",
            field(folder, 1, "7")
        ),
        format!(
            "{heading}\n{head}\n{folder}\n{}\n{end}\n",
            field(folder, 3, "Work")
        ),
        good.replace(folder, &field(folder, 1, "4294967295")),
        format!(
            "{heading}\n{head}\n{}\n{end}\n",
            field(folder, 1, "4294967295")
        ),
        // Cut short at the end of a line, the end marker lost.
        format!("{heading}\n{head}\n{folder}\n{one}"),
        // The inbox comes first.
        good.replace(folder, &field(folder, 3, "Work")),
    ];
    for text in bad {
        fs::write(scratch.state_file(), &text).unwrap();
        assert_eq!(
            store.list(&ada(), &Folder::inbox()),
            Err(StoreError::CorruptState),
            "{text}"
        );
        assert_eq!(fs::read_to_string(scratch.state_file()).unwrap(), text);
    }
    fs::write(scratch.state_file(), good).unwrap();
    assert_eq!(inbox(&store).messages.len(), 2);
}

#[test]
fn the_state_directory_is_outside_the_store() {
    let scratch = Scratch::new();
    for state in [
        scratch.root.clone(),
        scratch.root.join("state"),
        scratch.root.join("a").join("b"),
        scratch.path("elsewhere").join("..").join("mail").join("s"),
        scratch.path(""),
    ] {
        // Where `..` is not resolved by name it is refused outright.
        assert!(
            matches!(
                DirMailStore::open(&scratch.root, &state),
                Err(StoreError::Overlap | StoreError::Io(std::io::ErrorKind::InvalidInput))
            ),
            "{state:?}"
        );
        assert_eq!(snapshot(&scratch.root), [], "{state:?}");
    }
    // Also by way of a link.
    let link = scratch.path("link");
    link_directory(&scratch.root, &link);
    assert!(matches!(
        DirMailStore::open(&scratch.root, link.join("state")),
        Err(StoreError::Overlap)
    ));
    assert_eq!(snapshot(&scratch.root), []);
}

#[test]
fn the_store_must_exist_and_is_not_made() {
    let scratch = Scratch::new();
    let missing = scratch.path("missing");
    assert!(matches!(
        DirMailStore::open(&missing, &scratch.state),
        Err(StoreError::Io(_))
    ));
    assert!(!missing.exists());
}

#[test]
fn a_state_directory_serves_one_store_at_a_time() {
    let scratch = Scratch::new();
    let store = scratch.open();
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    let copy = store.clone();
    drop(store);
    let lock = copy.lock_maildrop(&ada()).unwrap();
    drop(copy);
    // A held maildrop still writes state.
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    drop(lock);
    scratch.open();
}

/// Run by the test below in a process of its own, which holds a state directory until it is killed.
#[test]
fn state_directory_holder_for_another_process() {
    let (Ok(root), Ok(state)) = (
        std::env::var("MXKIT_TEST_HOLD_ROOT"),
        std::env::var("MXKIT_TEST_HOLD_STATE"),
    ) else {
        return;
    };
    let _store = DirMailStore::open(root, state).unwrap();
    println!("HELD-STATE-DIRECTORY");
    // Killed by the test; this only ends a holder the test forgot.
    std::thread::sleep(std::time::Duration::from_secs(120));
}

#[cfg(any(windows, std_file_lock))]
struct Holder(std::process::Child);

#[cfg(any(windows, std_file_lock))]
impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(any(windows, std_file_lock))]
fn hold_in_another_process(scratch: &Scratch) -> Holder {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "state_directory_holder_for_another_process",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("MXKIT_TEST_HOLD_ROOT", &scratch.root)
        .env("MXKIT_TEST_HOLD_STATE", &scratch.state)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let held = lines.any(|line| line.is_ok_and(|l| l.ends_with("HELD-STATE-DIRECTORY")));
    let holder = Holder(child);
    assert!(held, "the other process did not take the state directory");
    holder
}

/// What a crash, SIGKILL or SIGTERM leaves is not a lock: the system gave it up with the process.
#[test]
#[cfg(any(windows, std_file_lock))]
fn a_state_directory_whose_holder_was_killed_is_free_again() {
    let scratch = Scratch::new();
    drop(scratch.open());
    let mut holder = hold_in_another_process(&scratch);
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    holder.0.kill().unwrap();
    holder.0.wait().unwrap();
    let store = DirMailStore::open(&scratch.root, &scratch.state).unwrap();
    // And it is held again.
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    drop(store);
}

/// A lock file left in the directory, with no process behind it, is not trusted.
#[test]
#[cfg(any(windows, std_file_lock))]
fn a_lock_file_left_behind_does_not_block_and_is_not_removed_by_a_drop() {
    let scratch = Scratch::new();
    drop(scratch.open());
    let lock = scratch.state.join("~lock");
    assert!(lock.is_file());
    fs::write(&lock, "12345 left by a process that is gone").unwrap();
    let first = scratch.open();
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    // A failed second open must not let go of what the first holds, nor delete the file.
    assert!(lock.is_file());
    drop(first);
    assert!(lock.is_file());
    let second = scratch.open();
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    drop(second);
    scratch.open();
}

/// The file of the build without a kernel lock has a name of its own, so neither build reads the other's.
#[test]
#[cfg(all(unix, std_file_lock))]
fn a_leftover_of_the_build_without_the_kernel_lock_does_not_block_this_one() {
    let scratch = Scratch::new();
    drop(scratch.open());
    for left in [
        "",
        "12345 -\n",
        "garbage",
        // A process number that exists (this one) with a start time it never had.
        &format!("{} 1\n", std::process::id()),
    ] {
        fs::write(scratch.state.join("~lock.create"), left).unwrap();
        drop(scratch.open());
        // And it is not removed by this build.
        assert!(scratch.state.join("~lock.create").is_file());
    }
}

/// An existence lock that is proved held, by a process that is running, is honoured: two builds do not both own
/// one directory. Linux only, the one system whose start times are read.
#[test]
#[cfg(all(target_os = "linux", std_file_lock))]
fn a_running_holder_of_the_older_lock_file_is_refused() {
    let scratch = Scratch::new();
    drop(scratch.open());
    let proc_stat = fs::read_to_string("/proc/self/stat").unwrap();
    let start = proc_stat[proc_stat.rfind(')').unwrap() + 1..]
        .split_whitespace()
        .nth(19)
        .unwrap()
        .to_owned();
    let file = scratch.state.join("~lock.create");
    fs::write(&file, format!("{} {start}\n", std::process::id())).unwrap();
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    // A refusal frees the kernel lock it took, and leaves the file.
    assert!(file.is_file());
    fs::remove_file(&file).unwrap();
    drop(scratch.open());
}

/// The build without the kernel lock: a `~lock` left by any other build is not its lock.
#[test]
#[cfg(all(unix, not(std_file_lock)))]
fn a_kernel_lock_file_does_not_block_the_build_without_one() {
    let scratch = Scratch::new();
    fs::create_dir_all(&scratch.state).unwrap();
    fs::write(
        scratch.state.join("~lock"),
        "left by a build with the kernel lock",
    )
    .unwrap();
    let store = scratch.open();
    // Its own file is the lock, and goes with the store.
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    assert!(scratch.state.join("~lock.create").is_file());
    drop(store);
    assert!(!scratch.state.join("~lock.create").exists());
    assert!(scratch.state.join("~lock").is_file());
}

/// The first store dropping after a second one failed to open leaves the next one able to.
#[test]
#[cfg(any(windows, std_file_lock))]
fn the_drop_of_a_store_that_never_held_the_directory_frees_nothing() {
    let scratch = Scratch::new();
    let first = scratch.open();
    for _ in 0..3 {
        assert!(DirMailStore::open(&scratch.root, &scratch.state).is_err());
    }
    assert!(matches!(
        DirMailStore::open(&scratch.root, &scratch.state),
        Err(StoreError::StateInUse)
    ));
    drop(first);
    drop(scratch.open());
}

#[test]
fn a_link_where_state_goes_is_refused() {
    let scratch = Scratch::new();
    let store = scratch.open();
    let outside = scratch.path("outside");
    fs::create_dir(&outside).unwrap();
    link_directory(&outside, &scratch.state.join("example.org"));
    assert_eq!(
        store.list(&ada(), &Folder::inbox()),
        Err(StoreError::NotADirectory)
    );
    assert_eq!(snapshot(&outside), []);
}

/// Whatever is left where the new state is written must not be written through.
#[test]
fn state_is_written_to_a_file_of_its_own() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "one");
    let store = scratch.open();
    let id = inbox(&store).messages[0].id;
    let outside = scratch.path("outside");
    fs::write(&outside, "keep me").unwrap();
    fs::hard_link(&outside, scratch.state_file().with_file_name("state.new")).unwrap();
    store
        .update_flags(&ada(), id, Flags::SEEN, Flags::NONE)
        .unwrap();
    assert_eq!(fs::read_to_string(outside).unwrap(), "keep me");
    assert_eq!(inbox(&store).messages[0].flags, Flags::SEEN);
}

#[test]
fn a_link_in_place_of_the_state_file_is_not_read() {
    let scratch = Scratch::new();
    let store = scratch.open();
    inbox(&store);
    fs::remove_file(scratch.state_file()).unwrap();
    link_directory(&scratch.root, &scratch.state_file());
    assert_eq!(
        store.list(&ada(), &Folder::inbox()),
        Err(StoreError::CorruptState)
    );
}

#[test]
fn limits_are_held_to_their_ceilings() {
    let scratch = Scratch::new();
    let shown = format!("{:?}", scratch.open_with(usize::MAX, usize::MAX));
    assert!(shown.contains("max_messages: 200000"), "{shown}");
    assert!(shown.contains("max_folders: 1000"), "{shown}");
}

#[cfg(unix)]
#[test]
fn state_is_private_to_the_server() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    inbox(&scratch.open());
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o077;
    assert_eq!(mode(&scratch.state_file()), 0);
    assert_eq!(mode(&scratch.state), 0);
    assert_eq!(mode(scratch.state_file().parent().unwrap()), 0);
}

#[test]
fn errors_and_debug_output_hold_nothing_of_the_mail() {
    let scratch = Scratch::new();
    scratch.deliver(1000, "very private");
    let store = scratch.open();
    let listing = inbox(&store);
    let shown = format!("{store:?} {listing:?}");
    for secret in ["private", "example.org", "ada"] {
        assert!(!shown.contains(secret), "{shown}");
    }
}
