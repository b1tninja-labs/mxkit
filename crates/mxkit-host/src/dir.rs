//! A [`MailStore`] over the delivery store of `smtpkit`'s `docs/store.md`.
//!
//! In the delivery store it lists `<domain>/<local>/new`, reads regular files there whose names the contract
//! gives, and deletes them; it creates, renames and changes nothing, follows no link or junction, and never
//! looks into `tmp`. What a reader does with mail (folders, flags, identifiers) is in the state directory,
//! one file for each account.

mod delivered;
#[cfg(test)]
mod probe;
mod state;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{Account, Flags, Folder, Listing, MailStore, Maildrop, Message, MessageId, StoreError};
use delivered::Delivered;
use state::{Record, State, StateDir};

/// Entries in the table of accounts above which the ones nobody uses are dropped.
const PRUNE_ABOVE: usize = 256;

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
    /// What is kept for each account in use. The mutex is held only to find or add an entry, never across a
    /// read of the disk: each account has its own, so that no account waits for another.
    accounts: Mutex<HashMap<Account, Arc<Slot>>>,
}

/// What one account has in memory, and the one mutex that serialises every operation on it.
struct Slot {
    inner: Mutex<SlotInner>,
}

#[derive(Default)]
struct SlotInner {
    /// A session holds the maildrop.
    held: bool,
    /// The account's state as this process last read or wrote it, kept only while a maildrop is held: that
    /// session is the one that opens its messages one after the other, and nothing else changes the state
    /// file (one process owns the state directory). Dropped on any error and when the maildrop is released.
    state: Option<State>,
    /// The directories above the mailbox were found written exactly as the account's name has them.
    names_checked: bool,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, SlotInner> {
        self.inner.lock().unwrap_or_else(|poisoned| {
            // A panic in the middle of an operation may have left the state changed and not saved.
            self.inner.clear_poison();
            let mut inner = poisoned.into_inner();
            inner.state = None;
            inner.names_checked = false;
            inner
        })
    }
}

/// What an operation sees of its account.
struct Cx<'a> {
    state: &'a mut State,
    held: bool,
    names_checked: &'a mut bool,
}

/// The delivery store, read through a state directory of its own.
///
/// One state directory belongs to one `DirMailStore` at a time, in one process: identifiers would otherwise be
/// given twice. The system releases the directory when the process ends, however it ends: Windows by closing
/// a file opened with no sharing, and elsewhere, when built with Rust 1.89 or later, by dropping an advisory
/// lock on the file `~lock`. That file is never trusted for existing, and is not removed. Built with an older
/// compiler on Unix the existence of another file, `~lock.create`, is the lock, and a crash leaves it for the
/// operator to remove; [`STATE_LOCK_RELEASED_BY_KERNEL`](crate::STATE_LOCK_RELEASED_BY_KERNEL) says which build
/// this is. Builds of the two kinds do not protect one directory from each other.
///
/// Operations on different accounts do not wait for each other, and none holds a lock shared by all of them
/// across a read or write of the disk. While a session holds the maildrop of an account the account's state is
/// kept in memory: [`list`](MailStore::list) reads it again, and every other call uses what was kept.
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
            accounts: Mutex::new(HashMap::new()),
        })))
    }
}

/// What a scan of the delivery store found of the messages in the state.
struct Scan {
    /// Sizes by sequence number. A message of the state that is not here is not in the store now.
    sizes: HashMap<u64, u64>,
    more: bool,
    /// The store has the account's mailbox.
    present: bool,
}

impl Inner {
    /// The account's entry, made if there is none.
    fn slot(&self, account: &Account) -> Arc<Slot> {
        // Nothing here changes in more than one step that a panic could cut.
        let mut accounts = self.accounts.lock().unwrap_or_else(PoisonError::into_inner);
        if accounts.len() > PRUNE_ABOVE {
            // An entry nobody else holds has nothing in it that matters: a held maildrop keeps its own.
            accounts.retain(|_, slot| Arc::strong_count(slot) > 1);
        }
        Arc::clone(accounts.entry(account.clone()).or_insert_with(|| {
            Arc::new(Slot {
                inner: Mutex::new(SlotInner::default()),
            })
        }))
    }

