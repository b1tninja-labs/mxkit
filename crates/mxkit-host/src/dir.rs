//! A [`MailStore`] over the delivery store of `smtpkit`'s `docs/store.md`.
//!
//! In the delivery store it lists `<domain>/<local>/new`, reads regular files there whose names the contract
//! gives, and deletes them; it follows no link or junction and never looks into `tmp`. What a reader does with
//! mail (folders, flags, identifiers) is in the state directory, one file for each account.
//!
//! The exception to "a reader creates nothing there" is [`append`](crate::MailStore::append) and
//! [`copy_to`](crate::MailStore::copy_to): the contract says a reader keeps its folders elsewhere, but a message
//! that a reader makes has to be a file somewhere, and `list` finds files in `new` and nowhere else. It is written as the delivery writer writes: aside, under a
//! name no reader takes for a message (`~append.<pid>.<n>.tmp`, in `new` rather than `tmp`, which is not ours),
//! made durable, and then given a message name by a rename, so a file with a message name is whole. The name is
//! `<seconds>.<nanoseconds>.<pid>.<counter>` with the pid of this process, so no name of the writer's
//! is ever made (a copy keeps the time of the original, so its arrival is the same). Folders are not directories: a message of any folder is a file of `new`, and any other reader
//! of the delivery store sees an appended message as delivered mail. The counter of the name is a number from
//! 2^63 up, which the delivery writer never makes: a file so named that no record of the state names is an orphan
//! (a lost state file leaves them), which is neither listed nor given to the inbox, but counted by
//! [`DirMailStore::orphaned`] and filed by [`DirMailStore::recover_orphans`]. A `validity` file next to the state
//! file keeps UIDVALIDITY from going back if the state file is lost.
//!
//! A byte quota ([`DirMailStore::with_byte_quota`]) bounds what `append` and the copies may add to an account.
//! What counts is every file of `new` with a message name, delivered mail included, measured by one look at the
//! directory for each write under the account's lock; nothing is kept between calls, because the delivery
//! writer adds files without asking. Delivery itself is not this store's and is not limited by it.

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
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Account, Flags, Folder, Listing, MailStore, Maildrop, Message, MessageId, StoreError};
use delivered::{Delivered, Staged};
use state::{Record, State, StateDir};

/// Entries in the table of accounts above which the ones nobody uses are dropped.
const PRUNE_ABOVE: usize = 256;

/// Most accounts whose state is kept in memory while nobody holds their maildrop. A state kept for a held
/// maildrop is not counted: a session owns that one.
const IDLE_KEPT: usize = 8;

/// The most messages of one account a store can be told to list.
pub const MAX_MESSAGES_CEILING: usize = 200_000;

/// The most octets `append` keeps of one message, whatever `max` the caller gives: a caller that passes
/// `usize::MAX`, or a peer that never stops, cannot fill the delivery store's disk with one call. A message
/// longer than this is [`StoreError::TooLarge`]. 256 MiB, which is more than the largest message a mail
/// server commonly takes.
pub const MAX_APPEND_BYTES: usize = 256 << 20;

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
    accounts: Mutex<Table>,
    /// Accounts whose state is kept in memory without a held maildrop, at most [`IDLE_KEPT`].
    idle_kept: Arc<AtomicUsize>,
    /// The most octets of messages an account may hold for `append` and the copies to add to it; `u64::MAX`
    /// for no quota.
    byte_quota: AtomicU64,
    /// Counts the files this process makes in the delivery store: part of their names, and so unique.
    made: AtomicU64,
    /// The most octets one `append` keeps; [`MAX_APPEND_BYTES`] unless a test says otherwise.
    append_cap: AtomicU64,
    /// When each account's `new` was last swept of the staged files a crash left. Cleared when it grows large:
    /// a sweep that is done again is only a little work.
    swept: Mutex<HashMap<Account, SystemTime>>,
}

