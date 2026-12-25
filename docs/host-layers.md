# Keeping identity, mailbox and policy apart from the protocols

A proposal, 2026-12-14, and what building the first parts of it showed. No owner decision has been taken on it.
Built so far: `Directory` in `smtpkit-server` (commit 81fb4e1), and `Identity`, `MailStore`, `Account`, one identity
source (`UsersFile`) and one mail store in `crates/mxkit-host`. Its first caller is the POP3 server, `pop3kit-server`;
no webmail or SMTP server calls it yet. The signatures below are a summary; the code is the reference.

The question: how can `smtpkit`, a webmail and later servers share identity, mailboxes and policy, so that different
applications can supply them, without those choices leaking into the RFC implementations?

## The rule

If an RFC requires it, it belongs in the protocol code. If a reasonable operator could choose differently, it belongs
in an application.

## Three layers

    applications   identity, directory, mail store, policy, configuration, webmail
         |  implement
    host traits    who exists, who may sign in, what to do with a message, where mail lives
         |  called by
    servers        smtpkit-server, and later POP3 and IMAP servers
         |  use
    protocol       smtpkit, imapkit, pop3kit, mxkit crates: sans-I/O, no_std

Dependencies point one way. A protocol crate never depends on a server, a trait crate or an application. A server
depends on the traits, never on an application. An application depends on the traits and is chosen when a program is
put together.

The protocol layer already meets this: it has no users, files or sockets.

## What exists today

| Seam | Where | State |
|---|---|---|
| Checking a password | `smtpkit-server`, `auth::Credentials` | a trait; `Server::bind_with` takes any implementation |
| Storing an accepted message | `smtpkit-server`, `store::Delivery` | a trait; `Server::bind` takes any implementation |
| DNS answers | `smtpkit-lookup`, `Lookup` | a trait |
| Which addresses exist | `smtpkit-server`, `directory::Directory` | a trait; the configuration file's table is its first implementation |
| Accept or refuse a message | `smtpkit-server`, the sender checks | fixed; settings choose whether a failure refuses |
| Reading stored mail | `mxkit-host`, `MailStore` | a trait; `DirMailStore` reads the layout of `smtpkit/docs/store.md` |
| POP3 and IMAP decisions | `pop3kit`'s `Request`, `imapkit`'s `ServerEvent` | the protocol asks and the caller answers; `pop3kit-server` does for POP3 |

When this was proposed the directory, the message decision and the mail store were missing. The message decision
still is.

## The traits

The signatures show the shape, and names will change in use.

### Identity

```rust
pub trait Identity: Send + Sync {
    /// Takes as long for an unknown name as for a known one.
    fn check_password(&self, username: &str, password: &[u8]) -> Verdict;
    /// What this source can check.
    fn mechanisms(&self) -> Mechanisms;
    /// What SCRAM verifies against: `Found(account, credentials)`, `Unknown` or `Unavailable`.
    fn scram(&self, username: &str, hash: ScramHash) -> ScramLookup;
    /// A bearer token (OAUTHBEARER).
    fn check_token(&self, token: &[u8]) -> Verdict;
}
```

`Verdict` is the server's present one: accepted as an account, refused, or unavailable. The proposal had `scram`
return an `Option`, which could not be used: it gave no account for a client that passed, it did not tell an unknown
user (answered with made-up credentials) from a source that is down, and a server had to name a user to learn whether
SCRAM was offered at all. Sources differ in what they
can do. A directory that only checks passwords cannot serve SCRAM, and a token issuer serves neither, so a server
announces only the mechanisms its identity source supports. `smtpkit-server` offers `PLAIN` alone today.

Possible implementations: the present users file, an LDAP directory, an OpenID Connect issuer, Windows accounts.

### Directory

