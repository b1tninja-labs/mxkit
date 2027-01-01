# mxkit

What the mail protocol kits share, in Rust: no `unsafe`, no third-party dependency, and sans-I/O but for `mxkit-host`.

Two crates. `mxkit` is the protocol side; its parts beyond the first are cargo features, off unless asked for.

| Crate, module | What |
|---|---|
| `mxkit` | always built: bounded CRLF line framing, dot-stuffing, base64 |
| `mxkit::message` (feature `message`) | Internet message format and MIME: header sections, addresses, dates, message identifiers, transfer encodings, encoded words, parameters and multipart, read and written; a whole message with attachments and its envelope (`builder`) |
| `mxkit::sasl` (feature `sasl`) | SASL: PLAIN, EXTERNAL, ANONYMOUS, OAUTHBEARER, SCRAM-SHA-1 and SCRAM-SHA-256, the older LOGIN, XOAUTH2 and CRAM-MD5 as clients, the choice among them, and SASLprep |
| `mxkit-host` | what a server asks of its host: the `Identity` and `MailStore` traits, `UsersFile` over the users file of `smtpkit-server`, and a store over the `smtpkit` delivery store. Uses files and the clock, opens no socket; no protocol crate depends on it (`docs/host-layers.md`) |

Not published. `ROADMAP.md` says what is built (214 rows, none open) and the choices still with the owner. Siblings:
`smtpkit`, `pop3kit`, `imapkit`, and `mxweb` (a webmail plan).

`Selector` never picks LOGIN, XOAUTH2 or CRAM-MD5 unless the caller allows it. CRAM-MD5 also needs the cargo feature
`cram-md5`, which turns on MD5 in `cryptokit`. SCRAM prepares non-ASCII user names and passwords with SASLprep
(Unicode 3.2), so a password with a newer character, such as most emoji, is refused.

The SASLprep tables are generated, from the repository root, with
`python tools/gen_saslprep.py <path to rfc3454.txt>`.

## Building a message

`mxkit::message::builder` (feature `message`) writes a message with text, HTML, attachments and inline images, and returns the envelope
to send it with, `Bcc` recipients included. The date, the `Message-ID` and the boundary seed come from the caller.
It also writes `Sender`, `In-Reply-To` and `References` (`Thread::reply_to` derives the last two from the
message being answered) and extra header fields such as `List-Unsubscribe`.
The example is in the module documentation (`cargo doc -p mxkit --features message --open`). Sending it is `smtpkit`'s job.

## Develop

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test
    cargo doc --no-deps --all-features

The `sasl` feature needs a `cryptokit` checkout beside this one. Minimum supported Rust version: 1.85.
