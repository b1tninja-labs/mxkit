//! The delivery store, and everything this crate does in it.

use std::collections::{BinaryHeap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Account, StoreError};

/// Longer than any name the writer makes.
const MAX_NAME: usize = 255;

/// Staged files (`~append.*.tmp`) older than this are taken for a crash's leftovers and removed.
pub(super) const STALE_AFTER: Duration = Duration::from_secs(3600);

/// How many times in a row a reader may answer `Interrupted` before it is given up on.
const MAX_INTERRUPTS: u32 = 100;

/// Remove the staged files of `directory` that were last written more than `older_than` before `now`: a file
/// of the name `~append.*.tmp`, regular, not a link. No reader takes such a name for a message, so only this
/// crate can clear them, and a write that is under way has a file that was written a moment ago. Returns how
/// many went.
fn sweep_stale(directory: &Path, now: SystemTime, older_than: Duration) -> io::Result<usize> {
    let mut removed = 0;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name
            .strip_prefix("~append.")
            .is_none_or(|rest| rest.strip_suffix(".tmp").is_none())
        {
            continue;
        }
        // Neither call follows a link.
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        let old = now
            .duration_since(modified)
            .is_ok_and(|age| age > older_than);
        if old && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// How many names are tried for a staged file before giving up. A name that exists is a chance in 2^64.
const STAGE_TRIES: u32 = 16;

/// A number that two callers are unlikely to draw alike: the system's per-process random keys, the time, the
/// process, the caller's own counter and the address of a fresh allocation, hashed. From `std` only; it is for
/// telling names apart, not for keeping anything secret.
pub(super) fn unique_number(counter: u64, attempt: u32) -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let fresh = Box::new(0_u8);
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u128(nanos);
    hasher.write_u32(std::process::id());
    hasher.write_u64(counter);
    hasher.write_u32(attempt);
    hasher.write_usize(std::ptr::from_ref::<u8>(&fresh) as usize);
    hasher.finish()
}

/// The name a staged file is written under, in `new`: `~append.<pid>.<number>.tmp`.
fn staging_name(counter: u64, attempt: u32) -> String {
    #[cfg(test)]
    if let Some(forced) = super::probe::forced_staging_name().filter(|_| attempt == 0) {
        return forced.to_owned();
    }
    format!(
        "~append.{}.{:016x}.tmp",
        std::process::id(),
        unique_number(counter, attempt)
    )
}

/// Whether `name` is `^[0-9]{12,}\.[0-9]{9}\.[0-9]+\.[0-9]+$`.
pub(super) fn is_message_name(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut parts = name.split('.');
    name.len() <= MAX_NAME
        && parts.next().is_some_and(|s| s.len() >= 12 && digits(s))
        && parts.next().is_some_and(|s| s.len() == 9 && digits(s))
        && parts.next().is_some_and(digits)
        && parts.next().is_some_and(digits)
        && parts.next().is_none()
}

/// The fourth number of a name, the counter, is at least this in a message this crate made (`append` or
/// `copy_to`): the writer of the delivery store counts from 0 and never gets near it. The mark is what tells a
/// file that was a folder's message from mail that was delivered, should the state file that said so be lost.
const APPENDED: u64 = 1 << 63;

/// The counter of a name this crate makes: marked, and a number drawn from `counter` so that two stores that
/// count alike make different names.
pub(super) fn appended_counter(counter: u64) -> u64 {
    APPENDED | (unique_number(counter, 0) >> 1)
}

/// Whether a message name was made by this crate's `append` or `copy_to`.
pub(super) fn is_appended(name: &str) -> bool {
    name.rsplit('.')
        .next()
        .and_then(|counter| counter.parse::<u64>().ok())
        .is_some_and(|counter| counter >= APPENDED)
}

/// The four numbers of a name, the larger ones held at the largest.
fn numbers(name: &str) -> [u64; 4] {
    let mut out = [0; 4];
    for (slot, part) in out.iter_mut().zip(name.split('.')) {
        *slot = part.parse().unwrap_or(u64::MAX);
    }
    out
}

