//! What a reader of stored mail can ask: folders, messages, flags and identifiers that last.

use std::fmt;
use std::io::{self, Read};
use std::ops::{BitOr, BitOrAssign};
use std::str::FromStr;
use std::time::SystemTime;

use crate::Account;

/// Why a mail store did not do what was asked. No variant carries a path, an account or anything of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StoreError {
    /// The account has no folder of this name.
    NoSuchFolder,
    /// There is no such message, or it has gone.
    NoSuchMessage,
    /// The folder exists already.
    FolderExists,
    /// The folder still holds messages.
    FolderNotEmpty,
    /// The name cannot be a folder's, or the inbox was to be removed.
    InvalidFolder,
    /// The account has as many folders as it may.
    TooManyFolders,
    /// Another session holds the maildrop.
    Locked,
    /// The state directory is in use by another store.
    StateInUse,
    /// The state directory and the delivery store are the same, or one is inside the other.
    Overlap,
    /// Something other than a plain directory or file is where the state directory needs one.
    NotADirectory,
    /// The state file cannot be read. It is left as it is: replacing it would lose flags and folders.
    CorruptState,
    /// An identifier space is used up.
    Exhausted,
    /// The store does not do this. The default of every method added after the first release of the traits
    /// answers so, which is right for a store that cannot, and never a silent success.
    NotSupported,
    /// A message was longer than the bound the caller set.
    TooLarge,
    /// The content is not one this store keeps: it holds a NUL octet.
    InvalidMessage,
    /// The account has as many messages as the store lists, and takes no more.
    TooManyMessages,
    /// The message would put the account over its byte quota. What is there stays: it can be read, flagged,
    /// moved and deleted, and deleting makes room.
    OverQuota,
    /// The file system refused.
    Io(io::ErrorKind),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoSuchFolder => "no such folder",
            Self::NoSuchMessage => "no such message",
            Self::FolderExists => "the folder exists",
            Self::FolderNotEmpty => "the folder is not empty",
            Self::InvalidFolder => "not a usable folder",
            Self::TooManyFolders => "too many folders",
            Self::Locked => "the maildrop is locked",
            Self::StateInUse => "the state directory is in use",
            Self::Overlap => "the state directory and the store overlap",
            Self::NotADirectory => "the state directory has something else where a directory goes",
            Self::CorruptState => "the mail state file `state` of the account cannot be read",
            Self::Exhausted => "no identifiers are left",
            Self::NotSupported => "the store does not do this",
            Self::TooLarge => "the message is too large",
            Self::InvalidMessage => "the message cannot be kept",
            Self::TooManyMessages => "too many messages",
            Self::OverQuota => "the account is over its quota",
            Self::Io(kind) => return write!(f, "the mail store failed: {kind}"),
        })
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

/// The name of a folder. The inbox is `INBOX` however it is written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Folder(String);

impl Folder {
    /// The longest name, in octets.
    pub const MAX_NAME: usize = 255;

    /// The folder that delivered mail arrives in.
    #[must_use]
    pub fn inbox() -> Self {
        Self("INBOX".into())
    }

    /// A folder of this name. It is a name and never a path: `/` and `..` mean nothing to the store.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidFolder`] for an empty or over-long name, or one with a control character, a line or
    /// paragraph separator or a directional formatting character.
    pub fn new(name: &str) -> Result<Self, StoreError> {
        if name.eq_ignore_ascii_case("inbox") {
            return Ok(Self::inbox());
        }
        let bad = |c: char| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        };
        if name.is_empty() || name.len() > Self::MAX_NAME || name.chars().any(bad) {
            return Err(StoreError::InvalidFolder);
        }
        Ok(Self(name.into()))
    }

    /// The name. It is text a user chose: escape it where it is shown.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0
    }
}

/// The system flags of IMAP (RFC 9051 section 2.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Flags(u8);

