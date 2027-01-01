# mxkit: what the mail protocol kits share

Written 2026-12-12.

## The family

| Repository | What | Order |
|---|---|---|
| `smtpkit` | SMTP client and server protocol | first: the hosted server |
| `mxkit` (this) | lines, dot-stuffing, base64, message and MIME, SASL | as the server needs it |
| `pop3kit` | POP3 client and server protocol | after the SMTP server |
| `imapkit` | IMAP protocol | after the SMTP server |
| `mxweb` | optional webmail in Python, a plan directory | after the server stores mail |

Rust, sans-I/O, no `unsafe`, no third-party dependency: the convention of the sibling kits (`httpkit`, `dnskit`,
`tlskit`, `sshkit`). One repository per protocol, and one workspace for what two or more of them share.

## Reused, and missing

| Need | Sibling | State on 2026-12-12 |
|---|---|---|
| HMAC, SHA-1, SHA-256 | `cryptokit` | used by `mxkit::sasl` |
| PBKDF2 | `cryptokit` | open row there; `Hi()` is written in `mxkit::sasl` |
| TLS for STARTTLS | `tlskit` | not used yet; its README calls its server roles test peers |
| DNS, MX lookup | `dnskit` | not used yet |
| IDNA for internationalised addresses | `certpath` has Rust code, `idnawire` is Python | no Rust kit to depend on |
| Unicode tables for SASLprep | `tools/gen_saslprep.py` | generated from RFC 3454 and the Unicode 3.2 database |
| MD5 for CRAM-MD5 | `cryptokit`, opt-in feature | behind `mxkit`'s `cram-md5` feature |

## The web interface

