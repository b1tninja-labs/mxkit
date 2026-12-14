//! A [`MailStore`] over the delivery store of `smtpkit`'s `docs/store.md`.
//!
//! In the delivery store it lists `<domain>/<local>/new`, reads regular files there whose names the contract
//! gives, and deletes them; it creates, renames and changes nothing, follows no link or junction, and never
//! looks into `tmp`. What a reader does with mail (folders, flags, identifiers) is in the state directory,
//! one file for each account.

mod delivered;
mod state;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{Account, Flags, Folder, Listing, MailStore, Maildrop, Message, MessageId, StoreError};
use delivered::Delivered;
use state::{Record, State, StateDir};

/// The most messages of one account a store can be told to list.
pub const MAX_MESSAGES_CEILING: usize = 200_000;

/// The most folders of one account a store can be told to keep, the inbox included.
const MAX_FOLDERS_CEILING: usize = 1000;

/// Bounds on what is held for one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most messages listed, all folders together, at most [`MAX_MESSAGES_CEILING`]. The oldest names are
    /// listed; [`Listing::more`] says when there are others.
    pub max_messages: usize,
    /// Most folders, the inbox included, at most 1000.
    pub max_folders: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_messages: 20_000,
            max_folders: 100,
        }
    }
}

struct Inner {
    store: Delivered,
    state: StateDir,
    limits: Limits,
    /// The maildrops locked. Holding the mutex also makes one operation at a time read and write state.
    locked: Mutex<HashSet<Account>>,
}

/// The delivery store, read through a state directory of its own.
///
/// One state directory belongs to one `DirMailStore` at a time, in one process: identifiers would otherwise be
/// given twice. On Windows the system releases the directory when the process ends. Elsewhere the file `lock`
/// in it stays after a crash, and the operator removes it once no server is running.
#[derive(Clone)]
pub struct DirMailStore(Arc<Inner>);

impl fmt::Debug for DirMailStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirMailStore")
            .field("limits", &self.0.limits)
            .finish_non_exhaustive()
    }
}

impl DirMailStore {
    /// Open the delivery store at `store`, which must exist, with its state kept in `state`, which is made if
    /// missing. Either may be a link the operator made; both are resolved once, here. Where the system does not
    /// resolve `..` by name, `state` may not hold it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Overlap`], [`StoreError::StateInUse`], or [`StoreError::Io`] when a directory is missing or
    /// cannot be used.
    pub fn open(store: impl AsRef<Path>, state: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::with_limits(store, state, Limits::default())
    }

    /// [`open`](Self::open) with other limits than the default ones.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    pub fn with_limits(
        store: impl AsRef<Path>,
        state: impl AsRef<Path>,
        limits: Limits,
    ) -> Result<Self, StoreError> {
        let store = Delivered::open(store.as_ref())?;
        let state = StateDir::open(state.as_ref(), store.root())?;
        let limits = Limits {
            max_messages: limits.max_messages.min(MAX_MESSAGES_CEILING),
            max_folders: limits.max_folders.min(MAX_FOLDERS_CEILING),
        };
        Ok(Self(Arc::new(Inner {
            store,
            state,
            limits,
            locked: Mutex::new(HashSet::new()),
        })))
    }
}

/// What a scan of the delivery store found of the messages in the state.
struct Scan {
    /// Sizes by sequence number. A message of the state that is not here is not in the store now.
    sizes: HashMap<u64, u64>,
    more: bool,
}

impl Inner {
    fn guard(&self) -> MutexGuard<'_, HashSet<Account>> {
        // State is read from disk for each operation, so a panic elsewhere leaves nothing half done here.
        self.locked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Bring the state up to date with what is delivered, and save it if that changed it.
    fn scan(&self, account: &Account, state: &mut State) -> Result<Scan, StoreError> {
        let found = self
            .store
            .scan(account, &state.files(), self.limits.max_messages)?;
        let Some(found) = found else {
            // No such mailbox: no mail now. What is known of it is kept, should the directory come back.
            return Ok(Scan {
                sizes: HashMap::new(),
                more: false,
            });
        };
        let mut changed = state.retain(|record| found.known.contains_key(&record.sequence));
        let mut sizes = found.known;
        let room = self
            .limits
            .max_messages
            .saturating_sub(state.messages.len());
        let more = found.more || found.new.len() > room;
        for (file, size) in found.new.into_iter().take(room) {
            sizes.insert(state.add(file)?, size);
            changed = true;
        }
        if changed {
            self.state.save(account, state)?;
        }
        Ok(Scan { sizes, more })
    }

    /// Delete a message for one who holds the lock (`holder`) or one who does not.
    fn delete(&self, account: &Account, id: MessageId, holder: bool) -> Result<(), StoreError> {
        let locked = self.guard();
        let mut state = self.state.load(account)?;
        let at = state.find(id)?;
        let in_inbox = state.messages[at].folder == state.inbox_validity();
        if holder && !in_inbox {
            return Err(StoreError::NoSuchMessage);
        }
        if !holder && in_inbox && locked.contains(account) {
            return Err(StoreError::Locked);
        }
        self.store.delete(account, &state.messages[at].file)?;
        state.messages.remove(at);
        self.state.save(account, &state)
    }
}

