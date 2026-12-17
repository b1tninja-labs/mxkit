//! What a reader did with an account's mail, in one file of the state directory.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::delivered::is_message_name;
use crate::{Account, Flags, Folder, MessageId, StoreError};

const HEADING: &str = "mxkit-mailstore 1";
/// Above the largest state the ceilings allow.
const MAX_STATE: u64 = 128 << 20;

pub(super) struct FolderState {
    /// Also what messages name their folder by: no two folders of an account ever share it.
    pub(super) validity: u32,
    pub(super) uid_next: u32,
    pub(super) name: Folder,
}

pub(super) struct Record {
    pub(super) sequence: u64,
    pub(super) folder: u32,
    pub(super) uid: u32,
    pub(super) flags: Flags,
    /// The name in the delivery store.
    pub(super) file: String,
}

pub(super) struct State {
    epoch: u64,
    next_sequence: u64,
    last_validity: u32,
    /// The inbox first.
    pub(super) folders: Vec<FolderState>,
    pub(super) messages: Vec<Record>,
}

impl State {
    fn new() -> Result<Self, StoreError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let mut state = Self {
            epoch: u64::try_from(now.as_nanos()).unwrap_or(u64::MAX),
            next_sequence: 1,
            last_validity: 0,
            folders: Vec::new(),
            messages: Vec::new(),
        };
        state.add_folder(Folder::inbox())?;
        Ok(state)
    }

    pub(super) fn add_folder(&mut self, name: Folder) -> Result<(), StoreError> {
        // The time, as RFC 9051 section 2.3.1.1 suggests, and always more than the last one given.
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u32::try_from(d.as_secs()).unwrap_or(u32::MAX));
        let next = self.last_validity.checked_add(1);
        self.last_validity = now.max(next.ok_or(StoreError::Exhausted)?);
        self.folders.push(FolderState {
            validity: self.last_validity,
            uid_next: 1,
            name,
        });
        Ok(())
    }

    /// Where the folder of this name is.
    pub(super) fn folder(&self, name: &Folder) -> Result<usize, StoreError> {
        self.folders
            .iter()
            .position(|f| f.name == *name)
            .ok_or(StoreError::NoSuchFolder)
    }

    pub(super) fn inbox_validity(&self) -> u32 {
        self.folders[0].validity
    }

    pub(super) fn id(&self, record: &Record) -> MessageId {
        MessageId {
            epoch: self.epoch,
            sequence: record.sequence,
        }
    }

    pub(super) fn find(&self, id: MessageId) -> Result<usize, StoreError> {
        self.messages
            .iter()
            .position(|m| self.id(m) == id)
            .ok_or(StoreError::NoSuchMessage)
    }

    pub(super) fn files(&self) -> HashMap<&str, u64> {
        self.messages
            .iter()
            .map(|m| (m.file.as_str(), m.sequence))
            .collect()
    }

    /// Keep the records `keep` accepts, and say whether any went.
    pub(super) fn retain(&mut self, keep: impl Fn(&Record) -> bool) -> bool {
        let before = self.messages.len();
        self.messages.retain(|m| keep(m));
        self.messages.len() != before
    }

    pub(super) fn next_uid(&mut self, folder: usize) -> Result<u32, StoreError> {
        let uid = self.folders[folder].uid_next;
        self.folders[folder].uid_next = uid.checked_add(1).ok_or(StoreError::Exhausted)?;
        Ok(uid)
    }

    /// A message newly seen in the store, which goes to the inbox. Returns its sequence number.
    pub(super) fn add(&mut self, file: String) -> Result<u64, StoreError> {
        let sequence = self.next_sequence;
        self.next_sequence = sequence.checked_add(1).ok_or(StoreError::Exhausted)?;
        let uid = self.next_uid(0)?;
        self.messages.push(Record {
            sequence,
            folder: self.inbox_validity(),
            uid,
            flags: Flags::NONE,
            file,
        });
        Ok(sequence)
    }

    fn write(&self) -> String {
        let mut out = format!(
            "{HEADING}\n{:x} {} {}\n",
            self.epoch, self.next_sequence, self.last_validity
        );
        // Writing to a String does not fail.
        for f in &self.folders {
            let _ = writeln!(out, "f {} {} {}", f.validity, f.uid_next, f.name.name());
        }
        for m in &self.messages {
            let _ = writeln!(
                out,
                "m {} {} {} {} {}",
                m.sequence,
                m.folder,
                m.uid,
                m.flags.bits(),
                m.file
            );
        }
        out.push_str("end\n");
        out
    }

    /// `None` for anything [`write`](Self::write) does not make, and for state that would give an identifier
    /// twice.
    fn read(text: &str) -> Option<Self> {
        let mut lines = text.strip_suffix("\nend\n")?.split('\n');
        if lines.next()? != HEADING {
            return None;
        }
        let mut head = lines.next()?.split(' ');
        let mut state = Self {
            epoch: u64::from_str_radix(head.next()?, 16).ok()?,
            next_sequence: head.next()?.parse().ok()?,
            last_validity: head.next()?.parse().ok()?,
            folders: Vec::new(),
            messages: Vec::new(),
        };
        let mut next_uids = HashMap::new();
        let mut names = HashSet::new();
        let (mut sequences, mut uids, mut files) = (HashSet::new(), HashSet::new(), HashSet::new());
        for line in lines {
            let (kind, rest) = line.split_once(' ')?;
            match kind {
                "f" => {
                    let mut parts = rest.splitn(3, ' ');
                    let validity: u32 = parts.next()?.parse().ok()?;
                    let uid_next: u32 = parts.next()?.parse().ok()?;
                    let name = Folder::new(parts.next()?).ok()?;
                    if validity > state.last_validity
                        || next_uids.insert(validity, uid_next).is_some()
                        || !names.insert(name.clone())
                    {
                        return None;
                    }
                    state.folders.push(FolderState {
                        validity,
                        uid_next,
                        name,
                    });
                }
                "m" => {
                    let mut parts = rest.split(' ');
                    let record = Record {
                        sequence: parts.next()?.parse().ok()?,
                        folder: parts.next()?.parse().ok()?,
                        uid: parts.next()?.parse().ok()?,
                        flags: Flags::from_bits(parts.next()?.parse().ok()?)?,
                        file: parts.next()?.to_owned(),
                    };
                    if parts.next().is_some()
                        || record.sequence >= state.next_sequence
                        || record.uid >= *next_uids.get(&record.folder)?
                        || !is_message_name(&record.file)
                        || !sequences.insert(record.sequence)
                        || !uids.insert((record.folder, record.uid))
                        || !files.insert(record.file.clone())
                    {
                        return None;
                    }
                    state.messages.push(record);
                }
                _ => return None,
            }
        }
        (state.folders.first()?.name == Folder::inbox()).then_some(state)
    }
}