/// How long after a sweep of an account's `new` the next one may be.
const SWEEP_EVERY: Duration = Duration::from_secs(300);

/// Accounts whose last sweep is remembered.
const SWEPT_KEPT: usize = 1024;

/// The accounts in use, and when the table next looks for the ones that are not.
struct Table {
    slots: HashMap<Account, Arc<Slot>>,
    /// The size past which the next look is made. After a look it is half as much again as what stayed, so that
    /// a table of entries that all are in use is not searched on every call: the cost of a look is spread
    /// over the entries added since.
    prune_at: usize,
    #[cfg(test)]
    prunes: usize,
}

/// One of the places for [`IDLE_KEPT`]; given back when it is dropped, with whatever it was for.
struct IdleToken(Arc<AtomicUsize>);

impl IdleToken {
    fn take(counter: &Arc<AtomicUsize>) -> Option<Self> {
        let mut now = counter.load(Ordering::Acquire);
        while now < IDLE_KEPT {
            match counter.compare_exchange_weak(now, now + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Some(Self(Arc::clone(counter))),
                Err(seen) => now = seen,
            }
        }
        None
    }
}

impl Drop for IdleToken {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What one account has in memory, and the one mutex that serialises every operation on it.
struct Slot {
    inner: Mutex<SlotInner>,
}

#[derive(Default)]
struct SlotInner {
    /// A session holds the maildrop.
    held: bool,
    /// The account's state as this process last read or wrote it. Used only while the state file still looks as
    /// it did then ([`State`]'s stamp: its generation, length and time, a few octets to look at), so a change
    /// made behind its back is read again. Dropped on any error, and for a state that has no exact stamp.
    state: Option<State>,
    /// The place in [`IDLE_KEPT`] that `state` takes while nobody holds the maildrop. Without one the state
    /// is not kept.
    idle: Option<IdleToken>,
    /// The directories above the mailbox were found written exactly as the account's name has them. Only while a
    /// maildrop is held: the delivery store is another program's.
    names_checked: bool,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, SlotInner> {
        self.inner.lock().unwrap_or_else(|poisoned| {
            // A panic in the middle of an operation may have left the state changed and not saved.
            self.inner.clear_poison();
            let mut inner = poisoned.into_inner();
            inner.state = None;
            inner.idle = None;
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
/// across a read or write of the disk. An account's state is kept in memory between calls, for a few accounts
/// at a time when nobody holds the maildrop and for every held one, and is used for as long as the state file
/// still looks as it did when it was read or written: a generation counter in the file, its length and its time
/// are looked at on each call, and the file is read again when they differ. The directories of the delivery store
/// are looked at again on each call, except under a held maildrop.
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
            accounts: Mutex::new(Table {
                slots: HashMap::new(),
                prune_at: PRUNE_ABOVE,
                #[cfg(test)]
                prunes: 0,
            }),
            idle_kept: Arc::new(AtomicUsize::new(0)),
            byte_quota: AtomicU64::new(u64::MAX),
            made: AtomicU64::new(0),
            append_cap: AtomicU64::new(MAX_APPEND_BYTES as u64),
            swept: Mutex::new(HashMap::new()),
        })))
    }
}

impl DirMailStore {
    /// Give every account a quota of `bytes` octets of messages; `u64::MAX` is no quota, which is the default.
    /// It is the store's, so every clone of it has the same one.
    ///
    /// [`append`](MailStore::append), [`copy_to`](MailStore::copy_to) and
    /// [`copy_to_from`](MailStore::copy_to_from) answer [`StoreError::OverQuota`] for a message that would take
    /// the account past it, checked under the account's lock; an account may reach it exactly. Nothing else is
    /// refused: an account that is over (delivered mail, a smaller quota than before) is listed, read, flagged,
    /// moved and deleted as before.
    ///
    /// The lock is this process's. Another process that writes the delivery store (the delivery writer, or a
    /// second server with a state directory of its own) is counted by what it has written and is not held off.
    #[must_use]
    pub fn with_byte_quota(self, bytes: u64) -> Self {
        self.0.byte_quota.store(bytes, Ordering::Relaxed);
        self
    }

