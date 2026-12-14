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
pub use dir::{DirMailStore, Limits, MAX_MESSAGES_CEILING};
pub use identity::{Identity, Mechanisms, ScramLookup, Verdict};
pub use mxkit_sasl::{ScramCredentials, ScramHash};
pub use store::{Flags, Folder, Listing, MailStore, Maildrop, Message, MessageId, StoreError};
pub use users::{MAX_USERS_FILE, UsersError, UsersFile};