impl Flags {
    /// No flag.
    pub const NONE: Self = Self(0);
    /// `\Seen`.
    pub const SEEN: Self = Self(1);
    /// `\Answered`.
    pub const ANSWERED: Self = Self(2);
    /// `\Flagged`.
    pub const FLAGGED: Self = Self(4);
    /// `\Deleted`. The message stays until [`MailStore::remove`].
    pub const DELETED: Self = Self(8);
    /// `\Draft`.
    pub const DRAFT: Self = Self(16);
    /// Every flag.
    pub const ALL: Self = Self(31);

    /// Whether every flag of `other` is set.
    #[must_use]
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// These flags without those of `other`.
    #[must_use]
    pub fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub(crate) fn bits(self) -> u8 {
        self.0
    }

    pub(crate) fn from_bits(bits: u8) -> Option<Self> {
        (bits & !Self::ALL.0 == 0).then_some(Self(bits))
    }
}

impl BitOr for Flags {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for Flags {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// The store's identifier of a message of one account. It stays the same across restarts and moves between
/// folders, and is never given to another message.
///
/// Its text form is 1 to 70 printable US-ASCII characters, fit for a POP3 unique-id (RFC 1939 section 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MessageId {
    /// When the account's state was made, so that state made anew repeats no identifier.
    pub(crate) epoch: u64,
    pub(crate) sequence: u64,
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}-{:x}", self.epoch, self.sequence)
    }
}

/// Reads exactly the text form, as a webmail gets it back in a request.
impl FromStr for MessageId {
    type Err = StoreError;

    fn from_str(text: &str) -> Result<Self, StoreError> {
        let parsed = text.split_once('-').and_then(|(epoch, sequence)| {
            Some(Self {
                epoch: u64::from_str_radix(epoch, 16).ok()?,
                sequence: u64::from_str_radix(sequence, 16).ok()?,
            })
        });
        parsed
            .filter(|id| id.to_string() == text)
            .ok_or(StoreError::NoSuchMessage)
    }
}

/// One message of a listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Message {
    /// The store's identifier.
    pub id: MessageId,
    /// The identifier within the folder, for IMAP (RFC 9051 section 2.3.1.1). A move gives a new one.
    pub uid: u32,
    /// Octets of the content.
    pub size: u64,
    /// When it was delivered, by the clock of the server that took it: a hint.
    pub arrived: SystemTime,
    /// The flags set on it.
    pub flags: Flags,
}

/// The messages of one folder at one time.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Listing {
    /// The folder's UIDVALIDITY: while it is unchanged, a UID stands for the same message.
    pub uid_validity: u32,
    /// The UID the next message to enter the folder gets.
    pub uid_next: u32,
    /// In ascending order of UID.
    pub messages: Vec<Message>,
    /// The account holds more messages than the store lists. The others appear as these are removed.
    pub more: bool,
}

/// Where stored mail is read and what a reader did with it is kept. It does not deliver.
///
/// Message content is whatever a stranger sent: parse it as hostile input, and never turn it into markup
/// unescaped. Every method takes the account, and an identifier means nothing under another one; whether a
/// session may use an account is the caller's to decide first.
pub trait MailStore: Send + Sync {
    /// The account's folders, the inbox first.
    ///
    /// # Errors
    ///
    /// [`StoreError`].
    fn folders(&self, account: &Account) -> Result<Vec<Folder>, StoreError>;

    /// Make a folder.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderExists`], [`StoreError::TooManyFolders`] or another [`StoreError`].
    fn create_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError>;

    /// Remove an empty folder. One made again under the same name has a greater UIDVALIDITY.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderNotEmpty`], [`StoreError::InvalidFolder`] for the inbox, or another [`StoreError`].
    fn remove_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError>;

    /// The messages of a folder now.
    ///
    /// # Errors
    ///
    /// [`StoreError`].
    fn list(&self, account: &Account, folder: &Folder) -> Result<Listing, StoreError>;

    /// The content of a message, to be read in pieces: it can be large.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchMessage`] or another [`StoreError`].
    fn open(&self, account: &Account, id: MessageId) -> Result<Box<dyn Read + Send>, StoreError>;

