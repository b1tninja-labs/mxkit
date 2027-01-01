//! What a mail server asks of the program that hosts it, kept apart from the protocols
//! (`docs/host-layers.md`).
//!
//! * [`Identity`]: who may sign in.
//! * [`UsersFile`]: an [`Identity`] over the users file of `smtpkit-server`.
//! * [`MailStore`]: where mail lives and what a reader has done with it.
//! * [`DirMailStore`]: a [`MailStore`] over the delivery store that `smtpkit-server` writes, as its
//!   `docs/store.md` describes. Folders, flags and identifiers are kept in a directory of their own.
//!
//! This crate uses files and the clock. It opens no socket, and no protocol crate depends on it.

mod account;
mod dir;
mod identity;
mod store;
mod users;

pub use account::{Account, AccountError};
pub use dir::{DirMailStore, Limits, MAX_APPEND_BYTES, MAX_MESSAGES_CEILING};
pub use identity::{Identity, Mechanisms, ScramLookup, Verdict};
pub use mxkit::sasl::{ScramCredentials, ScramHash};
pub use store::{Flags, Folder, Listing, MailStore, Maildrop, Message, MessageId, StoreError};
pub use users::{MAX_USERS_FILE, UsersError, UsersFile};

/// Whether the lock that keeps one process in a state directory is given up by the system when the process
/// ends, however it ends. Servers should log it at start.
///
/// `true` on Windows, and on Unix built with Rust 1.89 or later (an advisory lock, `File::try_lock`). `false` on
/// Unix built with an older compiler: there the lock is the existence of a file in the state directory, and a
/// crash or a kill leaves it for the operator to remove before the next start. The build says so as a cargo
/// warning when that is so, and `tests/lock_mode.rs` fails where the compiler could have given the lock and
/// the build did not.
pub const STATE_LOCK_RELEASED_BY_KERNEL: bool = cfg!(any(windows, std_file_lock));