/// The numbers of a name, to sort by: oldest first.
pub(super) fn message_order(name: &str) -> [u64; 4] {
    numbers(name)
}

/// The time in a message name.
pub(super) fn arrival(name: &str) -> SystemTime {
    let [seconds, nanos, ..] = numbers(name);
    let nanos = u32::try_from(nanos).unwrap_or(0);
    UNIX_EPOCH
        .checked_add(Duration::new(seconds, nanos))
        .unwrap_or(UNIX_EPOCH)
}

/// What one look at a mailbox found.
pub(super) struct Found {
    /// Sizes of the messages that were known, by sequence number.
    pub(super) known: HashMap<u64, u64>,
    /// The messages that were not, oldest name first, with their sizes.
    pub(super) new: Vec<(String, u64)>,
    /// There were more new ones than were asked for.
    pub(super) more: bool,
    /// Files this crate made (see [`is_appended`]) that no record names: they are not new mail. How many there
    /// are, and the names of at most as many as new ones were asked for.
    pub(super) orphans: usize,
    pub(super) orphan_names: Vec<String>,
}

pub(super) struct Delivered {
    root: PathBuf,
}

impl Delivered {
    pub(super) fn open(root: &Path) -> Result<Self, StoreError> {
        Ok(Self {
            root: super::real_directory(root)?,
        })
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// The `new` directory of an account, or `None` when the store has no such directory: it, or one above it,
    /// is missing, is a link, a junction or not a directory, or is written in another case than the account's.
    ///
    /// Each directory is looked at again with every call. `check_names` also lists the ones above it, which
    /// costs as many entries as they hold: a session that has done so once need not again.
    fn mailbox(&self, account: &Account, check_names: bool) -> Result<Option<PathBuf>, StoreError> {
        // A store that has gone, such as a disk not mounted, is not an empty one.
        if !fs::metadata(&self.root)?.is_dir() {
            return Err(StoreError::Io(io::ErrorKind::NotADirectory));
        }
        let mut path = self.root.clone();
        for name in [account.domain(), account.local(), "new"] {
            let child = path.join(name);
            match fs::symlink_metadata(&child) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => return Ok(None),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            }
            // A file system that ignores case would answer for `Example.ORG` too.
            if check_names && !has_entry(&path, name)? {
                return Ok(None);
            }
            path = child;
        }
        Ok(Some(path))
    }