    /// Set the flags of `add` and then clear those of `remove`, in one step, and return what is then set.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchMessage`] or another [`StoreError`].
    fn update_flags(
        &self,
        account: &Account,
        id: MessageId,
        add: Flags,
        remove: Flags,
    ) -> Result<Flags, StoreError>;

    /// [`update_flags`](Self::update_flags) for many messages, as one batch: each entry is a message, the flags to
    /// set and the flags to clear, applied in order, so that an identifier named twice sees its first change.
    /// Returns what each message then has, in the order of `changes`; a message that fails (a
    /// [`StoreError::NoSuchMessage`], for one) fails alone, and does not stop the rest.
    ///
    /// An implementation with a cost for each change to its records should take it once for all. The default
    /// calls [`update_flags`](Self::update_flags) for each entry, which is right for a store with no such cost.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] that stops the whole batch, such as state that cannot be read or saved. Then no entry of
    /// `changes` is to be taken as done. The default never returns one.
    fn update_flags_many(
        &self,
        account: &Account,
        changes: &[(MessageId, Flags, Flags)],
    ) -> Result<Vec<Result<Flags, StoreError>>, StoreError> {
        Ok(changes
            .iter()
            .map(|&(id, add, remove)| self.update_flags(account, id, add, remove))
            .collect())
    }

    /// Move a message to a folder, and return its UID there.
    ///
    /// # Errors
    ///
    /// [`StoreError::Locked`] for a message of a locked inbox, or another [`StoreError`].
    fn move_to(&self, account: &Account, id: MessageId, folder: &Folder)
    -> Result<u32, StoreError>;

    /// [`open`](Self::open) for a message that is in `folder` now. A caller whose view of the folder is old
    /// (another session moved or removed the message since it listed) is told [`StoreError::NoSuchMessage`],
    /// and never gets the content of a message that is in another folder: the check is made under the same
    /// lock that reads the message, not before it.
    ///
    /// The default answers [`StoreError::NotSupported`]: a [`list`](Self::list) followed by
    /// [`open`](Self::open) is the race this method exists to close.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchMessage`] unless the message is in `folder` now, [`StoreError::NoSuchFolder`] when
    /// the account has no such folder, [`StoreError::NotSupported`], or another [`StoreError`].
    fn open_in(
        &self,
        account: &Account,
        folder: &Folder,
        id: MessageId,
    ) -> Result<Box<dyn Read + Send>, StoreError> {
        let _ = (account, folder, id);
        Err(StoreError::NotSupported)
    }