```rust
pub trait Directory: Send + Sync {
    /// Asked for each recipient of a domain this host serves.
    fn resolve(&self, local: &str, domain: &str) -> Resolution;
    /// Whether `user` may send as this address.
    fn may_send_as(&self, user: &Account, local: &str, domain: &str) -> SendAs;
}

pub enum Resolution {
    /// One mailbox, or several for a group: at most 100 accounts.
    Deliver(Vec<Account>),
    Unknown,
    TryLater,
}

pub enum SendAs {
    Allowed,
    Refused,
    TryLater,
}
```

This replaces the routing table inside `Policy`. `TryLater` matters: a directory that is down must not turn into
"no such user". The server keeps the postmaster rule itself (RFC 5321 section 4.5.1), so no directory can drop it.

It is built, in `smtpkit-server` (81fb4e1), with one departure from the proposal that **awaits the owner**:
`may_send_as` returns `SendAs` (`Allowed`, `Refused`, `TryLater`) and not a `bool`, so that a directory that is down
does not refuse a submitter for good. The server sets no deadline on either call: an implementation bounds its own and
answers `TryLater`. The trait and its `Account` are still `smtpkit-server`'s own; `mxkit_host::Account` has the same
rules, and moving both onto it is not done.

### Message policy

```rust
pub trait MessagePolicy: Send + Sync {
    fn recipient(&self, envelope: &Envelope, to: &Account) -> Decision;
    fn message(&self, facts: &Facts<'_>) -> Verdicts;
}
```

`Facts` holds what the server has established: the envelope, the peer, the signed-in account if any, the size, the
header section, and the SPF, DKIM and DMARC results. A policy reads results; it does not redo the checks.

Decisions are accept, refuse, defer, and for an accepted message the folder it goes to. There is no silent discard:
a 250 reply takes responsibility for the message (RFC 5321 section 6.1).

SMTP answers the whole message data once, for every recipient. So after the data a policy can refuse for all of
them or for none, and can file differently for each. LMTP answers for each recipient. `Verdicts` must carry both, and
the server applies what the protocol in use can express.

### Mail store

```rust
pub trait MailStore: Send + Sync {
    fn folders(&self, account: &Account) -> Result<Vec<Folder>, StoreError>;
    fn create_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError>;
    fn remove_folder(&self, account: &Account, folder: &Folder) -> Result<(), StoreError>;
    fn list(&self, account: &Account, folder: &Folder) -> Result<Listing, StoreError>;
    fn open(&self, account: &Account, id: MessageId) -> Result<Box<dyn Read + Send>, StoreError>;
    fn update_flags(&self, account: &Account, id: MessageId, add: Flags, remove: Flags) -> Result<Flags, StoreError>;
    fn move_to(&self, account: &Account, id: MessageId, folder: &Folder) -> Result<u32, StoreError>;
    fn remove(&self, account: &Account, id: MessageId) -> Result<(), StoreError>;
    // Each of these has a default that answers StoreError::NotSupported, so that another store, and
    // pop3kit, keep building.
    fn rename_folder(&self, account: &Account, from: &Folder, to: &Folder) -> Result<(), StoreError>;
    fn copy_to(&self, account: &Account, id: MessageId, folder: &Folder) -> Result<MessageId, StoreError>;
    fn append(&self, account: &Account, folder: &Folder, flags: Flags, data: &mut dyn Read, max: usize)
        -> Result<MessageId, StoreError>;
    fn expunge(&self, account: &Account, folder: &Folder, only: Option<&[MessageId]>)
        -> Result<Vec<MessageId>, StoreError>;
    // Folder-scoped variants, likewise defaulting to NotSupported (see "A view that is stale" below).
    fn open_in(&self, account: &Account, folder: &Folder, id: MessageId) -> Result<Box<dyn Read + Send>, StoreError>;
    fn update_flags_in(&self, account: &Account, folder: &Folder, id: MessageId, add: Flags, remove: Flags)
        -> Result<Flags, StoreError>;
    fn update_flags_many_in(&self, account: &Account, folder: &Folder, changes: &[(MessageId, Flags, Flags)])
        -> Result<Vec<Result<Flags, StoreError>>, StoreError>;
    fn move_to_from(&self, account: &Account, from: &Folder, id: MessageId, to: &Folder) -> Result<u32, StoreError>;
    fn copy_to_from(&self, account: &Account, from: &Folder, id: MessageId, to: &Folder)
        -> Result<MessageId, StoreError>;
    fn quota_room(&self, account: &Account) -> Result<Option<u64>, StoreError>; // default: no quota
    fn lock_maildrop(&self, account: &Account) -> Result<Box<dyn Maildrop>, StoreError>;
}
```

