# Keeping identity, mailbox and policy apart from the protocols

A proposal, 2026-12-14. Nothing described here as new exists yet, and no owner decision has been taken on it.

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
| Which addresses exist | `smtpkit-server`, `policy::Policy` | a concrete struct filled from the configuration file |
| Accept or refuse a message | `smtpkit-server`, the sender checks | fixed; settings choose whether a failure refuses |
| Reading stored mail | `smtpkit/docs/store.md` | a file layout, with no code interface |
| POP3 and IMAP decisions | `pop3kit`'s `Request`, `imapkit`'s `ServerEvent` | the protocol asks and the caller answers; no program does yet |

So two seams are already right, and three are missing: the directory, the message decision and the mail store.

## The traits

The signatures show the shape. They are not compiled, and names will change in use.

### Identity

```rust
pub trait Identity: Send + Sync {
    /// Takes as long for an unknown name as for a known one.
    fn check_password(&self, username: &str, password: &[u8]) -> Verdict;
    /// What SCRAM verifies against; `None` when this source cannot do SCRAM.
    fn scram(&self, username: &str, hash: ScramHash) -> Option<ScramCredentials>;
    /// A bearer token (OAUTHBEARER).
    fn check_token(&self, token: &[u8]) -> Verdict;
}
```

`Verdict` is the server's present one: accepted as an account, refused, or unavailable. Sources differ in what they
can do. A directory that only checks passwords cannot serve SCRAM, and a token issuer serves neither, so a server
announces only the mechanisms its identity source supports. `smtpkit-server` offers `PLAIN` alone today.

Possible implementations: the present users file, an LDAP directory, an OpenID Connect issuer, Windows accounts.

### Directory

```rust
pub trait Directory: Send + Sync {
    /// Asked for each recipient of a domain this host serves.
    fn resolve(&self, local: &str, domain: &str) -> Resolution;
    /// Whether `user` may send as this address.
    fn may_send_as(&self, user: &Account, local: &str, domain: &str) -> bool;
}

pub enum Resolution {
    /// One mailbox, or several for a group. The server bounds the number.
    Deliver(Vec<Account>),
    Unknown,
    TryLater,
}
```

This replaces the routing table inside `Policy`. `TryLater` matters: a directory that is down must not turn into
"no such user". The server keeps the postmaster rule itself (RFC 5321 section 4.5.1), so no directory can drop it.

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
    fn list(&self, account: &Account, folder: &Folder) -> Result<Listing, StoreError>;
    fn open(&self, account: &Account, id: &MessageId) -> Result<Box<dyn Read + Send>, StoreError>;
    fn set_flags(&self, account: &Account, id: &MessageId, flags: Flags) -> Result<(), StoreError>;
    fn move_to(&self, account: &Account, id: &MessageId, folder: &Folder) -> Result<(), StoreError>;
    fn remove(&self, account: &Account, id: &MessageId) -> Result<(), StoreError>;
}
```

This is the one to design with all its readers in view, because the protocols ask more of a store than a webmail
does:

- IMAP needs unique identifiers that last across sessions, and a way to tell when they did not
  (RFC 9051 section 2.3.1.1).
- POP3 takes an exclusive-access lock on the maildrop for a session (RFC 1939 section 4), and its `UIDL` extension
  needs identifiers that persist (section 7).

So `Listing` carries each message's identifier, size, arrival time and flags, and the identifier is the store's, not
a file name that a reader invents. `docs/store.md` forbids a reader to change anything in the delivery store, so an
implementation over it keeps flags, folders and identifiers in a directory of its own. Delivery stays `Delivery`.

## What an application cannot change

The traits only choose among things the protocols allow. They cannot turn on relaying for strangers, accept a
password outside TLS against the server's setting, drop the postmaster, or raise a limit past the server's bound.
The server checks what comes back: account names stay safe as path components, reply texts stay one clean line, and
a call that fails or takes too long becomes "try later". No trait receives more of a message or a secret than its job
needs, and none of them logs either.

## Configuration

The server's configuration file keeps what concerns the protocols: listeners, TLS, limits, resolvers, routing and
the sender checks. An application reads its own configuration, and the server's file does not grow a section for
each one.

## Where the traits live

`Identity`, `Directory` and `MailStore` serve SMTP, POP3, IMAP and webmail alike, so they belong in one small crate
that none of the protocol crates depends on: proposed `mxkit-host`, using `std`, with no sockets. `MessagePolicy`
is SMTP's and stays in `smtpkit-server`. A test on the dependency graph should keep the protocol crates free of
both.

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
2. `MailStore` and `Identity` in `mxkit-host`, with the delivery store and the users file behind them.
3. The webmail, as the first reader of both. It shows whether the interfaces are right.
4. `MessagePolicy`, with filing into folders, once the store has folders.
5. A POP3 server over the same traits, then IMAP.

## Questions for the owner

- Is `mxkit` the right home for `mxkit-host`, or should it be a project of its own?
- Which identity source matters first after the users file?
- Does the webmail stay a sibling that reads the store, or move to Rust and use `MailStore` directly, as
  `mxweb/docs/webmail-design.md` recommends? The second is what makes step 3 test the interfaces.