    /// Run `f` on the account's state, under the account's lock. `refresh` reads the state again even if it was
    /// kept. If `f` says it changed the state, it is saved; if anything fails, what was kept is dropped.
    fn with_state<R>(
        &self,
        account: &Account,
        refresh: bool,
        f: impl FnOnce(&mut Cx<'_>) -> Result<(R, bool), StoreError>,
    ) -> Result<R, StoreError> {
        let slot = self.slot(account);
        let mut guard = slot.lock();
        let SlotInner {
            held,
            state,
            names_checked,
        } = &mut *guard;
        let held = *held;
        let outcome = (|| {
            if refresh {
                *state = None;
            }
            if state.is_none() {
                *state = Some(self.state.load(account)?);
            }
            let current = state.as_mut().ok_or(StoreError::CorruptState)?;
            let mut cx = Cx {
                state: current,
                held,
                names_checked,
            };
            let (out, changed) = f(&mut cx)?;
            if changed {
                self.state.save(account, cx.state)?;
            }
            Ok(out)
        })();
        if outcome.is_err() || !held {
            guard.state = None;
            guard.names_checked = false;
        }
        outcome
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
                present: false,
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
        Ok(Scan {
            sizes,
            more,
            present: true,
        })
    }

    /// Delete messages of the inbox, for one who holds the lock (`holder`) or one who does not, and take them
    /// out of the state in one step. Every identifier is tried. At the end the first failure that is not
    /// [`StoreError::NoSuchMessage`] is returned, in the order of `ids`; if there is none and some identifier was
    /// missing, [`StoreError::NoSuchMessage`]; else `Ok`. A real error is never hidden by a missing message.
    ///
    /// The files go first and are made durable, and the state is saved after. A crash between leaves records of
    /// files that are gone, which the next scan drops; the other order would bring a deleted message back as
    /// a new one. Nothing here lowers a counter, so no identifier or UID is given twice.
    fn delete_many(
        &self,
        account: &Account,
        ids: &[MessageId],
        holder: bool,
    ) -> Result<(), StoreError> {
        let (first, missing) = self.with_state(account, false, |cx| {
            let mut first = None;
            let mut missing = false;
            let mut note = |error: StoreError| {
                if error == StoreError::NoSuchMessage {
                    missing = true;
                } else {
                    first.get_or_insert(error);
                }
            };
            let inbox = cx.state.inbox_validity();
            let index: HashMap<MessageId, usize> = cx
                .state
                .messages
                .iter()
                .enumerate()
                .map(|(at, record)| (cx.state.id(record), at))
                .collect();
            let mut seen = HashSet::new();
            let mut doomed = Vec::new();
            for id in ids {
                if !seen.insert(*id) {
                    continue;
                }
                let Some(&at) = index.get(id) else {
                    note(StoreError::NoSuchMessage);
                    continue;
                };
                let in_inbox = cx.state.messages[at].folder == inbox;
                if holder && !in_inbox {
                    note(StoreError::NoSuchMessage);
                } else if !holder && in_inbox && cx.held {
                    note(StoreError::Locked);
                } else {
                    doomed.push(at);
                }
            }
            if doomed.is_empty() {
                drop(note);
                return Ok(((first, missing), false));
            }
            let names: Vec<&str> = doomed
                .iter()
                .map(|&at| cx.state.messages[at].file.as_str())
                .collect();
            let answers = self
                .store
                .delete_many(account, &names, !*cx.names_checked)?;
            *cx.names_checked = true;
            let mut gone = HashSet::new();
            for (&at, answer) in doomed.iter().zip(answers) {
                match answer {
                    Ok(()) => {
                        gone.insert(cx.state.messages[at].sequence);
                    }
                    Err(e) => note(e),
                }
            }
            drop(note);
            let changed = cx.state.retain(|record| !gone.contains(&record.sequence));
            Ok(((first, missing), changed))
        })?;
        match first {
            Some(error) => Err(error),
            None if missing => Err(StoreError::NoSuchMessage),
            None => Ok(()),
        }
    }
}

impl MailStore for DirMailStore {
    fn folders(&self, account: &Account) -> Result<Vec<Folder>, StoreError> {
        self.0.with_state(account, false, |cx| {
            Ok((
                cx.state.folders.iter().map(|f| f.name.clone()).collect(),
                false,
            ))
        })
    }