    /// How many files of the account's mailbox were made by [`append`](MailStore::append) or
    /// [`copy_to`](MailStore::copy_to) and are named by no record of the state: what a lost state file leaves
    /// (see the module documentation). They are not listed, and they are not given to the inbox. An account
    /// whose state was never lost has none, except for a moment inside an append that is under way.
    ///
    /// # Errors
    ///
    /// As [`list`](MailStore::list), without the folder.
    pub fn orphaned(&self, account: &Account) -> Result<usize, StoreError> {
        self.0.with_state(account, |cx| {
            let scan = self.0.scan(account, cx.state)?;
            *cx.names_checked = scan.present;
            Ok((scan.orphans, false))
        })
    }

    /// Give the orphans (see [`orphaned`](Self::orphaned)) back as messages of `folder`, which must exist, with
    /// no flags, oldest name first and a UID each, as many as the account has room for. Returns how many. Call
    /// again if [`orphaned`](Self::orphaned) still says there are some. Their folders and flags are not known:
    /// that was in the state file.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchFolder`], [`StoreError::TooManyMessages`] when the account has no room, or as
    /// [`list`](MailStore::list).
    pub fn recover_orphans(&self, account: &Account, folder: &Folder) -> Result<usize, StoreError> {
        self.0.with_state(account, |cx| {
            let to = cx.state.folder(folder)?;
            let scan = self.0.scan(account, cx.state)?;
            *cx.names_checked = scan.present;
            let room = self
                .0
                .limits
                .max_messages
                .saturating_sub(cx.state.messages.len());
            if room == 0 && !scan.orphan_names.is_empty() {
                return Err(StoreError::TooManyMessages);
            }
            let mut names = scan.orphan_names;
            names.sort_unstable_by_key(|name| delivered::message_order(name));
            let mut taken = 0;
            for name in names.into_iter().take(room) {
                cx.state.add_to(to, name, Flags::NONE)?;
                taken += 1;
            }
            Ok((taken, taken > 0))
        })
    }
}

/// What a scan of the delivery store found of the messages in the state.
struct Scan {
    /// Sizes by sequence number. A message of the state that is not here is not in the store now.
    sizes: HashMap<u64, u64>,
    more: bool,
    /// The store has the account's mailbox.
    present: bool,
    /// Files that `append` or `copy_to` made and no record names, which a lost state file leaves: how many, and
    /// the names of some. They are not given to the inbox as new mail.
    orphans: usize,
    orphan_names: Vec<String>,
}

impl Inner {
    /// The time by the clock the sweeps go by.
    fn now() -> SystemTime {
        #[cfg(test)]
        return SystemTime::now() + probe::clock_skew();
        #[cfg(not(test))]
        SystemTime::now()
    }

    /// The time to sweep the account's `new` at, if a sweep is due: the first write of the account since this
    /// store opened, and then one in [`SWEEP_EVERY`].
    fn sweep_due(&self, account: &Account) -> Option<SystemTime> {
        let now = Self::now();
        let mut swept = self.swept.lock().unwrap_or_else(PoisonError::into_inner);
        if swept
            .get(account)
            .is_some_and(|&last| now.duration_since(last).is_ok_and(|ago| ago < SWEEP_EVERY))
        {
            return None;
        }
        if swept.len() >= SWEPT_KEPT {
            swept.clear();
        }
        swept.insert(account.clone(), now);
        Some(now)
    }

