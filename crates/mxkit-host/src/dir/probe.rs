//! Counters and hooks for the tests of this module. Per thread, so tests that run side by side do not see
//! each other's work: an operation is counted on the thread that made it.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counts {
    /// State files read.
    pub(super) state_reads: usize,
    /// State files looked at, to see whether one kept in memory is still the file's.
    pub(super) state_checks: usize,
    /// State files written.
    pub(super) state_saves: usize,
    /// Calls that ask the disk to have something durable.
    pub(super) syncs: usize,
    /// Directories listed to check the case of a name.
    pub(super) listings: usize,
}

/// What runs with the name a message is about to take.
pub(super) type PublishHook = Rc<dyn Fn(&Path)>;

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { state_reads: 0, state_checks: 0, state_saves: 0, syncs: 0, listings: 0 }) };
    static FAIL_SAVES: Cell<bool> = const { Cell::new(false) };
    static FAIL_RENAMES: Cell<bool> = const { Cell::new(false) };
    static STAGING_NAME: Cell<Option<&'static str>> = const { Cell::new(None) };
    static PUBLISH_WINDOW: RefCell<Option<PublishHook>> = const { RefCell::new(None) };
    static STAGE_MAX: Cell<u64> = const { Cell::new(0) };
    static CLOCK_SKEW: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static FAIL_POST_RENAME: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn bump(change: impl FnOnce(&mut Counts)) {
    COUNTS.with(|c| {
        let mut counts = c.get();
        change(&mut counts);
        c.set(counts);
    });
}

pub(super) fn counts() -> Counts {
    COUNTS.with(Cell::get)
}

/// Make saves on this thread fail, as a crash just before them would.
pub(super) fn fail_saves(fail: bool) {
    FAIL_SAVES.with(|f| f.set(fail));
}

pub(super) fn saves_fail() -> bool {
    FAIL_SAVES.with(Cell::get)
}

/// Make the rename that turns a written file into a message fail on this thread, as a crash just before it
/// would.
pub(super) fn fail_renames(fail: bool) {
    FAIL_RENAMES.with(|f| f.set(fail));
}

pub(super) fn renames_fail() -> bool {
    FAIL_RENAMES.with(Cell::get)
}

/// Make the flushes after the rename that publishes a message fail on this thread, as a scanner that holds
/// the file open, or a directory that cannot be flushed, would.
pub(super) fn fail_post_rename(fail: bool) {
    FAIL_POST_RENAME.with(|f| f.set(fail));
}

pub(super) fn post_rename_fails() -> bool {
    FAIL_POST_RENAME.with(Cell::get)
}

/// A gate a read of one account's state waits at.
#[derive(Default)]
pub(super) struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    /// Wait until a reader is inside.
    pub(super) fn wait_entered(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while !state.0 {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(super) fn release(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
        self.changed.notify_all();
    }

    fn pass(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 = true;
        self.changed.notify_all();
        while !state.1 {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

static GATES: Mutex<Vec<(String, Arc<Gate>)>> = Mutex::new(Vec::new());

/// Hold every read of the state of the account with this local part at a gate. Tests use a local part of their
/// own.
pub(super) fn gate_reads_of(local: &str) -> Arc<Gate> {
    let gate = Arc::new(Gate::default());
    GATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((local.to_owned(), Arc::clone(&gate)));
    gate
}

pub(super) fn at_read(local: &str) {
    let gate = GATES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(l, _)| l == local)
        .map(|(_, g)| Arc::clone(g));
    if let Some(gate) = gate {
        gate.pass();
    }
}

/// What runs inside an expunge, under the account's lock, after the flags were read and before anything is removed.
type Window = Arc<dyn Fn() + Send + Sync>;

static WINDOWS: Mutex<Vec<(String, Window)>> = Mutex::new(Vec::new());

/// Run `hook` inside every expunge of the account with this local part, in the window between choosing the
/// messages and removing them. Tests use a local part of their own.
pub(super) fn on_expunge_window(local: &str, hook: impl Fn() + Send + Sync + 'static) {
    WINDOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((local.to_owned(), Arc::new(hook)));
}

pub(super) fn at_expunge_window(local: &str) {
    let hook = WINDOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(l, _)| l == local)
        .map(|(_, h)| Arc::clone(h));
    if let Some(hook) = hook {
        hook();
    }
}

static QUOTA_WINDOWS: Mutex<Vec<(String, Window)>> = Mutex::new(Vec::new());

/// Run `hook` after each time a write of the account with this local part has found room in its quota and
/// before it publishes. Tests use a local part of their own.
pub(super) fn on_quota_window(local: &str, hook: impl Fn() + Send + Sync + 'static) {
    QUOTA_WINDOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((local.to_owned(), Arc::new(hook)));
}

pub(super) fn at_quota_window(local: &str) {
    let hook = QUOTA_WINDOWS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(l, _)| l == local)
        .map(|(_, h)| Arc::clone(h));
    if let Some(hook) = hook {
        hook();
    }
}

/// Make the first name tried for a staged file on this thread this one, as two writers that drew alike would.
pub(super) fn force_staging_name(name: Option<&'static str>) {
    STAGING_NAME.with(|n| n.set(name));
}

pub(super) fn forced_staging_name() -> Option<&'static str> {
    STAGING_NAME.with(Cell::get)
}

/// Run `hook` with the name a message is about to take, in the moment between a look at that name and the
/// act that gives it, as a writer of the delivery store would be there.
pub(super) fn on_publish_window(hook: Option<PublishHook>) {
    PUBLISH_WINDOW.with(|w| *w.borrow_mut() = hook);
}

pub(super) fn at_publish_window(target: &Path) {
    let hook = PUBLISH_WINDOW.with(|w| w.borrow().clone());
    if let Some(hook) = hook {
        hook(target);
    }
}

/// Note the bound of the last file staged on this thread.
pub(super) fn note_stage_max(max: u64) {
    STAGE_MAX.with(|m| m.set(max));
}

pub(super) fn last_stage_max() -> u64 {
    STAGE_MAX.with(Cell::get)
}

/// Let the store's clock on this thread be this much ahead of the system's.
pub(super) fn skew_clock(by: Duration) {
    CLOCK_SKEW.with(|c| c.set(by));
}

pub(super) fn clock_skew() -> Duration {
    CLOCK_SKEW.with(Cell::get)
}

/// Where in a folder-scoped call a hook runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scoped {
    /// Before the account's lock is taken: where a caller's earlier look has gone stale.
    Entry,
    /// Under the lock, after the folder check passed and before the operation.
    Checked,
}

static SCOPED: Mutex<Vec<(String, Scoped, Window)>> = Mutex::new(Vec::new());

/// Run `hook` at this point of every folder-scoped call on the account with this local part. Tests use a
/// local part of their own.
pub(super) fn on_scoped(local: &str, at: Scoped, hook: impl Fn() + Send + Sync + 'static) {
    SCOPED.lock().unwrap_or_else(PoisonError::into_inner).push((
        local.to_owned(),
        at,
        Arc::new(hook),
    ));
}

pub(super) fn at_scoped(local: &str, at: Scoped) {
    let hook = SCOPED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(l, p, _)| l == local && *p == at)
        .map(|(_, _, h)| Arc::clone(h));
    if let Some(hook) = hook {
        hook();
    }
}