    /// Look through `new`. Memory is bounded by `known` and `limit`, however many entries there are.
    pub(super) fn scan(
        &self,
        account: &Account,
        known: &HashMap<&str, u64>,
        limit: usize,
    ) -> Result<Option<Found>, StoreError> {
        let Some(directory) = self.mailbox(account, true)? else {
            return Ok(None);
        };
        let mut found = Found {
            known: HashMap::new(),
            new: Vec::new(),
            more: false,
            orphans: 0,
            orphan_names: Vec::new(),
        };
        // The greatest of the oldest `limit` names is on top, to be given up for an older one.
        let mut oldest = BinaryHeap::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !is_message_name(&name) {
                continue;
            }
            // Neither call follows a link.
            let size = match entry.file_type().and_then(|t| {
                if t.is_file() {
                    entry.metadata().map(|m| Some(m.len()))
                } else {
                    Ok(None)
                }
            }) {
                Ok(Some(size)) => size,
                Ok(None) => continue,
                // Gone while we looked: as good as never there.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            if let Some(&sequence) = known.get(name.as_str()) {
                found.known.insert(sequence, size);
            } else if is_appended(&name) {
                found.orphans += 1;
                if found.orphan_names.len() < limit {
                    found.orphan_names.push(name);
                }
            } else {
                oldest.push((numbers(&name), name, size));
                if oldest.len() > limit {
                    oldest.pop();
                    found.more = true;
                }
            }
        }
        found.new = oldest
            .into_sorted_vec()
            .into_iter()
            .map(|(_, name, size)| (name, size))
            .collect();
        Ok(Some(found))
    }

    /// Octets of every file of the mailbox that has a message name: what was delivered and what `append` and
    /// `copy_to` made, listed or not, known to the state or not. Staged files are not messages yet and do not
    /// count. A mailbox that is not there holds nothing. One look at the directory; nothing is kept.
    pub(super) fn usage(&self, account: &Account, check_names: bool) -> Result<u64, StoreError> {
        let Some(directory) = self.mailbox(account, check_names)? else {
            return Ok(0);
        };
        let mut octets = 0_u64;
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if !entry.file_name().to_str().is_some_and(is_message_name) {
                continue;
            }
            // Neither call follows a link.
            match entry.file_type().and_then(|t| {
                if t.is_file() {
                    entry.metadata().map(|m| m.len())
                } else {
                    Ok(0)
                }
            }) {
                Ok(size) => octets = octets.saturating_add(size),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(octets)
    }

    /// A message, opened for reading. `check_names` is as for [`mailbox`](Self::mailbox).
    pub(super) fn read(
        &self,
        account: &Account,
        name: &str,
        check_names: bool,
    ) -> Result<File, StoreError> {
        let directory = self
            .mailbox(account, check_names)?
            .ok_or(StoreError::NoSuchMessage)?;
        open_regular(&directory.join(name))
    }

    /// Delete messages, and have the deletions on disk once for all of them. One that has gone already, or is
    /// no longer a regular file, is left be. When the mailbox itself cannot be reached that is an error: the
    /// messages may still be there, and come back. So is a failure to have the deletions on disk, which leaves
    /// them done.
    ///
    /// The answers are those of each name, in the order given.
    pub(super) fn delete_many(
        &self,
        account: &Account,
        names: &[&str],
        check_names: bool,
    ) -> Result<Vec<Result<(), StoreError>>, StoreError> {
        let directory = self
            .mailbox(account, check_names)?
            .ok_or(StoreError::Io(io::ErrorKind::NotFound))?;
        let mut removed = false;
        let answers = names
            .iter()
            .map(|name| {
                let path = directory.join(name);
                match fs::symlink_metadata(&path) {
                    Ok(metadata) if metadata.is_file() => {}
                    Ok(_) => return Ok(()),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                    Err(e) => return Err(e.into()),
                }
                match fs::remove_file(path) {
                    Ok(()) => {
                        removed = true;
                        Ok(())
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.into()),
                }
            })
            .collect();
        if removed {
            super::state::sync_directory(&directory)?;
        }
        Ok(answers)
    }
}

/// A message written aside in `new`, under a name that no reader takes for a message (it has a `~` and no
/// message name has), and not yet one. Dropped without [`publish`](Self::publish), it removes itself.
pub(super) struct Staged {
    directory: PathBuf,
    path: PathBuf,
    /// Octets written.
    pub(super) size: u64,
    armed: bool,
}

impl Staged {
    pub(super) fn directory(&self) -> &Path {
        &self.directory
    }