impl MailStore for DirMailStore {
    fn folders(&self, account: &Account) -> Result<Vec<Folder>, StoreError> {
        let _locked = self.0.guard();
        let state = self.0.state.load(account)?;
        Ok(state.folders.iter().map(|f| f.name.clone()).collect())
    }

    fn create_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError> {
        let _locked = self.0.guard();
        let mut state = self.0.state.load(account)?;
        if state.folder(folder).is_ok() {
            return Err(StoreError::FolderExists);
        }
        if state.folders.len() >= self.0.limits.max_folders {
            return Err(StoreError::TooManyFolders);
        }
        state.add_folder(folder.clone())?;
        self.0.state.save(account, &state)
    }

    fn remove_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError> {
        let _locked = self.0.guard();
        if *folder == Folder::inbox() {
            return Err(StoreError::InvalidFolder);
        }
        let mut state = self.0.state.load(account)?;
        // A message that has left the store does not keep its folder.
        self.0.scan(account, &mut state)?;
        let at = state.folder(folder)?;
        let validity = state.folders[at].validity;
        if state.messages.iter().any(|m| m.folder == validity) {
            return Err(StoreError::FolderNotEmpty);
        }
        state.folders.remove(at);
        self.0.state.save(account, &state)
    }

    fn list(&self, account: &Account, folder: &Folder) -> Result<Listing, StoreError> {
        let _locked = self.0.guard();
        let mut state = self.0.state.load(account)?;
        let at = state.folder(folder)?;
        let scan = self.0.scan(account, &mut state)?;
        let folder = &state.folders[at];
        let mut messages: Vec<Message> = state
            .messages
            .iter()
            .filter(|m| m.folder == folder.validity)
            .filter_map(|m: &Record| {
                Some(Message {
                    id: state.id(m),
                    uid: m.uid,
                    size: *scan.sizes.get(&m.sequence)?,
                    arrived: delivered::arrival(&m.file),
                    flags: m.flags,
                })
            })
            .collect();
        messages.sort_unstable_by_key(|m| m.uid);
        Ok(Listing {
            uid_validity: folder.validity,
            uid_next: folder.uid_next,
            messages,
            more: scan.more,
        })
    }

    fn open(&self, account: &Account, id: MessageId) -> Result<Box<dyn Read + Send>, StoreError> {
        let _locked = self.0.guard();
        let state = self.0.state.load(account)?;
        let at = state.find(id)?;
        let file = self.0.store.read(account, &state.messages[at].file)?;
        Ok(Box::new(file))
    }

    fn update_flags(
        &self,
        account: &Account,
        id: MessageId,
        add: Flags,
        remove: Flags,
    ) -> Result<Flags, StoreError> {
        let _locked = self.0.guard();
        let mut state = self.0.state.load(account)?;
        let at = state.find(id)?;
        let flags = (state.messages[at].flags | add).without(remove);
        if flags != state.messages[at].flags {
            state.messages[at].flags = flags;
            self.0.state.save(account, &state)?;
        }
        Ok(flags)
    }

    fn move_to(
        &self,
        account: &Account,
        id: MessageId,
        folder: &Folder,
    ) -> Result<u32, StoreError> {
        let locked = self.0.guard();
        let mut state = self.0.state.load(account)?;
        let at = state.find(id)?;
        let to = state.folder(folder)?;
        let from = state.messages[at].folder;
        if from == state.folders[to].validity {
            return Ok(state.messages[at].uid);
        }
        if from == state.inbox_validity() && locked.contains(account) {
            return Err(StoreError::Locked);
        }
        let uid = state.next_uid(to)?;
        state.messages[at].folder = state.folders[to].validity;
        state.messages[at].uid = uid;
        self.0.state.save(account, &state)?;
        Ok(uid)
    }

    fn remove(&self, account: &Account, id: MessageId) -> Result<(), StoreError> {
        self.0.delete(account, id, false)
    }

    fn lock_maildrop(&self, account: &Account) -> Result<Box<dyn Maildrop>, StoreError> {
        if !self.0.guard().insert(account.clone()) {
            return Err(StoreError::Locked);
        }
        Ok(Box::new(Lock {
            inner: Arc::clone(&self.0),
            account: account.clone(),
        }))
    }
}

struct Lock {
    inner: Arc<Inner>,
    account: Account,
}

impl Maildrop for Lock {
    fn remove(&mut self, id: MessageId) -> Result<(), StoreError> {
        self.inner.delete(&self.account, id, true)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        self.inner.guard().remove(&self.account);
    }
}

/// `path` as the file system knows it, or the error for one that is not a directory.
fn real_directory(path: &Path) -> Result<PathBuf, StoreError> {
    let path = std::fs::canonicalize(path)?;
    if std::fs::metadata(&path)?.is_dir() {
        Ok(path)
    } else {
        Err(StoreError::Io(std::io::ErrorKind::NotADirectory))
    }
}