Optional and outside the Rust build: `../mxweb/PLAN.md`. It runs as WSGI, with `rustgi` (the owner's choice) as an
optional extra. No crate here depends on Python or on a web framework.

## mxkit-message: design

Internet message format and MIME, `no_std` with `alloc`, sans-I/O, over the core modules of `mxkit` only.
Since the crates were folded (2027-01-01) it is the module `mxkit::message`, behind the feature `message`.

| Module | Holds |
|---|---|
| `header` | `HeaderReader` (incremental, built on `LineBuffer`), `parse` for a complete entity, `Header`/`Field`, `write_field` |
| `mime` | `ContentType`, `Disposition`, RFC 2231 parameters, read and written |
| `transfer` | `TransferEncoding`, quoted-printable both ways, base64 bodies |
| `encoded_word` | decode for `*text` fields, phrases, comments or one word at a time, and encode |
| `multipart` | `split`, `compose` and the `Entity` tree, encapsulated messages on request |
| `address` | mailbox and address lists, groups, `AddrSpec`; writing a phrase and one mailbox |
| `builder` | a whole message and its envelope, over the writers below and above |
| `date`, `id` | date and time values, read and written; message identifiers |
| `occurrence` | the per-field limits, checked only when asked |
| `structured` | the lexer, error and list limits of the structured fields |
| `charset` | US-ASCII, UTF-8, ISO-8859-1 |

Choices that shape the API:

- **Octets first.** A `Field` keeps what arrived, folding included, because signatures and forwarding need it.
  Text is a view derived from it. Bodies are borrowed from the caller's buffer; only header sections are copied.
- **Report, do not guess.** Unknown charsets and encodings keep their octets or their literal text and are named.
  Damaged transfer encodings still decode, with a flag, because a reader has to show something.
- **Refuse what two readers would split differently.** Bare CR or LF in headers, repeated Content-Type, repeated
  parameters, an encoded multipart and near-miss delimiter lines are errors, not repairs.
- **Every growth has a bound.** `Limits` (line, section, fields), `MAX_PARAMETERS`, `EntityLimits` (depth, parts)
  with `DEPTH_CEILING` above any caller's setting. Decoders never produce more than they are given.
- **Writing is separate from parsing.** The writers refuse controls, so decoded input cannot be echoed back into
  a new header line.

- **Structured fields refuse control characters.** The obsolete syntax allows them in quotes and comments; a
  display name with an escape sequence is not worth passing on. A wrong day of the week is reported instead,
  because real mail has them.
- **New reading is a new method.** `Entity::parse_with_messages` walks into encapsulated messages, so `parse` and
  the public types stay as the sibling kits use them.

- **A name is never written raw.** `write_mailbox` and `write_phrase` choose atoms, a quoted string or encoded
  words from what the name holds, and refuse controls and characters that reorder text.

- **The builder returns data.** It depends on no transport: the envelope is a sender, recipients and whether
  `SMTPUTF8` is needed. Bodies are 7bit, quoted-printable or base64, so the message needs no `8BITMIME`, and its
  boundaries hold `=_`, which none of the three can put at the start of a line.

Not yet: writing groups, resent fields, `Sender`, `In-Reply-To` and `References`, which no row asks for. A list of mailboxes is the mailboxes joined with `, `.

## `mxkit-host`: what a server asks of its host

The design, and what building it showed, is in `docs/host-layers.md`. It is the one crate here that is not sans-I/O:
`std`, files and the clock, no socket. It depends on `mxkit` for base64 and, by its feature `sasl`, for the SCRAM types, on `cryptokit` for the constant-time comparison, and no protocol crate depends
on it.

| Module | Holds |
|---|---|
| `account` | `Account`, safe as a path component, by the rules of `smtpkit/docs/store.md` |
| `identity` | the `Identity` trait |
| `users` | `UsersFile`: the users file of `smtpkit-server`, checked without depending on `smtpkit` |
| `store` | the `MailStore` and `Maildrop` traits, folders, flags, identifiers |
| `dir` | `DirMailStore`: the delivery store read and deleted from, and a state directory with one file for each account |

The delivery store's names, links and permissions are checked on every use, not once. State is replaced by writing a
new file and renaming it over the old, and is on disk before an identifier in it is handed out.

## `mxkit-sasl`: SASL mechanisms

The module `mxkit::sasl`, behind the feature `sasl` (a crate of its own until 2027-01-01).

Mechanism octets only. The protocol crate carries the mechanism name, the base64 form (`mxkit::base64`), the
empty-response and no-response spellings (`=` in SMTP and IMAP), the abort line `*`, and the outcome.

**Client.** One trait, `ClientMechanism`: `name`, `initial_response` (`None` for a server-first mechanism), `respond`,
`success(additional_data)`. A client-first mechanism also answers the empty challenge, so a protocol without an
initial-response field needs no special case. A session is authenticated only when `success` returns `Ok`: for SCRAM
that requires the server's signature, whether it came as success data or as a last challenge (answered empty). Any
error ends the mechanism for good.

**Choosing.** `Selector` takes the advertised names and what the client has, prefers `-PLUS`, and never picks
PLAIN, LOGIN, OAUTHBEARER or XOAUTH2 without TLS. LOGIN, XOAUTH2 and CRAM-MD5 are picked only when the caller allows
them, and only when nothing better is offered.

**Older mechanisms.** `LoginClient`, `XOAuth2Client` and `CramMd5Client` (cargo feature `cram-md5`) are client only.

**Server.** No common trait, because each mechanism needs a different lookup: `PlainRequest::parse`,
`external_authzid`, `anonymous_trace`, `OAuthRequest::parse` with `oauth_error_result`, and the `ScramServer` machine
(`client_first`, `server_first(credentials)`, `client_final`). Authorization (may this user act as that identity) is
always the caller's. `ScramCredentials::decoy` answers for a user who does not exist, from a secret the caller
keeps.

**Secrets.** Responses and passwords are `Secret`: redacted `Debug`, overwritten on drop (best effort). Errors carry
fixed strings and SCRAM's own `e=` values, never input. Proofs and signatures are compared with
`cryptokit::ct::eq`.

**Randomness and channel binding** come from the caller: nonces are arguments (16 to 256 printable characters), and
`-PLUS` takes the binding type and data from the TLS layer.

**Limits.** 1024 octets per identity or password, 8 KiB per SCRAM message, 32 KiB per OAUTHBEARER request, 16 KiB per
token, iteration counts 4096 to 1,000,000 (adjustable).

**Stricter than the RFCs, on purpose.** CR and LF are refused in PLAIN and EXTERNAL identities and passwords,
received ones included. ANONYMOUS refuses all right-to-left text rather than check its direction.

**SASLprep.** `saslprep_stored` and `saslprep_query` (RFC 4013) are public, for SCRAM here and for protocol crates.
SCRAM prepares a user name as a query and a password as a stored string; a server prepares the name it looks up and
hashes what it received. The tables are generated by `tools/gen_saslprep.py`: the stringprep tables from the text of
RFC 3454, and normalization form KC from the Unicode 3.2 database Python carries.

**Crypto.** HMAC, SHA-1, SHA-256 and, behind `cram-md5`, MD5 are `cryptokit`'s. `Hi()` is written here over its HMAC (cryptokit's PBKDF2 row
is open).