/// The state directory, held by one store at a time.
pub(super) struct StateDir {
    root: PathBuf,
    _lock: DirectoryLock,
}

impl StateDir {
    pub(super) fn open(path: &Path, store: &Path) -> Result<Self, StoreError> {
        let path = std::path::absolute(path)?;
        // What `..` after a missing or linked directory would name is not what gets checked below.
        if path.components().any(|c| c == Component::ParentDir) {
            return Err(StoreError::Io(io::ErrorKind::InvalidInput));
        }
        // Before anything is made: nothing may be created in the store.
        for ancestor in path.ancestors() {
            match fs::canonicalize(ancestor) {
                Ok(real) if real.starts_with(store) => return Err(StoreError::Overlap),
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        private_directory_builder().recursive(true).create(&path)?;
        let root = super::real_directory(&path)?;
        if root.starts_with(store) || store.starts_with(&root) {
            return Err(StoreError::Overlap);
        }
        let lock = DirectoryLock::take(&root)?;
        Ok(Self { root, _lock: lock })
    }

    /// The account's directory, made if missing.
    fn account(&self, account: &Account) -> Result<PathBuf, StoreError> {
        let mut path = self.root.clone();
        for name in [account.domain(), account.local()] {
            let parent = path.clone();
            path.push(name);
            match private_directory_builder().create(&path) {
                Ok(()) => sync_directory(&parent)?,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            if !fs::symlink_metadata(&path)?.is_dir() {
                return Err(StoreError::NotADirectory);
            }
        }
        Ok(path)
    }

    /// The account's state. A new one is saved before it is returned, so that what it gives out lasts.
    pub(super) fn load(&self, account: &Account) -> Result<State, StoreError> {
        let path = self.account(account)?.join("state");
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return Err(StoreError::CorruptState),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let state = State::new()?;
                self.save(account, &state)?;
                return Ok(state);
            }
            Err(e) => return Err(e.into()),
        }
        #[cfg(test)]
        {
            super::probe::bump(|c| c.state_reads += 1);
            super::probe::at_read(account.local());
        }
        let octets = read_bounded(&path, MAX_STATE)?;
        std::str::from_utf8(&octets)
            .ok()
            .and_then(State::read)
            .ok_or(StoreError::CorruptState)
    }

    /// Replace the account's state file in one step, and have it on disk on return.
    pub(super) fn save(&self, account: &Account, state: &State) -> Result<(), StoreError> {
        #[cfg(test)]
        {
            if super::probe::saves_fail() {
                return Err(StoreError::Io(io::ErrorKind::Other));
            }
            super::probe::bump(|c| c.state_saves += 1);
        }
        let directory = self.account(account)?;
        let (new, path) = (directory.join("state.new"), directory.join("state"));
        // Left by a crash, or put there by someone: not to be written through.
        match fs::remove_file(&new) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let mut file = private_file_options()
            .write(true)
            .create_new(true)
            .open(&new)?;
        file.write_all(state.write().as_bytes())?;
        file.sync_all()?;
        #[cfg(test)]
        super::probe::bump(|c| c.syncs += 1);
        drop(file);
        fs::rename(&new, &path)?;
        // Windows writes the rename's metadata when the renamed file is flushed.
        #[cfg(windows)]
        {
            OpenOptions::new().write(true).open(&path)?.sync_all()?;
            #[cfg(test)]
            super::probe::bump(|c| c.syncs += 1);
        }
        sync_directory(&directory)
    }
}

/// The whole of a state file, which may not be longer than `max` octets.
fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>, StoreError> {
    let mut octets = Vec::new();
    File::open(path)?.take(max + 1).read_to_end(&mut octets)?;
    if octets.len() as u64 > max {
        return Err(StoreError::CorruptState);
    }
    Ok(octets)
}

/// Have the entries of a directory on disk. A file system that answers that it cannot is taken as it is.
#[cfg(unix)]
pub(super) fn sync_directory(directory: &Path) -> Result<(), StoreError> {
    #[cfg(test)]
    super::probe::bump(|c| c.syncs += 1);
    match File::open(directory)?.sync_all() {
        Err(e)
            if !matches!(
                e.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Err(e.into())
        }
        _ => Ok(()),
    }
}

/// Windows offers nothing for this that `std` reaches; a renamed file is flushed again instead.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
pub(super) fn sync_directory(_directory: &Path) -> Result<(), StoreError> {
    #[cfg(test)]
    super::probe::bump(|c| c.syncs += 1);
    Ok(())
}

fn private_directory_builder() -> fs::DirBuilder {
    #[allow(unused_mut)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

fn private_file_options() -> OpenOptions {
    #[allow(unused_mut)]
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// The name of the lock file in the state directory. No address can spell it: `~` is outside what an account's
/// parts may hold, so no account's directory can be this entry. (Until this name, the file was `lock`, which an
/// account in a domain of that name collided with.)
///
/// It means one thing only: the file a kernel lock is taken on. Its existence says nothing.
const LOCK_NAME: &str = "~lock";

/// The file of a build without a kernel lock, whose existence is the lock. It is not [`LOCK_NAME`] on purpose:
/// a file of one meaning must never be read as the other. A leftover `~lock` (every kernel-lock build leaves one)
/// cannot block a build that trusts existence, and a leftover of this one cannot block a kernel-lock build for
/// good, since that build only honours it while it is proved to be held (see [`proof_is_live`]).
#[cfg(unix)]
const EXISTENCE_LOCK_NAME: &str = "~lock.create";

/// What a process that holds [`EXISTENCE_LOCK_NAME`] writes into it: its process number and, where the system
/// tells (Linux, `/proc`), the time that process started, which together name one process for ever.
/// `-` where there is no start time to give.
#[cfg(unix)]
#[allow(dead_code)] // Written by the build without a kernel lock; tested in every build.
fn proof_of_holding() -> String {
    let pid = std::process::id();
    let start = start_time(pid).map_or_else(|| "-".to_owned(), |t| t.to_string());
    format!("{pid} {start}\n")
}

/// Whether the text of a file [`EXISTENCE_LOCK_NAME`] shows a process that is running now. Only where it can be
/// proved: a process number reused by another program has another start time, and a file with no start time,
/// or on a system that does not tell, proves nothing. A file that proves nothing is not a lock: otherwise one
/// left by a crash would block for good.
#[cfg(unix)]
#[allow(dead_code)] // Used by the build with a kernel lock; tested in every build.
fn proof_is_live(text: &str) -> bool {
    let mut parts = text.split_whitespace();
    let (Some(pid), Some(start), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let (Ok(pid), Ok(start)) = (pid.parse::<u32>(), start.parse::<u64>()) else {
        return false;
    };
    start_time(pid) == Some(start)
}

/// The time process `pid` started, in the unit of `/proc/<pid>/stat` field 22, on Linux.
#[cfg(target_os = "linux")]
fn start_time(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name of the program is in parentheses and may hold anything, spaces and parentheses too.
    let after = &stat[stat.rfind(')')? + 1..];
    // Fields from the 3rd on; the 22nd is the 20th of these.
    after.split_whitespace().nth(19)?.parse().ok()
}

#[cfg(all(unix, not(target_os = "linux")))]
fn start_time(_pid: u32) -> Option<u64> {
    None
}

/// What keeps a second store out of a state directory.
///
/// Where the kernel does it, the kernel's own "gone with the process" is what holds it, and the file
/// [`LOCK_NAME`] is only where it is held: its existence, and what it holds, never decide anything, so a file
/// left by a crash, a kill or a power cut does not block the next start, and no process removes one that another
/// process may be using.
///
/// - Windows opens the file with no sharing, which the system gives up when the process ends.
/// - Elsewhere a compiler whose `std` has `File::try_lock` (Rust 1.89 and later; the minimum Rust version of
///   this workspace is lower, so `build.rs` decides) takes an advisory lock on it, which the kernel drops with
///   the process. Advisory locks bind those that ask, and every `DirMailStore` does; they may not hold over
///   some network file systems, where the state directory should not be.
/// - Built with an older compiler on Unix there is only the existence of [`EXISTENCE_LOCK_NAME`], which a crash
///   leaves behind for the operator to remove.
///
/// **Two builds over one directory** are not kept apart by the older one: it cannot see a kernel lock, and the
/// two files are not the same file. The newer one (Linux) refuses a directory whose existence-lock file shows a
/// process that is running, and ignores any other. `mxkit_host::STATE_LOCK_RELEASED_BY_KERNEL` says which a
/// build is.
struct DirectoryLock {
    #[cfg(any(windows, std_file_lock))]
    _file: File,
    #[cfg(all(unix, not(std_file_lock)))]
    path: PathBuf,
}

impl DirectoryLock {
    #[cfg(windows)]
    fn take(root: &Path) -> Result<Self, StoreError> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
        match options.open(root.join(LOCK_NAME)) {
            Ok(file) => Ok(Self { _file: file }),
            // ERROR_SHARING_VIOLATION.
            Err(e) if e.raw_os_error() == Some(32) => Err(StoreError::StateInUse),
            Err(e) => Err(e.into()),
        }
    }

    #[cfg(all(not(windows), std_file_lock))]
    #[allow(clippy::incompatible_msrv)] // Only built where `build.rs` found a compiler that has it.
    fn take(root: &Path) -> Result<Self, StoreError> {
        use std::fs::TryLockError;

        let file = private_file_options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(LOCK_NAME))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(StoreError::StateInUse),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
        // A build without the kernel lock that is running now holds the directory by another file.
        if let Ok(left) = read_bounded(&root.join(EXISTENCE_LOCK_NAME), 64) {
            if std::str::from_utf8(&left).is_ok_and(proof_is_live) {
                return Err(StoreError::StateInUse);
            }
        }
        Ok(Self { _file: file })
    }

    #[cfg(all(unix, not(std_file_lock)))]
    fn take(root: &Path) -> Result<Self, StoreError> {
        let path = root.join(EXISTENCE_LOCK_NAME);
        match private_file_options()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                // Without it the file only says that someone holds the directory, which is all it ever did.
                let _ = file.write_all(proof_of_holding().as_bytes());
                Ok(Self { path })
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(StoreError::StateInUse),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(all(unix, not(std_file_lock)))]
impl Drop for DirectoryLock {
    fn drop(&mut self) {
        // Left behind it only asks the operator to remove it.
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_file_is_read_up_to_its_bound() {
        let path = std::env::temp_dir().join(format!("mxkit-host-bound-{}", std::process::id()));
        fs::write(&path, b"12345").unwrap();
        assert_eq!(read_bounded(&path, 5).unwrap(), b"12345");
        assert_eq!(read_bounded(&path, 4), Err(StoreError::CorruptState));
        fs::remove_file(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_proof_of_holding_is_live_only_when_it_names_a_running_process() {
        let own = proof_of_holding();
        assert!(own.ends_with('\n'));
        // Where the system tells a start time, the process that wrote it is proved to be there.
        #[cfg(target_os = "linux")]
        assert!(proof_is_live(&own), "{own:?}");
        #[cfg(not(target_os = "linux"))]
        assert!(!proof_is_live(&own));

        let pid = std::process::id();
        for not_proof in [
            "".to_owned(),
            "garbage".to_owned(),
            format!("{pid} -"),
            format!("{pid}"),
            format!("{pid} 1 2"),
            format!("{pid} 18446744073709551615"),
            // A number reused by another program has another start time.
            format!("{pid} 0"),
            // No process has this number.
            "4294967295 5".to_owned(),
            "-1 5".to_owned(),
        ] {
            assert!(!proof_is_live(&not_proof), "{not_proof:?}");
        }
    }
}
