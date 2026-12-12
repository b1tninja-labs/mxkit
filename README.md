# mailkit

What the mail protocol kits share, in Rust: sans-I/O, no `unsafe`, no third-party dependency.

| Crate | What |
|---|---|
| `mailkit-core` | bounded CRLF line framing, dot-stuffing, base64 |
| `mailkit-message` | Internet message header sections and MIME: reading, header writing, transfer encodings, encoded words, multipart |
| `mailkit-sasl` | SASL: PLAIN, EXTERNAL, OAUTHBEARER, SCRAM-SHA-1 and SCRAM-SHA-256 |

Not published. `ROADMAP.md` says what is built (87 rows) and what is not (15 rows). Siblings: `smtpkit`,
`pop3kit`, `imapkit`, and `mxweb` (a webmail plan).

## Develop

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test
    cargo doc --no-deps

`mailkit-sasl` needs a `cryptokit` checkout beside this one. Minimum supported Rust version: 1.85.