    /// The account's entry, made if there is none.
    fn slot(&self, account: &Account) -> Arc<Slot> {
        // Nothing here changes in more than one step that a panic could cut.
        let mut table = self.accounts.lock().unwrap_or_else(PoisonError::into_inner);
        if table.slots.len() > table.prune_at {
            // An entry nobody else holds has nothing in it that matters: a held maildrop keeps its own.
            table.slots.retain(|_, slot| Arc::strong_count(slot) > 1);
            table.prune_at = PRUNE_ABOVE.max(table.slots.len() + table.slots.len() / 2);
            #[cfg(test)]
            {
                table.prunes += 1;
            }
        }
        Arc::clone(table.slots.entry(account.clone()).or_insert_with(|| {
            Arc::new(Slot {
                inner: Mutex::new(SlotInner::default()),
            })
        }))
    }

    /// Run `f` on the account's state, under the account's lock. A state kept from before is used if the file
    /// still looks as it did, else the file is read. If `f` says it changed the state, it is saved; if anything
    /// fails, what was kept is dropped.
    fn with_state<R>(
        &self,
        account: &Account,
        f: impl FnOnce(&mut Cx<'_>) -> Result<(R, bool), StoreError>,
    ) -> Result<R, StoreError> {
        let slot = self.slot(account);
        let mut guard = slot.lock();
        let SlotInner {
            held,
            state,
            names_checked,
            ..
        } = &mut *guard;
        let held = *held;
        let outcome = (|| {
            if let Some(kept) = state.as_ref() {
                let looks_the_same = match kept.stamp() {
                    Some(stamp) => self.state.stamp(account)? == Some(stamp),
                    None => false,
                };
                if !looks_the_same {
                    *state = None;
                }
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
                self.state.save(account, current)?;
            }
            Ok(out)
        })();
        if outcome.is_err() {
            *state = None;
        }
        self.settle(&mut guard, held);
        outcome
    }

    /// After an operation: what stays in the slot. A held maildrop keeps its state; otherwise a state with an
    /// exact stamp stays if there is a place for it.
    fn settle(&self, inner: &mut SlotInner, held: bool) {
        if held {
            inner.idle = None;
        } else {
            inner.names_checked = false;
            let keepable = inner.state.as_ref().is_some_and(|s| s.stamp().is_some());
            if keepable && inner.idle.is_none() {
                inner.idle = IdleToken::take(&self.idle_kept);
            }
            if !keepable || inner.idle.is_none() {
                inner.state = None;
                inner.idle = None;
            }
        }
        if inner.state.is_none() {
            inner.idle = None;
            inner.names_checked = false;
        }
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
                orphans: 0,
                orphan_names: Vec::new(),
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
            orphans: found.orphans,
            orphan_names: found.orphan_names,
        })
    }

    /// A name for a new message of the delivery store that no record and no file has. `like` is the
    /// `seconds.nanoseconds` of the name of a message this one is a copy of, which keeps its arrival time;
    /// without it the time is now.
    fn fresh_name(
        &self,
        state: &State,
        directory: &Path,
        like: Option<&str>,
    ) -> Result<String, StoreError> {
        let time = if let Some(like) = like {
            like.to_owned()
        } else {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            format!("{:012}.{:09}", now.as_secs(), now.subsec_nanos())
        };
        // Taken names are rare: another process of this number that died, or a file that stayed.
        for _ in 0..1000 {
            let counter = self.made.fetch_add(1, Ordering::Relaxed);
            let counter = delivered::appended_counter(counter);
            let name = format!("{time}.{}.{counter}", std::process::id());
            if !state.has_file(&name) && Delivered::name_is_free(directory, &name)? {
                return Ok(name);
            }
        }
        Err(StoreError::Exhausted)
    }

    /// Room for one more message in the account: the state holds at most `max_messages` records. A record whose
    /// message has gone does not count once a scan has dropped it.
    fn make_room(&self, account: &Account, state: &mut State) -> Result<(), StoreError> {
        if state.messages.len() >= self.limits.max_messages {
            self.scan(account, state)?;
            if state.messages.len() >= self.limits.max_messages {
                return Err(StoreError::TooManyMessages);
            }
        }
        Ok(())
    }

    /// The octets the account may still add, or `None` without a quota.
    fn room(&self, account: &Account, check_names: bool) -> Result<Option<u64>, StoreError> {
        let quota = self.byte_quota.load(Ordering::Relaxed);
        if quota == u64::MAX {
            return Ok(None);
        }
        let used = self.store.usage(account, check_names)?;
        Ok(Some(quota.saturating_sub(used)))
    }

    /// That `incoming` more octets fit the quota. For one who holds the account's lock and publishes before
    /// letting it go: otherwise two writers could each find room for themselves.
    fn check_quota(
        &self,
        account: &Account,
        check_names: bool,
        incoming: u64,
    ) -> Result<(), StoreError> {
        if self
            .room(account, check_names)?
            .is_some_and(|room| incoming > room)
        {
            return Err(StoreError::OverQuota);
        }
        #[cfg(test)]
        probe::at_quota_window(account.local());
        Ok(())
    }

    /// Put a staged message into a folder: its record is saved first and the file takes its name after, so
    /// that a crash between them leaves a record of a file that is not there, which the next scan drops, and
    /// never a message in the store that the state does not know (a scan would give it to the inbox). The UID
    /// is used up either way.
    fn publish(
        &self,
        account: &Account,
        cx: &mut Cx<'_>,
        staged: Staged,
        folder: usize,
        flags: Flags,
        like: Option<&str>,
    ) -> Result<MessageId, StoreError> {
        let name = self.fresh_name(cx.state, staged.directory(), like)?;
        let id = cx.state.add_to(folder, name.clone(), flags)?;
        self.state.save(account, cx.state)?;
        if let Err(error) = staged.publish(&name) {
            // A name that someone else took in the meantime: the record is of a file that is not ours, and the
            // scan would show it in this folder. Taken back (the UID stays used); if that cannot be saved the
            // scan decides.
            if error == StoreError::Io(std::io::ErrorKind::AlreadyExists) {
                let sequence = id.sequence;
                cx.state.retain(|record| record.sequence != sequence);
                let _ = self.state.save(account, cx.state);
            }
            return Err(error);
        }
        Ok(id)
    }

    /// Remove the `\Deleted` messages of a folder, all of them or those among `only`, as one step under the
    /// account's lock: the flags are read in the same call that removes, so no other call (`update_flags`
    /// takes the same lock) can come between the choosing and the removing. For one who holds the lock
    /// (`holder`) or one who does not.
    ///
    /// Like [`delete_many`](Self::delete_many) the files go first, are made durable once, and the state is
    /// saved once after: a crash between leaves records of files that are gone, which the next scan drops.
    /// Nothing lowers a counter. Returns the identifiers removed in order of UID; if deleting some file
    /// failed the others are removed and recorded, and that error is returned instead.
    fn expunge(
        &self,
        account: &Account,
        folder: &Folder,
        only: Option<&[MessageId]>,
        holder: bool,
    ) -> Result<Vec<MessageId>, StoreError> {
        let (removed, failure) = self.with_state(account, |cx| {
            let at = cx.state.folder(folder)?;
            if !holder && at == 0 && cx.held {
                return Err(StoreError::Locked);
            }
            let validity = cx.state.folders[at].validity;
            let wanted: Option<HashSet<MessageId>> = only.map(|ids| ids.iter().copied().collect());
            // The flags are what they are now, and stay so until this returns: the lock is held throughout.
            let mut doomed: Vec<usize> = cx
                .state
                .messages
                .iter()
                .enumerate()
                .filter(|(_, m)| {
                    m.folder == validity
                        && m.flags.contains(Flags::DELETED)
                        && wanted
                            .as_ref()
                            .is_none_or(|wanted| wanted.contains(&cx.state.id(m)))
                })
                .map(|(at, _)| at)
                .collect();
            doomed.sort_unstable_by_key(|&at| cx.state.messages[at].uid);
            #[cfg(test)]
            probe::at_expunge_window(account.local());
            if doomed.is_empty() {
                return Ok(((Vec::new(), None), false));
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
            let mut removed = Vec::new();
            let mut failure = None;
            for (&at, answer) in doomed.iter().zip(answers) {
                match answer {
                    Ok(()) => {
                        gone.insert(cx.state.messages[at].sequence);
                        removed.push(cx.state.id(&cx.state.messages[at]));
                    }
                    Err(e) => {
                        failure.get_or_insert(e);
                    }
                }
            }
            let changed = cx.state.retain(|record| !gone.contains(&record.sequence));
            Ok(((removed, failure), changed))
        })?;
        match failure {
            Some(error) => Err(error),
            None => Ok(removed),
        }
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
        let (first, missing) = self.with_state(account, |cx| {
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
        self.0.with_state(account, |cx| {
            Ok((
                cx.state.folders.iter().map(|f| f.name.clone()).collect(),
                false,
            ))
        })
    }

    fn create_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError> {
        self.0.with_state(account, |cx| {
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
        self.0.with_state(account, |cx| {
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

    fn rename_folder(
        &self,
        account: &Account,
        from: &Folder,
        to: &Folder,
    ) -> Result<(), StoreError> {
        if *from == Folder::inbox() {
            return Err(StoreError::InvalidFolder);
        }
        self.0.with_state(account, |cx| {
            let at = cx.state.folder(from)?;
            // The inbox, and `from` itself, are folders that exist.
            if cx.state.folder(to).is_ok() {
                return Err(StoreError::FolderExists);
            }
            // Only the name changes. Messages name their folder by its validity, which stays, and so does the
            // UID counter: the folder is the same one. The state file is replaced in one step, so a crash
            // leaves the old name or the new, never both or neither.
            cx.state.folders[at].name = to.clone();
            Ok(((), true))
        })
    }

    fn append(
        &self,
        account: &Account,
        folder: &Folder,
        flags: Flags,
        data: &mut dyn Read,
        max: usize,
    ) -> Result<MessageId, StoreError> {
        // A folder that is not there is known before the data is read.
        self.0.with_state(account, |cx| {
            cx.state.folder(folder)?;
            Ok(((), false))
        })?;
        // The data is read with no lock held: a peer that is slow must not hold the account's other sessions.
        let tag = self.0.made.fetch_add(1, Ordering::Relaxed);
        let max = u64::try_from(max)
            .unwrap_or(u64::MAX)
            .min(self.0.append_cap.load(Ordering::Relaxed));
        let sweep = self.0.sweep_due(account);
        let staged = self.0.store.stage(account, data, max, true, tag, sweep)?;
        self.0.with_state(account, |cx| {
            // The folder may have gone while the data was read. The staged file removes itself on an error.
            let to = cx.state.folder(folder)?;
            self.0.make_room(account, cx.state)?;
            self.0
                .check_quota(account, !*cx.names_checked, staged.size)?;
            let id = self.0.publish(account, cx, staged, to, flags, None)?;
            // Saved already, before the file took its name.
            Ok((id, false))
        })
    }

    fn copy_to(
        &self,
        account: &Account,
        id: MessageId,
        folder: &Folder,
    ) -> Result<MessageId, StoreError> {
        let tag = self.0.made.fetch_add(1, Ordering::Relaxed);
        // The copy is made under the account's lock: the source is a file in this machine, and what is read
        // is what a state of this moment names. A very large message holds the account's other calls for as
        // long as it takes to copy it.
        self.0.with_state(account, |cx| {
            cx.state.find(id)?;
            let to = cx.state.folder(folder)?;
            self.0.make_room(account, cx.state)?;
            // Again: a scan that makes room drops records, and moves the others.
            let at = cx.state.find(id)?;
            let (file, flags) = {
                let record = &cx.state.messages[at];
                (record.file.clone(), record.flags)
            };
            let mut source = self.0.store.read(account, &file, !*cx.names_checked)?;
            *cx.names_checked = true;
            // The copy is as long as the original is: no more is read.
            let size = source.metadata()?.len();
            self.0.check_quota(account, !*cx.names_checked, size)?;
            let sweep = self.0.sweep_due(account);
            let staged = self
                .0
                .store
                .stage(account, &mut source, size, false, tag, sweep)?;
            // The copy arrived when the original did.
            let arrived = file.rsplitn(3, '.').nth(2);
            let copy = self.0.publish(account, cx, staged, to, flags, arrived)?;
            Ok((copy, false))
        })
    }

    fn list(&self, account: &Account, folder: &Folder) -> Result<Listing, StoreError> {
        // The delivery store is scanned each time; the state is read again only if its file changed.
        self.0.with_state(account, |cx| {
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
        let file = self.0.with_state(account, |cx| {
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
        self.0.with_state(account, |cx| {
            let at = cx.state.find(id)?;
            let flags = (cx.state.messages[at].flags | add).without(remove);
            let changed = flags != cx.state.messages[at].flags;
            cx.state.messages[at].flags = flags;
            Ok((flags, changed))
        })
    }

    fn update_flags_many(
        &self,
        account: &Account,
        changes: &[(MessageId, Flags, Flags)],
    ) -> Result<Vec<Result<Flags, StoreError>>, StoreError> {
        // One look at the state and one save for the whole batch.
        self.0.with_state(account, |cx| {
            let mut any = false;
            let mut answers = Vec::with_capacity(changes.len());
            for &(id, add, remove) in changes {
                answers.push(cx.state.find(id).map(|at| {
                    let record = &mut cx.state.messages[at];
                    let flags = (record.flags | add).without(remove);
                    any |= flags != record.flags;
                    record.flags = flags;
                    flags
                }));
            }
            Ok((answers, any))
        })
    }

    fn open_in(
        &self,
        account: &Account,
        folder: &Folder,
        id: MessageId,
    ) -> Result<Box<dyn Read + Send>, StoreError> {
        #[cfg(test)]
        probe::at_scoped(account.local(), probe::Scoped::Entry);
        let file = self.0.with_state(account, |cx| {
            let at = cx.state.find_in(folder, id)?;
            #[cfg(test)]
            probe::at_scoped(account.local(), probe::Scoped::Checked);
            let file =
                self.0
                    .store
                    .read(account, &cx.state.messages[at].file, !*cx.names_checked)?;
            *cx.names_checked = true;
            Ok((file, false))
        })?;
        Ok(Box::new(file))
    }

    fn update_flags_in(
        &self,
        account: &Account,
        folder: &Folder,
        id: MessageId,
        add: Flags,
        remove: Flags,
    ) -> Result<Flags, StoreError> {
        #[cfg(test)]
        probe::at_scoped(account.local(), probe::Scoped::Entry);
        self.0.with_state(account, |cx| {
            let at = cx.state.find_in(folder, id)?;
            #[cfg(test)]
            probe::at_scoped(account.local(), probe::Scoped::Checked);
            let flags = (cx.state.messages[at].flags | add).without(remove);
            let changed = flags != cx.state.messages[at].flags;
            cx.state.messages[at].flags = flags;
            Ok((flags, changed))
        })
    }

    fn update_flags_many_in(
        &self,
        account: &Account,
        folder: &Folder,
        changes: &[(MessageId, Flags, Flags)],
    ) -> Result<Vec<Result<Flags, StoreError>>, StoreError> {
        #[cfg(test)]
        probe::at_scoped(account.local(), probe::Scoped::Entry);
        // One look at the state and one save for the whole batch, and the folder is checked for each entry
        // at its turn, under the same lock.
        self.0.with_state(account, |cx| {
            cx.state.folder(folder)?;
            #[cfg(test)]
            probe::at_scoped(account.local(), probe::Scoped::Checked);
            let mut any = false;
            let mut answers = Vec::with_capacity(changes.len());
            for &(id, add, remove) in changes {
                answers.push(cx.state.find_in(folder, id).map(|at| {
                    let record = &mut cx.state.messages[at];
                    let flags = (record.flags | add).without(remove);
                    any |= flags != record.flags;
                    record.flags = flags;
                    flags
                }));
            }
            Ok((answers, any))
        })
    }

    fn move_to(
        &self,
        account: &Account,
        id: MessageId,
        folder: &Folder,
    ) -> Result<u32, StoreError> {
        self.0.with_state(account, |cx| {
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

    fn move_to_from(
        &self,
        account: &Account,
        from: &Folder,
        id: MessageId,
        to: &Folder,
    ) -> Result<u32, StoreError> {
        #[cfg(test)]
        probe::at_scoped(account.local(), probe::Scoped::Entry);
        self.0.with_state(account, |cx| {
            let at = cx.state.find_in(from, id)?;
            let to = cx.state.folder(to)?;
            #[cfg(test)]
            probe::at_scoped(account.local(), probe::Scoped::Checked);
            let source = cx.state.messages[at].folder;
            if source == cx.state.folders[to].validity {
                return Ok((cx.state.messages[at].uid, false));
            }
            if source == cx.state.inbox_validity() && cx.held {
                return Err(StoreError::Locked);
            }
            let uid = cx.state.next_uid(to)?;
            cx.state.messages[at].folder = cx.state.folders[to].validity;
            cx.state.messages[at].uid = uid;
            Ok((uid, true))
        })
    }

    fn copy_to_from(
        &self,
        account: &Account,
        from: &Folder,
        id: MessageId,
        to: &Folder,
    ) -> Result<MessageId, StoreError> {
        #[cfg(test)]
        probe::at_scoped(account.local(), probe::Scoped::Entry);
        let tag = self.0.made.fetch_add(1, Ordering::Relaxed);
        // As `copy_to`: made under the account's lock, and the source is looked for in `from` there.
        self.0.with_state(account, |cx| {
            cx.state.find_in(from, id)?;
            let to = cx.state.folder(to)?;
            #[cfg(test)]
            probe::at_scoped(account.local(), probe::Scoped::Checked);
            self.0.make_room(account, cx.state)?;
            // Again: a scan that makes room drops records, and moves the others.
            let at = cx.state.find_in(from, id)?;
            let (file, flags) = {
                let record = &cx.state.messages[at];
                (record.file.clone(), record.flags)
            };
            let mut source = self.0.store.read(account, &file, !*cx.names_checked)?;
            *cx.names_checked = true;
            let size = source.metadata()?.len();
            self.0.check_quota(account, !*cx.names_checked, size)?;
            let sweep = self.0.sweep_due(account);
            let staged = self
                .0
                .store
                .stage(account, &mut source, size, false, tag, sweep)?;
            let arrived = file.rsplitn(3, '.').nth(2);
            let copy = self.0.publish(account, cx, staged, to, flags, arrived)?;
            Ok((copy, false))
        })
    }

    fn remove(&self, account: &Account, id: MessageId) -> Result<(), StoreError> {
        self.0.delete_many(account, &[id], false)
    }

    fn expunge(
        &self,
        account: &Account,
        folder: &Folder,
        only: Option<&[MessageId]>,
    ) -> Result<Vec<MessageId>, StoreError> {
        self.0.expunge(account, folder, only, false)
    }

    fn quota_room(&self, account: &Account) -> Result<Option<u64>, StoreError> {
        self.0.room(account, true)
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

    fn expunge(
        &mut self,
        folder: &Folder,
        only: Option<&[MessageId]>,
    ) -> Result<Vec<MessageId>, StoreError> {
        self.inner.expunge(&self.account, folder, only, true)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let mut inner = self.slot.lock();
        inner.held = false;
        self.inner.settle(&mut inner, false);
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