    /// [`update_flags`](Self::update_flags) for a message that is in `folder` now: otherwise
    /// [`StoreError::NoSuchMessage`] and no flag changes. The check and the change are one step under the
    /// account's lock.
    ///
    /// The default answers [`StoreError::NotSupported`].
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchMessage`] unless the message is in `folder` now, [`StoreError::NoSuchFolder`] when
    /// the account has no such folder, [`StoreError::NotSupported`], or another [`StoreError`].
    fn update_flags_in(
        &self,
        account: &Account,
        folder: &Folder,
        id: MessageId,
        add: Flags,
        remove: Flags,
    ) -> Result<Flags, StoreError> {
        let _ = (account, folder, id, add, remove);
        Err(StoreError::NotSupported)
    }

    /// [`update_flags_many`](Self::update_flags_many) for messages of `folder`: an entry whose message is not
    /// in `folder` when its turn comes fails alone with [`StoreError::NoSuchMessage`] and changes nothing; the
    /// others are applied, as one batch, in order.
    ///
    /// The default answers [`StoreError::NotSupported`] for the whole batch: a loop of
    /// [`update_flags_in`](Self::update_flags_in) would be correct but is the per-change cost the batch exists
    /// to avoid, and a default that fell back to [`update_flags_many`](Self::update_flags_many) would lose the
    /// check.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchFolder`] when the account has no such folder (nothing is changed),
    /// [`StoreError::NotSupported`], or a [`StoreError`] that stops the whole batch, as for
    /// [`update_flags_many`](Self::update_flags_many).
    fn update_flags_many_in(
        &self,
        account: &Account,
        folder: &Folder,
        changes: &[(MessageId, Flags, Flags)],
    ) -> Result<Vec<Result<Flags, StoreError>>, StoreError> {
        let _ = (account, folder, changes);
        Err(StoreError::NotSupported)
    }

    /// [`move_to`](Self::move_to) for a message that is in `from` now, to `to`; the UID there is returned. A
    /// message that is somewhere else is [`StoreError::NoSuchMessage`] and stays where it is. The check and the
    /// move are one step under the account's lock.
    ///
    /// The default answers [`StoreError::NotSupported`].
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchMessage`] unless the message is in `from` now, [`StoreError::NoSuchFolder`] when
    /// either folder does not exist, [`StoreError::Locked`] for a message of a locked inbox,
    /// [`StoreError::NotSupported`], or another [`StoreError`].
    fn move_to_from(
        &self,
        account: &Account,
        from: &Folder,
        id: MessageId,
        to: &Folder,
    ) -> Result<u32, StoreError> {
        let _ = (account, from, id, to);
        Err(StoreError::NotSupported)
    }

    /// [`copy_to`](Self::copy_to) for a message that is in `from` now, to `to`. A message that is somewhere
    /// else is [`StoreError::NoSuchMessage`], and nothing is copied. The check and the copy are one step
    /// under the account's lock.
    ///
    /// The default answers [`StoreError::NotSupported`].
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchMessage`] unless the message is in `from` now, [`StoreError::NoSuchFolder`] when
    /// either folder does not exist, [`StoreError::TooManyMessages`], [`StoreError::OverQuota`],
    /// [`StoreError::NotSupported`], or another [`StoreError`].
    fn copy_to_from(
        &self,
        account: &Account,
        from: &Folder,
        id: MessageId,
        to: &Folder,
    ) -> Result<MessageId, StoreError> {
        let _ = (account, from, id, to);
        Err(StoreError::NotSupported)
    }

    /// Delete a message for good.
    ///
    /// # Errors
    ///
    /// [`StoreError::Locked`] for a message of a locked inbox, or another [`StoreError`].
    fn remove(&self, account: &Account, id: MessageId) -> Result<(), StoreError>;

    /// Change the name of a folder. Its messages stay in it with the UIDs they had, and its UIDVALIDITY is
    /// the same: a client that knew the folder under the old name still finds every UID meaning the same
    /// message. A folder made later under the old name is a new one, with a UIDVALIDITY no folder of the
    /// account has had (RFC 9051 section 6.3.6: the identifiers of the former incarnation are not reused
    /// unless the validity differs).
    ///
    /// Folder names are flat: the store gives no meaning to any character of a name, a hierarchy delimiter
    /// included. Only the named folder is renamed; a folder whose name merely starts with `from` and a
    /// delimiter is another folder and stays. A server that offers a hierarchy has to rename those one by one
    /// itself, each a step of its own, or say that its namespace is flat.
    ///
    /// The inbox cannot be renamed, and nothing can be renamed to it.
    ///
    /// The default answers [`StoreError::NotSupported`].
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidFolder`] for the inbox as `from`, [`StoreError::NoSuchFolder`] when `from` does
    /// not exist, [`StoreError::FolderExists`] when `to` does (the inbox, and `from` itself, included),
    /// [`StoreError::NotSupported`], or another [`StoreError`].
    fn rename_folder(
        &self,
        account: &Account,
        from: &Folder,
        to: &Folder,
    ) -> Result<(), StoreError> {
        let _ = (account, from, to);
        Err(StoreError::NotSupported)
    }

    /// Copy a message into a folder, and return the identifier of the copy. The copy has the flags the
    /// original has now and its arrival time, a UID of its own in the folder, and an identifier of its own;
    /// the original stays. The folder may be the one the message is in.
    ///
    /// All or nothing: no copy is visible until it is whole and on disk, and one that fails leaves the
    /// folder as it was (apart from a UID that is not given again). Copying one message at a time is not
    /// atomic for a batch.
    ///
    /// The default answers [`StoreError::NotSupported`].
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchMessage`], [`StoreError::NoSuchFolder`], [`StoreError::TooManyMessages`],
    /// [`StoreError::OverQuota`], [`StoreError::NotSupported`], or another [`StoreError`].
    fn copy_to(
        &self,
        account: &Account,
        id: MessageId,
        folder: &Folder,
    ) -> Result<MessageId, StoreError> {
        let _ = (account, id, folder);
        Err(StoreError::NotSupported)
    }

    /// Store a new message in a folder (IMAP APPEND), and return its identifier. The UID is in the folder's
    /// next [`list`](Self::list). At most `max` octets are read from `data`, and one more is read to see
    /// that there is no further octet: a message that has more is refused, whatever the reader still holds.
    /// A message with a NUL octet is refused as well: IMAP's plain literal cannot carry one (RFC 9051
    /// section 9, `CHAR8`), and what a reader cannot send back must not be kept.
    ///
    /// The caller bounds `max`: a store may take less than it says, never more (a [`DirMailStore`](crate::DirMailStore)
    /// takes at most [`MAX_APPEND_BYTES`](crate::MAX_APPEND_BYTES), whatever `max` is, and refuses more as
    /// [`StoreError::TooLarge`]). A reader that is interrupted without end, or that says it gave more than it
    /// was given room for, is an error and not a hang or a panic. The caller must also have authenticated the
    /// account: an account that has had no mail gets its directories here.
    ///
    /// All or nothing, and nothing partial is ever visible: the data is written aside, made durable and
    /// only then made a message. An error from `data` leaves the account as it was.
    ///
    /// A store may hold the account's other operations off while it reads `data`, or not; a caller that
    /// reads from a peer should have the data in hand (a bounded literal) or accept that.
    ///
    /// The default answers [`StoreError::NotSupported`].
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchFolder`], [`StoreError::TooLarge`], [`StoreError::InvalidMessage`],
    /// [`StoreError::TooManyMessages`], [`StoreError::OverQuota`], [`StoreError::NotSupported`],
    /// [`StoreError::Io`] for a failure of `data`, or another [`StoreError`].
    fn append(
        &self,
        account: &Account,
        folder: &Folder,
        flags: Flags,
        data: &mut dyn Read,
        max: usize,
    ) -> Result<MessageId, StoreError> {
        let _ = (account, folder, flags, data, max);
        Err(StoreError::NotSupported)
    }

    /// Delete for good the messages of a folder that are `\Deleted` now, all of them or, with `only`, those
    /// among the named ones, and return the identifiers removed in ascending order of UID. A message named
    /// that is not in the folder, is gone, or is not `\Deleted` is left alone and is no error.
    ///
    /// The flags are read again under the account's lock, the same one [`update_flags`](Self::update_flags)
    /// takes, so a message whose `\Deleted` was cleared before this looked is never removed, and one cleared
    /// after has gone already: the store never removes what a caller has been told is no longer deleted.
    /// A removed message is gone and stays gone; the state is saved once and the directory made durable
    /// once. A failure to delete some file is returned after the others are done, as
    /// [`Maildrop::remove_many`] does, and what was removed is then not reported: list again.
    ///
    /// For the inbox, [`StoreError::Locked`] while another session holds the maildrop; the holder uses
    /// [`Maildrop::expunge`].
    ///
    /// The default answers [`StoreError::NotSupported`]: a loop of [`list`](Self::list) and
    /// [`remove`](Self::remove) is the race this method exists to close.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchFolder`], [`StoreError::Locked`], [`StoreError::NotSupported`], or another
    /// [`StoreError`].
    fn expunge(
        &self,
        account: &Account,
        folder: &Folder,
        only: Option<&[MessageId]>,
    ) -> Result<Vec<MessageId>, StoreError> {
        let _ = (account, folder, only);
        Err(StoreError::NotSupported)
    }

    /// How many octets of messages the account may still add with [`append`](Self::append),
    /// [`copy_to`](Self::copy_to) or [`copy_to_from`](Self::copy_to_from) before the store answers
    /// [`StoreError::OverQuota`]: `None` when the store has no byte quota. `Some(0)` when the account is at its
    /// quota or over it.
    ///
    /// It is what was true when it was asked, for refusing early (a message not yet read from a peer). The
    /// methods that add a message check again under the account's lock, and only their answer counts.
    ///
    /// The default answers `Ok(None)`: a store that keeps no quota.
    ///
    /// # Errors
    ///
    /// [`StoreError`].
    fn quota_room(&self, account: &Account) -> Result<Option<u64>, StoreError> {
        let _ = account;
        Ok(None)
    }

    /// Take the exclusive-access lock a POP3 session holds on the maildrop (RFC 1939 section 4), which is the
    /// inbox. While it is held no one else can remove a message of the inbox or move it out. New mail still
    /// arrives. Dropping the result releases the lock.
    ///
    /// # Errors
    ///
    /// [`StoreError::Locked`] when it is held already.
    fn lock_maildrop(&self, account: &Account) -> Result<Box<dyn Maildrop>, StoreError>;
}