This is the one to design with all its readers in view, because the protocols ask more of a store than a webmail
does:

- IMAP needs unique identifiers that last across sessions, and a way to tell when they did not
  (RFC 9051 section 2.3.1.1).
- POP3 takes an exclusive-access lock on the maildrop for a session (RFC 1939 section 4), and its `UIDL` extension
  needs identifiers that persist and are not reused (section 7).

So a `Listing` carries the folder's UIDVALIDITY and next UID and, for each message, two identifiers, a size, an arrival
time and flags. `MessageId` is the store's: it stays through moves and restarts, fits a POP3 unique-id, and begins with
the time the account's state was made, so that state made anew repeats none. The UID is the folder's, ascends, and is
new after a move, as IMAP requires. `docs/store.md` forbids a reader to change anything in the delivery store but
deleting, so an implementation over it keeps flags, folders and identifiers in a directory of its own. Delivery stays
`Delivery`.

What building it changed in the proposal:

- **Folders have to be made and removed**, or `move_to` has nowhere to go, and renamed (below).
- **A flag change is one step** (`add`, `remove`). Setting the whole set would let two sessions undo each other.
- **The maildrop lock is in the trait.** While it is held no one else removes a message of the inbox or moves it out.
- **A listing is bounded** and says `more` when it left messages out. It keeps the oldest, so that a flood of mail
  cannot lock an account out: what is listed can be removed, and the rest then appears.
- **A state directory has one owner**, one `DirMailStore` in one process, since two would give an identifier twice. So
  POP3, IMAP and a webmail over the same mail have to be one program, or talk to one. `std` has no file lock at Rust
  1.85 (there is one from 1.89, `File::try_lock`). Windows releases the lock with the process. `build.rs` asks `rustc`
  for its version and, from 1.89, Unix takes an advisory lock on the file `~lock` that the kernel drops with the
  process, so a kill or a crash leaves nothing to remove; the file is never trusted for existing. Built with an older
  compiler on Unix, the lock is the existence of another file, `~lock.create`, which a crash leaves for the operator
  to remove; the two names are different so that a leftover `~lock` (every kernel-lock build leaves one) never blocks
  an older build, and a leftover `~lock.create` never blocks a newer one for good. `~` is outside what an address can
  spell, so no account collides with either.
  The older build cannot see a kernel lock, so **two builds over one directory are not kept apart by it**. The newer
  one refuses a directory whose `~lock.create` names a running process, proved on Linux by process number and start
  time (`/proc`), and ignores any other file: a stale one must not become permanent, and where a start time is not
  available (other Unix) nothing is proved. Do not run builds with and without the kernel lock over one directory.
  `mxkit_host::STATE_LOCK_RELEASED_BY_KERNEL` says which a build is: servers should log it at start. A build without
  the lock on Unix warns when it is compiled, and `tests/lock_mode.rs` fails where the compiler had `try_lock` and
  the build chose otherwise.
- **A byte quota is the store's, and only for what a reader adds** (imapkit D9). `DirMailStore::with_byte_quota` gives
  every account the same one; there is none by default, and it is not a field of `Limits`, which callers build whole.
  `append`, `copy_to` and `copy_to_from` answer `StoreError::OverQuota` for a message that would take the account past
  it, checked and published under the account's lock. What is used is the size of every file of `new` with a message
  name, listed or not, known to the state or not: the state file keeps no sizes and the delivery writer adds files
  without asking, so each such write looks at the directory once. `MailStore::quota_room` (default `None`) lets a
  server refuse a message before it reads it. An account over its quota loses nothing: it is read, flagged, moved and
  emptied as before. A move adds nothing and is never refused.
