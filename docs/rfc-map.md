# RFC map

Status, successors and errata checked through `primarysource` on 2026-12-12; the sections added for the M2 and M3
rows were read on 2026-12-13.

The headings `mxkit-core`, `mxkit-message` and `mxkit-sasl` below are the core modules, the module `message` and the
module `sasl` of the crate `mxkit`.

## mxkit-core

| RFC | title | status | obsoletes / updated by | errata checked (which matter) | what we take from it | milestone |
|---|---|---|---|---|---|---|
| RFC 5321 | Simple Mail Transfer Protocol | DRAFT STANDARD, current | obsoletes 2821; updated by 7504 | 3 verified, none in §2.3.8, §4.1.1.4, §4.5.2 | CRLF line rule, bare CR and LF refusal, dot transparency; answering an over-long line (§4.5.3.1.9) | M0 |
| RFC 1939 | Post Office Protocol - Version 3 | INTERNET STANDARD (STD 53), current | obsoletes 1725; updated by 1957, 2449, 6186, 8314 | 2 verified, none in §3 | byte-stuffing of multi-line responses | M0 |
| RFC 4648 | The Base16, Base32, and Base64 Data Encodings | PROPOSED STANDARD, current | obsoletes 3548 | 4 verified, all editorial (one in §3.5) | base64 alphabet, padding, strict and lenient decoding | M0 |



## mxkit-message

| RFC | title | status | obsoletes / updated by | errata checked (which matter) | what we take from it | milestone |
|---|---|---|---|---|---|---|
| 5322 | Internet Message Format | Draft Standard, current | obsoletes 2822; updated by 6854 | 8 verified: 1908 (obs-FWS, whitespace-only folded lines), 6639 (space before obsolete zone, M2), 1905 (obs-unstruct), 3979 (Received); 1766, 2515, 2579, 6920 editorial | §2 lines, fields, folding and limits; §3.2 lexical tokens; §3.3 dates, read and written; §3.4 addresses, read and written (one mailbox); §3.6 occurrence table, identifiers, resent fields; §4.3 to §4.5 obsolete dates, addresses and identifiers (bare CR, LF and controls not accepted) | M1, M2 |
| 2045 | MIME Part One: message body format | Draft Standard, current | obsoletes 1521, 1522, 1590; updated by 2184, 2231, 5335, 6532 | 3 verified: 512 (tspecials), 2586 (comments allowed in MIME fields); 7120 editorial | §5 Content-Type and default; §6 transfer encodings, quoted-printable, base64 | M1 |
| 2046 | MIME Part Two: media types | Draft Standard, current | obsoletes 1521, 1522, 1590; updated by 2646, 3798, 5147, 6657, 8098 | 10 verified: 508 (discard-text); others editorial or examples, none changes splitting | §5.1 multipart syntax, nesting, digest default, composing (§5.1.1); §5.2.1 message/rfc822; for building, §4.1.1 line breaks in text and §5.1.4 alternative order (erratum 6800, about receivers) | M1, M3 |
| 2047 | MIME Part Three: non-ASCII header text | Draft Standard, current | obsoletes 1521, 1522, 1590; updated by 2184, 2231 | 2 verified: 506 (backslash in especials, applied), 504 (no backslash in a word in a comment, applied) | §2 syntax and lengths; §4 B and Q; §5 where words may appear, rule 3 for a written display name; §6 recognition and errors; §8 examples | M1, M2 |
| 2049 | MIME Part Five: conformance and examples | Draft Standard, current | obsoletes 1521, 1522, 1590 | 1 verified: 3933 (recognition reference); text not read | conformance checklist, to be read before claiming conformance | M3 |
| 2231 | Parameter value and encoded word extensions | Proposed Standard, current | obsoletes 2184; updates 2045, 2047, 2183 | 5 verified: 477, 478, 7326 (ABNF, applied), 590 (example semicolons, used in test); 476 editorial | §3 continuations; §4 charset, language, percent escapes, read and written; §5 language in words; §7 ABNF | M1, M3 |
| 2183 | Content-Disposition | Proposed Standard, current | obsoletes 1806; updated by 2184, 2231 | 3 verified: 3847 (stray semicolon in example); 485, 1457 editorial | §2 syntax, disposition types, file name handling | M1 |
| 6532 | Internationalized Email Headers | Proposed Standard, current | obsoletes 5335; updates 2045 | 1 verified: 3153 editorial | §3 UTF-8 in fields, 998 octets and 78 characters, message/global and its encodings (§3.7) | M1, M3 |
| 2387 | The MIME Multipart/Related Content-type | Proposed Standard, current | none listed | 1 verified: 5578 (`type` is required in the ABNF, written) | §3 the `type` parameter and the root as first part | M3 |
| 2392 | Content-ID and Message-ID URLs | Proposed Standard, current | none listed | 2 verified: 454, 6176 (both in examples) | §2 the `cid:` URL of an inline part (documented for the caller) | M3 |
| 2369 | URLs for mail list commands in header fields | Proposed Standard, current | none listed | none | §2 angle-bracketed URLs separated by commas, white space inside ignored; §3.2 `List-Unsubscribe`, an example of a caller's extra field (the builder does not check its syntax) | M3 |
| 6657 | charset defaults for text types | Proposed Standard, current | updates 2046 | none | §3 subtype-specific defaults; §4 text/plain stays US-ASCII | M1 |
| 6854 | group syntax in From and Sender | Proposed Standard, current | updates 5322 | none | group syntax in From, Sender and their resent forms (§2) | M2 |
| 6530 | Internationalized Email framework | Proposed Standard, current | obsoletes 4952, 5504, 5825 | none; text not read | background for UTF-8 mail | - |
| 3629 | UTF-8 | Internet Standard, current | obsoletes 2279 | none; text not read | the UTF-8 that `core::str` validates | M1 |