    /// Make it the message `name`, which no entry of the directory has. The file was made durable when it was
    /// written; this makes the new name durable, and nothing else is looked at after it.
    ///
    /// The link (or, where there are none, the rename) is the only moment a message appears, and it appears
    /// whole. A name that is taken is [`io::ErrorKind::AlreadyExists`], and nothing of the one that has it is
    /// touched.
    pub(super) fn publish(mut self, name: &str) -> Result<(), StoreError> {
        debug_assert!(is_message_name(name));
        #[cfg(test)]
        if super::probe::renames_fail() {
            return Err(StoreError::Io(io::ErrorKind::Other));
        }
        let target = self.directory.join(name);
        #[cfg(test)]
        super::probe::at_publish_window(&target);
        // The name is taken or made in one step, so that nobody else's file is replaced by this one in the
        // time between looking and acting: a hard link fails if the name exists, on Windows and on Unix alike,
        // where `rename` replaces whatever is there. The staged name is removed after; it is one no reader
        // takes for a message, and a failure to remove it leaves a file that a later sweep removes.
        match fs::hard_link(&self.path, &target) {
            Ok(()) => {
                let _ = fs::remove_file(&self.path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(StoreError::Io(io::ErrorKind::AlreadyExists));
            }
            // A file system with no hard links (FAT, some network shares). Looking first and then renaming
            // leaves the window that the link closes; nothing better exists there with what `std` offers.
            Err(_) => {
                match fs::symlink_metadata(&target) {
                    Ok(_) => return Err(StoreError::Io(io::ErrorKind::AlreadyExists)),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
                fs::rename(&self.path, &target)?;
            }
        }
        // From here the file is a message, and the caller has a record of it: whatever follows, the answer is
        // that it was stored. A caller told otherwise retries, and the message is there twice.
        self.armed = false;
        // The flushes below only make the rename durable. A failure of one (a scanner holding the file open on
        // Windows, a directory that cannot be flushed) is no failure of the append.
        let _ = Self::make_durable(&self.directory, &target);
        Ok(())
    }

    /// Have the new name on disk. Windows writes the rename's metadata when the renamed file is flushed; Unix
    /// when its directory is.
    fn make_durable(directory: &Path, target: &Path) -> Result<(), StoreError> {
        #[cfg(test)]
        if super::probe::post_rename_fails() {
            return Err(StoreError::Io(io::ErrorKind::Other));
        }
        #[cfg(windows)]
        {
            OpenOptions::new().write(true).open(target)?.sync_all()?;
            #[cfg(test)]
            super::probe::bump(|c| c.syncs += 1);
        }
        #[cfg(not(windows))]
        let _ = target;
        super::state::sync_directory(directory)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if self.armed {
            // A file that stays is ignored by every reader; the next stage under this name replaces it.
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Delivered {
    /// The `new` directory of an account, made if it is missing: this is the one place the crate makes
    /// anything in the delivery store, because a message appended to an account that has had no mail needs it.
    /// The directories get the writer's modes (`docs/store.md`: 0770, less the umask). One that is there and is
    /// a link, is not a directory, or is written in another case than the account's is refused.
    fn mailbox_for_write(&self, account: &Account) -> Result<PathBuf, StoreError> {
        if !fs::metadata(&self.root)?.is_dir() {
            return Err(StoreError::Io(io::ErrorKind::NotADirectory));
        }
        let mut path = self.root.clone();
        for name in [account.domain(), account.local(), "new"] {
            let child = path.join(name);
            match fs::symlink_metadata(&child) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => return Err(StoreError::Io(io::ErrorKind::NotADirectory)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    #[allow(unused_mut)]
                    let mut builder = fs::DirBuilder::new();
                    #[cfg(unix)]
                    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o770);
                    match builder.create(&child) {
                        Ok(()) => super::state::sync_directory(&path)?,
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(e.into()),
                    }
                    // Not a link someone put there in the meantime.
                    if !fs::symlink_metadata(&child)?.is_dir() {
                        return Err(StoreError::Io(io::ErrorKind::NotADirectory));
                    }
                }
                Err(e) => return Err(e.into()),
            }
            // A file system that ignores case would answer for `Example.ORG` too.
            if !has_entry(&path, name)? {
                return Err(StoreError::Io(io::ErrorKind::AlreadyExists));
            }
            path = child;
        }
        Ok(path)
    }

    /// Read `source` to its end into a new file in the account's `new`, under a name that is no message's, and
    /// make it durable. At most `max` octets: one more read tells whether there is a further octet, and
    /// [`StoreError::TooLarge`] is the answer to that. With `reject_nul` a NUL octet is
    /// [`StoreError::InvalidMessage`]. Whatever goes wrong, nothing is left.
    ///
    /// `tag` is unique among the calls of this process. With `sweep` the directory is first cleared of staged
    /// files that a crash left, those older than [`STALE_AFTER`] at that time.
    pub(super) fn stage(
        &self,
        account: &Account,
        source: &mut dyn Read,
        max: u64,
        reject_nul: bool,
        tag: u64,
        sweep: Option<SystemTime>,
    ) -> Result<Staged, StoreError> {
        let directory = self.mailbox_for_write(account)?;
        #[cfg(test)]
        super::probe::note_stage_max(max);
        if let Some(now) = sweep {
            // Housekeeping: a failure to list or remove is no failure of the write.
            let _ = sweep_stale(&directory, now, STALE_AFTER);
        }
        // A name no other writer has: the name holds the time, this process, and a number drawn from the
        // system's random keys, so that two stores over one delivery store (or two processes whose pids are
        // the same in their own namespaces) do not meet. The file is made only if there is none by that name,
        // and a name that exists is never removed: it may be another writer's live file.
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o640);
        let mut attempt = 0_u32;
        let (path, mut file) = loop {
            let path = directory.join(staging_name(tag, attempt));
            match options.open(&path) {
                Ok(file) => break (path, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < STAGE_TRIES => {
                    attempt += 1;
                }
                Err(e) => return Err(e.into()),
            }
        };
        let mut staged = Staged {
            directory,
            path,
            size: 0,
            armed: true,
        };
        let mut buffer = vec![0_u8; 64 * 1024];
        let mut interrupted = 0_u32;
        loop {
            // At most one octet more than `max` is asked for: that one says there is a further octet.
            let remaining = max.saturating_sub(staged.size).saturating_add(1);
            let want = buffer
                .len()
                .min(usize::try_from(remaining).unwrap_or(usize::MAX));
            let read = match source.read(&mut buffer[..want]) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    // A reader that is interrupted for ever is not read for ever.
                    interrupted += 1;
                    if interrupted > MAX_INTERRUPTS {
                        return Err(e.into());
                    }
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            interrupted = 0;
            // A reader that says it gave more than the room it was given is lying; trusting it would slice
            // past what was asked for.
            if read > want {
                return Err(StoreError::Io(io::ErrorKind::InvalidData));
            }
            let chunk = &buffer[..read];
            staged.size += read as u64;
            if staged.size > max {
                return Err(StoreError::TooLarge);
            }
            if reject_nul && chunk.contains(&0) {
                return Err(StoreError::InvalidMessage);
            }
            file.write_all(chunk)?;
        }
        file.sync_all()?;
        #[cfg(test)]
        super::probe::bump(|c| c.syncs += 1);
        Ok(staged)
    }

    /// Whether `directory` has no entry of this name, a link or a directory included.
    pub(super) fn name_is_free(directory: &Path, name: &str) -> Result<bool, StoreError> {
        match fs::symlink_metadata(directory.join(name)) {
            Ok(_) => Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(e) => Err(e.into()),
        }
    }
}

/// Whether `directory` has an entry of exactly this name.
fn has_entry(directory: &Path, name: &str) -> Result<bool, StoreError> {
    #[cfg(test)]
    super::probe::bump(|c| c.listings += 1);
    for entry in fs::read_dir(directory)? {
        if entry?.file_name() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Open a regular file without following a link, also one put there since it was listed.
fn open_regular(path: &Path) -> Result<File, StoreError> {
    let gone = |e: io::Error| {
        if e.kind() == io::ErrorKind::NotFound {
            StoreError::NoSuchMessage
        } else {
            e.into()
        }
    };
    let before = fs::symlink_metadata(path).map_err(gone)?;
    if !before.is_file() {
        return Err(StoreError::NoSuchMessage);
    }
    let file = open_no_follow(path).map_err(gone)?;
    if !is_the_same_file(&before, &file.metadata()?) {
        return Err(StoreError::NoSuchMessage);
    }
    Ok(file)
}

fn open_no_follow(path: &Path) -> io::Result<File> {
    #[allow(unused_mut)]
    let mut options = OpenOptions::new();
    options.read(true);
    // FILE_FLAG_OPEN_REPARSE_POINT: a link is opened as itself, which the check after it sees.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0020_0000);
    options.open(path)
}

/// Whether what was opened is the regular file that was looked at.
fn is_the_same_file(before: &fs::Metadata, opened: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (before.dev(), before.ino()) != (opened.dev(), opened.ino()) {
            return false;
        }
    }
    let _ = before;
    opened.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_pattern() {
        for good in [
            "000000000001.000000000.1.0",
            "1700000000000000000000000.123456789.4294967295.18446744073709551616",
        ] {
            assert!(is_message_name(good), "{good}");
        }
        for bad in [
            "",
            "00000000001.000000000.1.0",
            "000000000001.00000000.1.0",
            "000000000001.0000000000.1.0",
            "000000000001.000000000.1",
            "000000000001.000000000.1.0.1",
            "000000000001.000000000..0",
            "000000000001.000000000.1.",
            "000000000001.000000000.1.0 ",
            "000000000001.000000000.1.a",
            "000000000001.000000000.-1.0",
            "000000000001.000000000.1.0:x",
        ] {
            assert!(!is_message_name(bad), "{bad}");
        }
        let long = format!("{}.000000000.1.0", "1".repeat(300));
        assert!(!is_message_name(&long));
    }

    /// Names beyond the limit are dropped as they are seen, not gathered and cut down afterwards.
    #[test]
    fn a_scan_holds_no_more_new_names_than_asked_for() {
        let dir = scratch("scan");
        let new = dir.join("example.org").join("ada").join("new");
        fs::create_dir_all(&new).unwrap();
        for seconds in [5, 3, 1, 4, 2] {
            fs::write(new.join(format!("{seconds:012}.000000000.1.0")), b"x").unwrap();
        }
        let account = Account::new("ada", "example.org").unwrap();
        let store = Delivered::open(&dir).unwrap();
        let found = store.scan(&account, &HashMap::new(), 2).unwrap().unwrap();
        let names: Vec<_> = found.new.iter().map(|(name, _)| &name[..12]).collect();
        assert_eq!(names, ["000000000001", "000000000002"]);
        assert!(found.more);
        fs::remove_dir_all(dir).unwrap();
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mxkit-host-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What is opened must be a regular file, whatever the look before it said.
    #[test]
    fn only_a_regular_file_is_accepted_as_opened() {
        let dir = scratch("kind");
        let directory = fs::symlink_metadata(&dir).unwrap();
        assert!(!is_the_same_file(&directory, &directory));
        fs::remove_dir_all(dir).unwrap();
    }

    /// The guard against a link put in place between the look and the open.
    #[cfg(unix)]
    #[test]
    fn a_link_put_in_place_of_a_file_is_not_followed() {
        let dir = scratch("swap");
        let (a, b, link) = (dir.join("a"), dir.join("b"), dir.join("link"));
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        std::os::unix::fs::symlink(&b, &link).unwrap();
        let looked = fs::symlink_metadata(&a).unwrap();
        // What a followed link would open.
        let followed = open_no_follow(&link).unwrap().metadata().unwrap();
        assert!(!is_the_same_file(&looked, &followed));
        let same = open_no_follow(&a).unwrap().metadata().unwrap();
        assert!(is_the_same_file(&looked, &same));
        assert!(matches!(
            open_regular(&link),
            Err(StoreError::NoSuchMessage)
        ));
        fs::remove_dir_all(dir).unwrap();
    }

    /// On Windows the link itself is opened, and is not a regular file. A file link needs a privilege to make;
    /// a junction, which is a reparse point too, does not, but opening any directory needs one more flag.
    #[cfg(windows)]
    #[test]
    fn a_link_put_in_place_of_a_file_is_not_followed() {
        let dir = scratch("swap");
        fs::write(dir.join("a"), b"a").unwrap();
        let file = open_no_follow(&dir.join("a")).unwrap();
        let looked = fs::symlink_metadata(dir.join("a")).unwrap();
        assert!(is_the_same_file(&looked, &file.metadata().unwrap()));

        fs::create_dir_all(dir.join("target")).unwrap();
        let link = dir.join("link");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(dir.join("target"))
            .output()
            .unwrap();
        assert!(made.status.success());
        assert!(matches!(
            open_regular(&link),
            Err(StoreError::NoSuchMessage)
        ));
        fs::remove_dir(link).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