- **The quota does not stop delivery.** This store does not deliver; `smtpkit-server`'s `DirStore` writes the delivery
  store in its own process, so no lock here can hold it off, and mail keeps arriving for a full account. To refuse it
  there, `DirStore` has to count a mailbox's `new` itself and answer `452 4.2.2` (RFC 5321 section 4.2.2; RFC 3463
  section 3.3: mailbox full, a persistent transient failure), so that the sender keeps the message and tries again;
  `552 5.2.2` would give it up although the owner can make room, and a message larger than the whole quota is the
  permanent `5.2.3`. Over SMTP one reply covers every recipient of the data, so a full mailbox is best refused at
  `RCPT`; over LMTP each recipient is answered alone. None of that is built: today `smtpkit-server` knows no quota, and
  its `StoreError` has no variant for it (every failure to store is `451 4.3.0`).
- **A batch removal and a kept state.** `Maildrop::remove_many` removes a list of messages with one write of the
  state and one sync of the mailbox directory: the files go first, then the state is saved, so a crash leaves records
  of files that are gone (a scan drops them) and never a deleted message that comes back, and no counter goes down.
  No lock shared by all accounts is held across disk I/O.
- **A kept state is checked, not trusted.** The state of an account stays in memory between calls (for every held
  maildrop, and for at most eight accounts without one, so that a burst of `open` and `update_flags` from a session that
  holds no maildrop, as IMAP's does, reads and parses the file once). Each call first looks at the state file: a
  generation counter in its second line, which every save by this crate raises, together with the file's length and
  modification time, a few octets to read. If they are what the kept state was read or written with it is used,
  else the file is read again. A writer that follows the format is always seen. A change by hand that keeps both
  the length and the modification time (to the file system's resolution) is not, and nothing but this crate is
  meant to write there. A state file from before the counter has none and reads as generation 0.
  `MailStore::update_flags_many` changes the flags of many messages with one look and one save; the default
  calls `update_flags` for each. The delivery directories are looked at on every call without a held maildrop,
  since another program writes there.
- **Folder rename, and UIDVALIDITY.** `rename_folder` changes the name and nothing else: messages, UIDs, flags,
  UIDVALIDITY and the UID counter stay, in one save of the state file, so a crash leaves the old name or the new.
  The inbox cannot be renamed and nothing can be renamed to it; a target that exists, `from` itself included, is
  `FolderExists`. UIDVALIDITY is not derived from a name. Each folder takes one when it is made: the time in
  seconds, raised past the last one the account gave (`last_validity` in the state, kept across removals), so no two
  folders of an account have ever had the same one, whatever they were called. That is what makes both halves of
  RFC 9051 section 6.3.6 hold: the renamed folder is the same folder with the same validity, and a folder made
  later under the old name is a new incarnation with a validity above every earlier one, so the old name's UIDs
  mean nothing in it. **Names are flat**: `/` or any delimiter is an ordinary character, and renaming `a` does not
  rename `a/b`. RFC 9051 section 6.3.6 wants inferior names renamed with their superior; a server that
  advertises a hierarchy has to do that itself, step by step (each step is crash-safe, the set is not atomic), or
  say its namespace is flat, which the protocol allows.
- **`append` and `copy_to` write in the delivery store.** This is the one place the crate makes anything there, and
  the one exception to `docs/store.md`'s "do not create": `list` finds messages in `<account>/new` and nowhere else,
  and the state directory is not a store of message content. The file is written aside as
  `new/~append.<pid>.<random>.tmp` (not in `tmp`, which is the writer's; no reader takes a name with `~` for a message),
  made durable, and renamed to `<seconds>.<nanoseconds>.<pid>.<counter>`, a name the store's own validator accepts,
  with the pid of this process so that it is never a name the SMTP writer makes. A file with a message name is
  therefore always whole. The account's directories are made if the account has had no mail (`new` only, with the
  writer's modes; `tmp` is the writer's to make). The state is saved before the rename, not after: a crash between
  leaves a record of a file that is not there, which the next scan drops, and the UID is used; the other order
  would leave a message that the next scan gives to the inbox with a new UID, in the wrong folder and again when
  the client retries. A crash before the save leaves a `~append.*` file that every reader ignores, and that nothing else removes: the
  first write to an account after the store opens, and then one in five minutes, removes the regular files named
  `~append.*.tmp` in its `new` that were last written more than an hour before (by the store's clock; a write
  under way has a file written a moment ago, and a file of another name, a directory or a link is not touched),
  and a failure to list or remove is no failure of the write. **Bytes**: `append` keeps at most
  `MAX_APPEND_BYTES` (256 MiB), whatever `max` the caller passes (`usize::MAX` is clamped, and more is `TooLarge`),
  so one call cannot fill the delivery store's disk; there is no quota across calls, and a caller that accepts
  literals from users bounds the account itself. `copy_to` reads no more than the original's size. A reader that
  answers `Interrupted` more than 100 times in a row is `Io(Interrupted)`, and one that says it read more than
  it was given room for is `Io(InvalidData)`; neither hangs or panics. **Trust**: the path of the delivery store is
  checked component by component and then used, so someone with write access to the store (the group that
  `smtpkit` gives 0770) can swap a directory for a link between the two; closing it needs `openat` and
  `O_NOFOLLOW`, which need `unsafe` or a dependency. The store's group is trusted, and an account that has had no
  mail gets its directories from `append`, so the caller authenticates the account first. The random part comes from
  `std`'s per-process hasher keys, the time, the pid, a counter and the address of a fresh allocation, hashed; the
  file is made with `create_new` and a name that exists is never removed or written through (it may be another
  store's live file: two stores with state directories of their own over one delivery store both count from 0,
  and two containers can both be pid 1), the next name is tried instead. The final name is taken by a hard link
  and the staged name unlinked after, because a hard link fails if the name exists, on Windows and on Unix alike,
  while `rename` replaces whatever is there and a look at the name before it leaves a gap; a file system with no
  hard links (FAT) falls back to the look and the rename, with the gap. A link that finds the name taken is
  `Io(AlreadyExists)`, the record of it is taken back, and nothing of the other file is touched. Neither ever shows a partial message or repeats a UID. The rename is the moment a message exists, so a flush that
  fails after it (Windows reopening the file to flush it while a scanner holds it open, a directory that cannot be
  synced on Unix) only costs durability of the new name and is not reported: `append` and `copy_to` answer `Ok`, and
  the caller never retries a message that is stored. Folders are state, not
  directories: a message appended to `Drafts` is a file of `new`, and any other reader of the delivery store sees it
  as delivered mail (see the next item for what that means when the state file is lost). `copy_to` keeps the flags and, by taking the time fields of the original's name, the arrival;
  the copy is a file of its own. `append` reads its data with no lock held (a slow peer holds up no other session of
  the account), at most `max` octets and one more to see that there is no further one, and refuses a NUL octet
  (`InvalidMessage`): IMAP's plain literal cannot carry one (RFC 9051 section 9, `CHAR8`), the delivery store's
  writer may keep one under `binarymime`, and what the IMAP side cannot send back should not be kept. `copy_to`
  copies a file under the account's lock, so a very large one holds the account's other calls for the copy. Both
  count against `max_messages` of the account (`TooManyMessages`), after a scan has dropped records of messages that
  have gone. A multi-message COPY is one call each; RFC 9051 section 6.4.7 wants it all or nothing, which a caller
  gets by removing what it copied when a later copy fails.
- **A lost or corrupt state file, and what was decided about it.** The state file is the only record of folders,
  flags and which files are Sent or Drafts, and a file of `new` that no record names is new mail of the inbox
  (`scan`). So losing the state file used to turn every appended or copied message into inbox mail and restart
  UIDVALIDITY from the clock, which can be lower than the account has given (it is raised past the last one on each
  folder made, so a rapid series can run ahead of the clock). Decided, without editing `smtpkit` (its
  `docs/store.md` needs only that a name is four decimal numbers, the counter being any number, and that a reader
  ignores what does not match): (1) **validity never regresses**: a second small file `validity` in the account's
  directory of the state directory holds `last_validity` and is replaced (written aside, flushed, renamed) before
  any state file that holds a greater one, so a lost state file starts above everything given, and a state put
  back from a backup is raised to it; one that is missing or unreadable counts as 0, so a state directory from
  before this file works and gets one at its next change of a validity. It does not survive the loss of the whole
  state directory, which has nothing else either. (2) **Files made here are marked**: the counter of a name made
  by `append` or `copy_to` is a number from 2^63 up (drawn from the same hash as the staging name, so it also tells
  two stores apart). The delivery writer counts from 0, so the mark cannot be one of its names, and it is a name
  every reader accepts. A marked file that no record names is an *orphan*: it is not listed and not given to the
  inbox. `DirMailStore::orphaned` counts them, which makes a lost state detectable (a server can log it at
  start), and `DirMailStore::recover_orphans(account, folder)` files them, oldest first, into a folder that
  exists, with no flags; their own folders and flags are gone with the state file. Files made before this change
  have unmarked names and are the inbox's after a loss, as before. The cost is that an orphan whose state was
  never lost does not exist, but a mail that is orphaned and not recovered is invisible rather than in the wrong
  place; that was chosen over re-delivering Sent and Drafts to the inbox, which looks like new mail and is
  indistinguishable from it. (3) **A corrupt state file is still an error** (`CorruptState`, Display: "the mail
  state file `state` of the account cannot be read"), never silently replaced, because replacing it loses folders
  and flags. The file is `<state directory>/<domain>/<local>/state`; no path or account is in the error. Manual
  recovery: stop the server, keep a copy of that `state` (and `validity`) file, move `state` away (do not edit it),
  and start: a new state is made above the old validities, delivered mail is the inbox's again as new mail, and
  `orphaned` counts what `append` and `copy_to` had made, for `recover_orphans`. Restore the old file instead if
  a backup is good: the stale-record and floor rules above apply.
- **Conditional expunge.** `MailStore::expunge` and `Maildrop::expunge` remove the `\Deleted` messages of a folder
  (or the ones among `only`), reading the flags in the same step under the account's lock that `update_flags` and
  `update_flags_many` take. A caller that listed, chose and then removed, as `remove_many` asks, can remove a
  message whose `\Deleted` another session cleared in between; this cannot. One state save, one directory sync,
  files first and state after, as for `remove_many`. The holder of the maildrop may name any folder; others get
  `Locked` for the inbox while it is held.
- **A view that is stale.** `open`, `update_flags`, `update_flags_many`, `move_to` and `copy_to` find a message by
  its identifier alone, and an identifier follows the message into whatever folder it is in now. A session that
  listed a folder, and whose message another session has since moved, would copy, flag, read or move a message of
  another folder, where IMAP would have the session told that the message is gone (an EXPUNGE response, RFC 9051
  section 7.5.1). The scoped
  variants `open_in`, `update_flags_in`, `update_flags_many_in`, `move_to_from` and `copy_to_from` take the folder the
  caller means and answer `NoSuchMessage` unless the message is in it, the check made under the account's lock that
  does the work, so no mover can come between. A folder that does not exist is `NoSuchFolder`, which for a session
  is "the selected folder is gone"; in a batch (`update_flags_many_in`) it fails the whole batch before anything
  changes, while a message of another folder fails alone. The cost is that of the unscoped call. The defaults answer
  `NotSupported` and never fall back to the unscoped call: a `list` followed by it is the race again. The unscoped
  calls stay for callers that hold no folder (POP3, a webmail that goes by identifier); an IMAP session should use
  the scoped ones. Not scoped: `remove` (a POP3 call) and `expunge` (which already takes the folder).
- **Restoring the state directory from a backup** takes the counters back, and identifiers given out since are given
  again. The store cannot see that.

Still missing from the trait, and needed before an IMAP server or a webmail that writes mail:

- **Keywords**, beyond the five system flags.
- **Folder hierarchy and subscriptions.** A folder name is opaque; an IMAP server also has to refuse or
  normalise names that are not Net-Unicode (RFC 9051 section 5.1).
- **Notice of change.** A caller lists again.
- **Cost.** A listing scans the mailbox directory, and a call without a held maildrop looks at the delivery
  directories for the case of their names. A state is read when its file changed, a message is found by an index
  and a flag change is a save with syncs (one for a batch). That suits thousands of messages, not hundreds of
  thousands.

## What an application cannot change

The traits only choose among things the protocols allow. They cannot turn on relaying for strangers, accept a
password outside TLS against the server's setting, drop the postmaster, or raise a limit past the server's bound.
The server checks what comes back: account names stay safe as path components, reply texts stay one clean line, and
an answer that says it cannot tell becomes "try later". No server sets a deadline on a trait call: an implementation
that asks something elsewhere bounds that itself. No trait receives more of a message or a secret than its job
needs, and none of them logs either.

## Configuration

The server's configuration file keeps what concerns the protocols: listeners, TLS, limits, resolvers, routing and
the sender checks. An application reads its own configuration, and the server's file does not grow a section for
each one.

## Where the traits live

`Identity`, `Directory` and `MailStore` serve SMTP, POP3, IMAP and webmail alike, so they belong in one small crate
that none of the protocol crates depends on: `mxkit-host`, using `std`, with no sockets. `MessagePolicy`
is SMTP's and stays in `smtpkit-server`. A test keeps the crates of this workspace free of `mxkit-host`; the protocol
crates of the sibling repositories have no such test yet. `Directory` is for now in `smtpkit-server`.

## How an application plugs in

1. **A Rust trait, compiled in.** A program builds the server with its own implementations. It works today for the
   two existing traits and is the place to start.
2. **A separate process**, over a small local protocol. It lets an identity or policy product be written in any
   language and fail on its own. Design it when there is a second implementation to shape it.
3. **WebAssembly modules inside the server.** This needs a WebAssembly runtime, which the portfolio does not have,
   and a third-party one breaks its dependency rule. Leave it until wanted; it can implement the same traits.

`wasihost` is not that runtime. It lets a WebAssembly program **in a browser** open TCP connections and read a
directory through a helper on the same machine. That suits a different product: a local mail client in the browser,
built from these protocol crates, which all compile for `wasm32-unknown-unknown` (built 2026-12-14; nothing was run
in a browser). Such a client needs an IMAP server to talk to and renders hostile mail in script. It does not replace
the server-rendered webmail in `mxweb/docs/webmail-design.md`, which would be another caller of `Identity` and
`MailStore`.

## Order of work

1. `Directory` in `smtpkit-server`, with the present routing table as its first implementation. No behaviour changes.
   Done.
2. `MailStore` and `Identity` in `mxkit-host`, with the delivery store and the users file behind them. Done:
   `UsersFile` reads the file `smtpkit-server` reads. That server still checks with its own `Credentials`.
3. The webmail, as the first reader of both. It shows whether the interfaces are right.
4. `MessagePolicy`, with filing into folders, once the store has folders.
5. A POP3 server over the same traits, then IMAP. The POP3 server is built: `pop3kit-server`.

## Questions for the owner

- Is `mxkit` the right home for `mxkit-host`, or should it be a project of its own? It is there for now. It uses
  files and the clock, which `AGENTS.md` invariant 3 keeps out of the library crates of this workspace.
- Is `SendAs` in place of a `bool` accepted?
- Must POP3, IMAP and the webmail be able to run as separate programs over one state directory? That needs a newer
  compiler for the file lock, or another way to share.
- Which identity source matters first after the users file?
- Does the webmail stay a sibling that reads the store, or move to Rust and use `MailStore` directly, as
  `mxweb/docs/webmail-design.md` recommends? The second is what makes step 3 test the interfaces.
