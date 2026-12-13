# mxkit

What the mail protocol kits share, in Rust: sans-I/O, no `unsafe`, no third-party dependency.

| Crate | What |
|---|---|
| `mxkit-core` | bounded CRLF line framing, dot-stuffing, base64 |
| `mxkit-message` | Internet message format and MIME: header sections, addresses, dates, message identifiers, transfer encodings, encoded words, parameters and multipart, read and written |
| `mxkit-sasl` | SASL: PLAIN, EXTERNAL, ANONYMOUS, OAUTHBEARER, SCRAM-SHA-1 and SCRAM-SHA-256, and the choice among them |

Not published. `ROADMAP.md` says what is built (99 rows) and what is not (4 rows: LOGIN, XOAUTH2, CRAM-MD5 and
non-ASCII SCRAM credentials). Siblings: `smtpkit`,
`pop3kit`, `imapkit`, and `mxweb` (a webmail plan).

## Develop

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test
    cargo doc --no-deps

`mxkit-sasl` needs a `cryptokit` checkout beside this one. Minimum supported Rust version: 1.85.