Status, successors and "updated by" from `rfc_info`; errata from `rfc_errata` (verified ones).


Out of scope, deliberately:

- RFC 4289 (MIME Part Four, BCP 13): registration procedures; nothing to implement. Text not read.
- RFC 6531 (SMTPUTF8): a transport extension; it belongs to `smtpkit`. The builder only says when it is needed
  (§3.2, read 2026-12-28).
- RFC 2646, 3798, 5147 and 8098, which `rfc_info` lists as updating RFC 2046: they concern particular media types,
  not message structure. Not read, status not checked.
- Obsolete predecessors (2822, 2184, 1521, 1522, 1590, 5335, 1806): replaced by the rows above.

Read for `builder` on 2026-12-28: RFC 5322 §2.1.1, §3.3, §3.6.1, §3.6.3, §3.6.4; RFC 2045 §2.7, §4, §6.4, §7.

Read again for `builder` replies, `Sender` and extra fields: RFC 5322 §2.2, §3.6.2, §3.6.4, §3.6.8; RFC 2369 §2,
§3.2 (`rfc_info`, `rfc_errata`: none). No verified erratum of 5322 touches §3.6.2, §3.6.4 or §3.6.8. The envelope
sender being the `Sender` address, the limits on references and extra fields, and which identifiers a long
conversation keeps are choices of this crate, not of those sections.

## mxkit-sasl

| RFC | title | status | obsoletes / updated by | errata checked (which matter) | what we take from it | milestone |
|---|---|---|---|---|---|---|
| 4422 | Simple Authentication and Security Layer (SASL) | Proposed Standard | obsoletes 2222 | none | the exchange, initial response, success data, names (§3.1); Appendix A is EXTERNAL (§3, §4, Appendix A read) | M1 |
| 4616 | The PLAIN SASL Mechanism | Proposed Standard | updates 2595; updated by 8996 (TLS versions) | 1 verified, editorial | message, 255-octet minimum (§2, §4) | M1 |
| 7628 | SASL Mechanisms for OAuth | Proposed Standard | none | 0 verified; 8564 reported (examples print `user=` where `a=` is meant, followed), 8637 reported (example tag) | OAUTHBEARER (§3, §4); OAUTH10A not built | M1 |
| 6750 | OAuth 2.0 Bearer Token Usage | Proposed Standard | updated by 8996, 9700 | 0 verified, 4 on file | `b64token` syntax (§2.1); token issue and lifetime are the caller's | M1 |
| 5802 | SCRAM SASL and GSS-API Mechanisms | Proposed Standard | updated by 7677, 9266 | 3 verified: 2640 (who may act as whom), 2651 (nonce parts are one or more characters), 2652 (refuse salts under 2); 3472 rejected | SCRAM (§2 to §7, §9) | M1 |
| 7677 | SCRAM-SHA-256 and SCRAM-SHA-256-PLUS | Proposed Standard | updates 5802; updated by 9266 | none | SHA-256 variant, vector, 4096 floor (§3, §4) | M1 |
| 9266 | Channel Bindings for TLS 1.3 | Proposed Standard | updates 5801, 5802, 5929, 7677 | none | `tls-exporter` is the binding over TLS 1.3 (§2 to §4); the data comes from the TLS layer | M1 |
| 5929 | Channel Bindings for TLS | Proposed Standard | updated by 9266 | 0 verified, 1 on file | names `tls-unique`, `tls-server-end-point` only (text not read) | M1 |
| 5801 | GS2 Mechanism Family | Proposed Standard | updated by 9266 | 2 verified, both GSS-API C bindings, not used | GS2 header and `saslname` (§4) | M1 |
| 2104 | HMAC | Informational | updated by 6151 | 1 verified (not examined; cryptokit implements it) | via cryptokit | M1 |
| 8018 | PKCS #5 v2.1 | Informational | obsoletes 2898; updated by 9579, 9879 | 4 verified (not examined) | `Hi()` is PBKDF2 with one block; implemented from RFC 5802 §2.2 (text of 8018 not read) | M1 |
| 4505 | ANONYMOUS SASL Mechanism | Proposed Standard | obsoletes 2245 | none | trace string (§2, §3) | M2 |
| 3454 | stringprep | Proposed Standard, obsolete | obsoleted by 7564 | 1 verified (806, about the table format) | the tables the "trace" profile names (C.2 to C.9, D.1) and the bidirectional rule (§6); for SASLprep, tables A.1, B.1, C and D generated from the text, stored strings and queries (§7). Erratum 4577 (held) not applied | M2, M3 |
| 2195 | IMAP/POP AUTHorize Extension (CRAM-MD5) | Proposed Standard | obsoletes 2095 | none | the CRAM-MD5 client (§2): server first, `msg-id` challenge, lower-case hexadecimal HMAC-MD5. IANA usage: LIMITED | M2 |
| 4013 | SASLprep | Proposed Standard, obsolete | obsoleted by 7613 | 1 verified (1812: the list is of prohibited output, applied) | the profile (§2) and its examples (§3); what SCRAM's `Normalize` names | M3 |
| 8265 | PRECIS usernames and passwords | Proposed Standard | obsoletes 7613 (which obsoleted 4013) | 0 verified, 1 on file | OpaqueString (§4.2), for SASL-D3 | M3 |