    fn create_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError> {
        self.0.with_state(account, false, |cx| {
            if cx.state.folder(folder).is_ok() {
                return Err(StoreError::FolderExists);
            }
            if cx.state.folders.len() >= self.0.limits.max_folders {
                return Err(StoreError::TooManyFolders);
            }
            cx.state.add_folder(folder.clone())?;
            Ok(((), true))
        })
    }

    fn remove_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError> {
        if *folder == Folder::inbox() {
            return Err(StoreError::InvalidFolder);
        }
        self.0.with_state(account, false, |cx| {
            // A message that has left the store does not keep its folder.
            let scan = self.0.scan(account, cx.state)?;
            *cx.names_checked = scan.present;
            let at = cx.state.folder(folder)?;
            let validity = cx.state.folders[at].validity;
            if cx.state.messages.iter().any(|m| m.folder == validity) {
                return Err(StoreError::FolderNotEmpty);
            }
            cx.state.folders.remove(at);
            Ok(((), true))
        })
    }

    fn list(&self, account: &Account, folder: &Folder) -> Result<Listing, StoreError> {
        // Always from the disk: this is where what a session holds is brought up to date.
        self.0.with_state(account, true, |cx| {
            let at = cx.state.folder(folder)?;
            let scan = self.0.scan(account, cx.state)?;
            *cx.names_checked = scan.present;
            let state = &*cx.state;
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
            let listing = Listing {
                uid_validity: folder.validity,
                uid_next: folder.uid_next,
                messages,
                more: scan.more,
            };
            Ok((listing, false))
        })
    }

    fn open(&self, account: &Account, id: MessageId) -> Result<Box<dyn Read + Send>, StoreError> {
        let file = self.0.with_state(account, false, |cx| {
            let at = cx.state.find(id)?;
            let file =
                self.0
                    .store
                    .read(account, &cx.state.messages[at].file, !*cx.names_checked)?;
            *cx.names_checked = true;
            Ok((file, false))
        })?;
        Ok(Box::new(file))
    }

    fn update_flags(
        &self,
        account: &Account,
        id: MessageId,
        add: Flags,
        remove: Flags,
    ) -> Result<Flags, StoreError> {
        self.0.with_state(account, false, |cx| {
            let at = cx.state.find(id)?;
            let flags = (cx.state.messages[at].flags | add).without(remove);
            let changed = flags != cx.state.messages[at].flags;
            cx.state.messages[at].flags = flags;
            Ok((flags, changed))
        })
    }

    fn move_to(
        &self,
        account: &Account,
        id: MessageId,
        folder: &Folder,
    ) -> Result<u32, StoreError> {
        self.0.with_state(account, false, |cx| {
            let at = cx.state.find(id)?;
            let to = cx.state.folder(folder)?;
            let from = cx.state.messages[at].folder;
            if from == cx.state.folders[to].validity {
                return Ok((cx.state.messages[at].uid, false));
            }
            if from == cx.state.inbox_validity() && cx.held {
                return Err(StoreError::Locked);
            }
            let uid = cx.state.next_uid(to)?;
            cx.state.messages[at].folder = cx.state.folders[to].validity;
            cx.state.messages[at].uid = uid;
            Ok((uid, true))
        })
    }

    fn remove(&self, account: &Account, id: MessageId) -> Result<(), StoreError> {
        self.0.delete_many(account, &[id], false)
    }

    fn lock_maildrop(&self, account: &Account) -> Result<Box<dyn Maildrop>, StoreError> {
        let slot = self.0.slot(account);
        {
            let mut inner = slot.lock();
            if inner.held {
                return Err(StoreError::Locked);
            }
            inner.held = true;
        }
        Ok(Box::new(Lock {
            inner: Arc::clone(&self.0),
            account: account.clone(),
            slot,
        }))
    }
}

struct Lock {
    inner: Arc<Inner>,
    account: Account,
    slot: Arc<Slot>,
}

impl Maildrop for Lock {
    fn remove(&mut self, id: MessageId) -> Result<(), StoreError> {
        self.remove_many(&[id])
    }

    fn remove_many(&mut self, ids: &[MessageId]) -> Result<(), StoreError> {
        // The lock is this one's, so the operation need only find the account again.
        self.inner.delete_many(&self.account, ids, true)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let mut inner = self.slot.lock();
        inner.held = false;
        inner.state = None;
        inner.names_checked = false;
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