/// A held maildrop lock.
pub trait Maildrop: Send {
    /// Delete a message of the inbox for good.
    ///
    /// # Errors
    ///
    /// [`StoreError::NoSuchMessage`] when the inbox has no such message, or another [`StoreError`].
    fn remove(&mut self, id: MessageId) -> Result<(), StoreError>;

    /// Delete messages of the inbox for good, all of those named and as one batch, as a POP3 session does at
    /// its end (RFC 1939 section 6). An implementation with a cost for each change to its records should take
    /// it once for all.
    ///
    /// Every identifier is tried, and one that fails does not stop the rest. A message that is gone is not
    /// back, and one that stays is still listed with the identifier it had: no identifier is ever given to
    /// another message. Once every identifier has been tried a failure is returned, so that a caller knows
    /// that something was left, and a retry with the same list removes what remains. Which one: the first, in
    /// the order of `ids`, that is not [`StoreError::NoSuchMessage`]; only when every failure is that one,
    /// [`StoreError::NoSuchMessage`] (an identifier the inbox does not have, as [`remove`](Self::remove)
    /// answers). A real error is never hidden behind a missing message, whatever the order. An identifier named
    /// twice is removed once.
    ///
    /// The default calls [`remove`](Self::remove) for each identifier.
    ///
    /// # Errors
    ///
    /// As above.
    fn remove_many(&mut self, ids: &[MessageId]) -> Result<(), StoreError> {
        let mut first = None;
        let mut missing = false;
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            if !seen.insert(*id) {
                continue;
            }
            match self.remove(*id) {
                Ok(()) => {}
                Err(StoreError::NoSuchMessage) => missing = true,
                Err(e) => {
                    first.get_or_insert(e);
                }
            }
        }
        match first {
            Some(e) => Err(e),
            None if missing => Err(StoreError::NoSuchMessage),
            None => Ok(()),
        }
    }

    /// [`MailStore::expunge`] for the one who holds the lock: the `\Deleted` messages of `folder`, all of
    /// them or those among `only`, removed under the account's lock after their flags are read again there.
    /// Any folder of the account may be named; the inbox is the one whose messages others may not remove
    /// meanwhile, and they are not here.
    ///
    /// The default answers [`StoreError::NotSupported`].
    ///
    /// # Errors
    ///
    /// As [`MailStore::expunge`], without [`StoreError::Locked`].
    fn expunge(
        &mut self,
        folder: &Folder,
        only: Option<&[MessageId]>,
    ) -> Result<Vec<MessageId>, StoreError> {
        let _ = (folder, only);
        Err(StoreError::NotSupported)
    }
}