SASL rows (checked 2026-12-12 with `rfc_info` and `rfc_errata`).


Deliberately out of scope:

- DIGEST-MD5 (RFC 2831): moved to Historic by RFC 6331; no mail deployment should be offered it.
- GSSAPI and GS2 mechanisms, NTLM: need a Kerberos or NTLM stack the portfolio does not have.
- SASL security layers (RFC 4422 §3.7): none of the mechanisms here negotiates one; TLS does that work.
- OAUTH10A (RFC 7628 §3.3): signed requests, no mail provider demand known to us (not verified).

Sources that are not RFCs (not in primarysource; read on the web 2026-12-12 and again 2026-12-13):

- LOGIN: draft-murchison-sasl-login-00, expired 2003 individual draft,
  <https://www.ietf.org/archive/id/draft-murchison-sasl-login-00.txt>. The server speaks first, the client ignores
  what the challenges say, and the user name is under 64 characters.
- XOAUTH2: <https://developers.google.com/workspace/gmail/imap/xoauth2-protocol>. No search of the primarysource
  RFC, Open Specifications or draft collections found it. The initial response, the JSON error challenge and the
  empty answer to it; the test uses the page's example.
- Unicode 3.2.0 database: the normalization data of SASLprep is in no RFC. It is read from
  `unicodedata.ucd_3_2_0` of Python by `tools/gen_saslprep.py`.
- IANA SASL Mechanisms registry, <https://www.iana.org/assignments/sasl-mechanisms/sasl-mechanisms.xhtml> (the
  registry is not imported into primarysource): PLAIN, EXTERNAL, ANONYMOUS, OAUTHBEARER, SCRAM COMMON; CRAM-MD5
  LIMITED; LOGIN, DIGEST-MD5, XOAUTH, XOAUTH2 OBSOLETE.

## mxkit-host

Read 2026-12-14 for what a mail store has to give its readers. The protocols themselves are `pop3kit`'s and
`imapkit`'s to map.

| RFC | title | status | what we take from it |
|---|---|---|---|
| 9051 | IMAP4rev2 | Proposed Standard, current; no erratum on these sections | UID and UIDVALIDITY (§2.3.1.1), system flags (§2.3.2), INBOX and mailbox names (§5.1), RENAME: inferior names, highest-used UID preserved, new incarnation has another validity (§6.3.6), APPEND flags (§6.3.12), EXPUNGE (§6.4.3), COPY: flags and internal date preserved, no partial copy (§6.4.7), MOVE: each message moved or unaffected (§6.4.8), EXPUNGE response: how a removed message is reported (§7.5.1), literals and `CHAR8`/`literal8` (§9) |
| 9051 | IMAP4rev2 | as above; no verified erratum on §7.1 | `OVERQUOTA`: the user would be over quota after the operation (§7.1), what a server says for `StoreError::OverQuota` |
| 5321 | SMTP | Draft Standard, current; no verified erratum on §4.2.2, §4.2.5 | what delivery would answer for a full mailbox, not built: `452` insufficient storage, `552` exceeded storage allocation (§4.2.2); a 4yz after data leaves the message with the sender (§4.2.5) |
| 3463 | Enhanced status codes | Draft Standard, current; no verified erratum on §3.3 | `X.2.2` mailbox full is a persistent transient failure; `X.2.3` a message over a per-mailbox limit is permanent (§3.3) |
| 1939 | POP3 | Internet Standard, current; 2 verified on §7: 529 (a unique-id is never reused while the maildrop exists, applied) and 8627 editorial | exclusive-access lock (§4), no removal outside UPDATE and the report of one that failed (§6), unique-id form and persistence (§7), quotas (§8) |

`UsersFile` holds what `smtpkit`'s `docs/config.md` describes: `StoredKey` and `ServerKey` of RFC 5802 (§2.1, §3), checked
against a password as RFC 4616 §2 has a server do, with the work made equal for every name (RFC 5802 §9 on what a
server gives away).

The layout of the delivery store is no standard's: it is `smtpkit`'s `docs/store.md`.
