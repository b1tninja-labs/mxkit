# mxkit roadmap: the obligation matrix and the open decisions

Written 2026-12-12. The shared layer of the mail kits: `mxkit-core`, `mxkit-message`, `mxkit-sasl`, `mxkit-host`. Rows are
`Status | Obligation | Anchor | Test`, the grammar `projecthub sync` reads for Rust projects; the row id leads the
Obligation cell. `[ok]` means the named test passes and would fail if the behaviour regressed; `[open]` means unbuilt,
with an `#[ignore]` stub. `crates/mxkit-core/tests/roadmap_rows.rs` checks both.

Count: **146 rows are `[ok]`, 9 are `[open]`**.

## Order across the mail family

The first use case is hosting an SMTP server (the owner, 2026-12-12). The `smtpkit` server path, and whatever it needs
from this workspace (header writing for the trace field, SASL for submission), comes before further work on `pop3kit`,
`imapkit` or the webmail (`mxweb`).

## Milestones

| Milestone | Scope |
|---|---|
| M0 | Bounded CRLF lines, dot-stuffing, base64 |
| M1 | Message header sections and MIME reading; PLAIN, EXTERNAL, OAUTHBEARER and SCRAM |
| M2 | Addresses, dates and structured fields; mechanism selection and the older SASL mechanisms |
| M3 | Composing and building messages; internationalised SASL strings |

## M0: shared core (`mxkit-core`)

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `core.line.crlf`: a line ends at CRLF and reads the same however the octets are split | RFC 5321 §2.3.8 | `crates/mxkit-core/tests/line.rs::crlf_lines_survive_any_split` |
| [ok] | `core.line.bare`: a bare CR or LF is refused and the buffer stays refused | RFC 5321 §2.3.8, §4.1.1.4 | `crates/mxkit-core/tests/line.rs::bare_cr_and_lf_are_refused_for_good` |
| [ok] | `core.line.limit`: a line over the caller's limit is refused without waiting for its end | RFC 5321 §2.3.8 | `crates/mxkit-core/tests/line.rs::the_limit_counts_crlf_and_needs_no_terminator_to_trip` |
| [ok] | `core.line.recover`: after an over-long line a caller can discard to the next CRLF and go on, bare CR and LF still refused, so a server can answer 500 instead of closing | RFC 5321 §4.5.3.1.9 | `crates/mxkit-core/tests/line.rs::an_over_long_line_can_be_discarded_and_reading_goes_on` |
| [ok] | `core.line.take`: counted octets can be taken raw between lines, and the unread count is visible for the STARTTLS check | RFC 5321 §2.3.8 | `crates/mxkit-core/tests/line.rs::take_returns_raw_octets_and_line_reading_resumes` |
| [ok] | `core.line.debug`: the debug form of the input buffer never holds buffered octets | AGENTS.md invariant 7 | `crates/mxkit-core/tests/line.rs::debug_output_never_holds_buffered_octets` |
| [ok] | `core.dot.stuff`: a leading dot is doubled and the block ends with a dot line | RFC 5321 §4.5.2, RFC 1939 §3 | `crates/mxkit-core/tests/dot.rs::leading_dots_are_doubled_and_the_block_is_terminated` |
| [ok] | `core.dot.roundtrip`: a stuffed block reads back to its content | RFC 5321 §4.5.2, RFC 1939 §3 | `crates/mxkit-core/tests/dot.rs::what_is_stuffed_reads_back` |
| [ok] | `core.dot.bare`: content holding a bare CR or LF is never written | RFC 5321 §2.3.8 | `crates/mxkit-core/tests/dot.rs::bare_line_breaks_are_never_sent` |
| [ok] | `core.base64.vectors`: encoding and decoding agree with the published vectors | RFC 4648 §4, §10 | `crates/mxkit-core/tests/base64.rs::rfc4648_vectors_both_ways` |
| [ok] | `core.base64.strict`: protocol arguments decode only when canonical | RFC 4648 §3.2, §3.3, §3.5 | `crates/mxkit-core/tests/base64.rs::strict_decoding_refuses_what_is_not_canonical` |
| [ok] | `core.base64.lenient`: the MIME decoder skips octets outside the alphabet | RFC 4648 §3.3 | `crates/mxkit-core/tests/base64.rs::lenient_decoding_skips_what_is_outside_the_alphabet` |

## M1 message: header sections

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.header.unfold`: A header section is split into fields that unfold by removing CRLF only, with every received octet preserved and the body returned untouched. | RFC 5322 §2.2.3 | `crates/mxkit-message/tests/header.rs::unfolds_and_preserves_octets` |
| [ok] | `msg.header.incremental`: A header section delivered in two pieces cut at any offset parses the same as delivered whole. | RFC 5322 §2.1 | `crates/mxkit-message/tests/header.rs::split_at_every_offset` |
| [ok] | `msg.header.octetwise`: A header section fed one octet at a time parses, and the body octets come out in order. | RFC 5322 §2.1 | `crates/mxkit-message/tests/header.rs::one_octet_at_a_time` |
| [ok] | `msg.header.obs-fws`: A folded line holding only white space continues its field and does not end the section. | RFC 5322 §4.2 (errata 1908) | `crates/mxkit-message/tests/header.rs::whitespace_only_folded_line_is_not_the_end` |
| [ok] | `msg.header.no-body`: A complete part with no empty line is all header section, even when its last CRLF belongs to a delimiter. | RFC 2046 §5.1.1 | `crates/mxkit-message/tests/header.rs::section_without_blank_line` |
| [ok] | `msg.header.utf8`: UTF-8 in a field body is preserved octet for octet. | RFC 6532 §3.2 | `crates/mxkit-message/tests/header.rs::utf8_values_are_kept` |
| [ok] | `msg.header.bare-newline`: A bare CR or bare LF in a header section is refused. | RFC 5322 §2.2 | `crates/mxkit-message/tests/header.rs::refuses_bare_cr_and_lf` |
| [ok] | `msg.header.field-name`: A line whose field name is missing or not ftext, or a fold before any field, is refused. | RFC 5322 §3.6.8 | `crates/mxkit-message/tests/header.rs::refuses_bad_field_lines` |
| [ok] | `msg.header.limits`: Line length, section size and field count are bounded by the caller. | RFC 5322 §2.1.1 | `crates/mxkit-message/tests/header.rs::limits_are_enforced` |
| [ok] | `msg.header.endless`: A section that never ends is refused while it is still arriving, and the error is permanent. | RFC 5322 §2.2.3 | `crates/mxkit-message/tests/header.rs::an_endless_section_is_stopped_while_arriving` |
| [ok] | `msg.header.duplicate`: A caller can require a field to occur at most once. | RFC 5322 §4.5 | `crates/mxkit-message/tests/header.rs::unique_fields` |

## M1 message: header writing

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.write.fold`: A written field folds only before white space, makes no line of white space alone and unfolds back to the value given. | RFC 5322 §3.2.2 | `crates/mxkit-message/tests/write.rs::folds_at_white_space_and_unfolds_back` |
| [ok] | `msg.write.width`: Written lines stay within 78 characters where white space allows it. | RFC 5322 §2.1.1 | `crates/mxkit-message/tests/write.rs::lines_stay_within_78_characters` |
| [ok] | `msg.write.utf8`: Non-ASCII is written only when asked for, and folding counts characters. | RFC 6532 §3.4 | `crates/mxkit-message/tests/write.rs::utf8_is_counted_in_characters_for_folding` |
| [ok] | `msg.write.injection`: CR, LF, NUL and other controls in a value, and bad field names, are refused with nothing written. | RFC 5322 §2.2 | `crates/mxkit-message/tests/write.rs::refuses_injection` |
| [ok] | `msg.write.line-limit`: A value that cannot be folded within 998 octets is refused. | RFC 6532 §3.4 | `crates/mxkit-message/tests/write.rs::refuses_what_cannot_fit_998_octets` |

## M1 message: Content-Type and Content-Disposition

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.mime.content-type`: Media type, subtype and parameter names are case-insensitive, and quoted and commented forms read the same. | RFC 2045 §5.1 | `crates/mxkit-message/tests/mime.rs::quoted_and_commented_forms_are_the_same` |
| [ok] | `msg.param.continuation`: Numbered parameter sections are joined in order. | RFC 2231 §3 | `crates/mxkit-message/tests/mime.rs::joins_continuations` |
| [ok] | `msg.param.extended`: Extended values give charset and language and have their percent escapes decoded before conversion. | RFC 2231 §4 | `crates/mxkit-message/tests/mime.rs::decodes_extended_values` |
| [ok] | `msg.param.charset`: A charset the crate does not convert is reported with the raw octets kept. | RFC 2231 §4 | `crates/mxkit-message/tests/mime.rs::unknown_charsets_are_reported_not_guessed` |
| [ok] | `msg.param.strict`: Repeated attributes, gapped or repeated sections, bad extended values and bad syntax are refused. | RFC 2231 §3 | `crates/mxkit-message/tests/mime.rs::refuses_broken_parameters` |
| [ok] | `msg.param.limit`: Parameter pieces are bounded and comment nesting uses no recursion. | RFC 5322 §3.2.2 | `crates/mxkit-message/tests/mime.rs::parameter_count_is_bounded` |
| [ok] | `msg.mime.boundary`: A boundary parameter is used only when it is 1 to 70 allowed characters not ending in a space. | RFC 2046 §5.1.1 | `crates/mxkit-message/tests/mime.rs::boundary_must_follow_the_grammar` |
| [ok] | `msg.mime.disposition`: Content-Disposition gives inline, attachment or another token with its parameters. | RFC 2183 §2 | `crates/mxkit-message/tests/mime.rs::content_disposition` |
| [ok] | `msg.mime.filename`: A suggested file name loses its directory path and is withheld when it holds controls or names a directory. | RFC 2183 §2.3 | `crates/mxkit-message/tests/mime.rs::file_names_lose_their_directories` |

## M1 message: transfer encodings

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.cte.mechanism`: The mechanism is a case-insensitive token, 7bit by default, and an unknown one is not decoded. | RFC 2045 §6.1 | `crates/mxkit-message/tests/transfer.rs::mechanisms_are_case_insensitive_tokens` |
| [ok] | `msg.qp.soft-break`: Quoted-printable soft line breaks are removed. | RFC 2045 §6.7 | `crates/mxkit-message/tests/transfer.rs::quoted_printable_soft_line_breaks` |
| [ok] | `msg.qp.decode`: The decoder drops trailing white space, keeps illegal sequences and reports the body as damaged. | RFC 2045 §6.7 | `crates/mxkit-message/tests/transfer.rs::quoted_printable_decoding` |
| [ok] | `msg.qp.encode`: The encoder escapes what rule 1 to 4 require and keeps lines within 76 characters. | RFC 2045 §6.7 | `crates/mxkit-message/tests/transfer.rs::quoted_printable_encoding` |
| [ok] | `msg.cte.round-trip`: Arbitrary octets survive quoted-printable in text and binary mode and base64. | RFC 2045 §6.2 | `crates/mxkit-message/tests/transfer.rs::round_trips` |
| [ok] | `msg.cte.base64`: A base64 body ignores octets outside the alphabet, ends at the first pad and reports damage. | RFC 2045 §6.8 | `crates/mxkit-message/tests/transfer.rs::base64_bodies` |

## M1 message: encoded words

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.word.decode`: B and Q words in UTF-8, US-ASCII and ISO-8859-1 decode, with white space between adjacent words dropped. | RFC 2047 §6.2 | `crates/mxkit-message/tests/encoded_word.rs::rfc_2047_examples` |
| [ok] | `msg.word.boundaries`: A word is recognised only between white space or the ends of the text. | RFC 2047 §6.1 | `crates/mxkit-message/tests/encoded_word.rs::a_word_needs_white_space_around_it` |
| [ok] | `msg.word.report`: An unknown charset or encoding, a malformed or overlong word and a word decoding to controls stay as written and are reported. | RFC 2047 §6.3 | `crates/mxkit-message/tests/encoded_word.rs::what_cannot_be_decoded_stays_and_is_reported` |
| [ok] | `msg.word.plain`: Text that needs no encoding is returned unchanged. | RFC 2047 §5 | `crates/mxkit-message/tests/encoded_word.rs::plain_text_is_not_encoded` |
| [ok] | `msg.word.encode`: Encoded output uses words of at most 75 characters holding whole characters, folds to lines of at most 76 and decodes back. | RFC 2047 §2 | `crates/mxkit-message/tests/encoded_word.rs::encodes_and_decodes_back` |
| [ok] | `msg.word.encode-refusal`: Controls and characters outside the chosen charset are refused. | RFC 2047 §5 | `crates/mxkit-message/tests/encoded_word.rs::encoding_refuses_controls_and_unrepresentable_text` |
| [ok] | `msg.charset.known`: Only US-ASCII, UTF-8 and ISO-8859-1 are converted and no alias is guessed. | RFC 2047 §6.2 | `crates/mxkit-message/tests/encoded_word.rs::only_the_three_charsets_are_known` |

## M1 message: multipart

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.multipart.example`: The simple multipart example splits into its preamble, two parts and epilogue, the CRLF before a delimiter belonging to the delimiter. | RFC 2046 §5.1.1 | `crates/mxkit-message/tests/multipart.rs::rfc_2046_simple_example` |
| [ok] | `msg.multipart.delimiters`: Transport padding, empty parts and a missing close delimiter are handled and truncation is reported. | RFC 2046 §5.1.1 | `crates/mxkit-message/tests/multipart.rs::delimiter_forms` |
| [ok] | `msg.multipart.ambiguous`: A line starting with the boundary that is no delimiter, or a delimiter after a bare CR or LF, is refused. | RFC 2046 §5.1 | `crates/mxkit-message/tests/multipart.rs::ambiguous_delimiters_are_refused` |
| [ok] | `msg.multipart.split-limits`: Invalid boundaries, bodies with no delimiter and too many parts are refused. | RFC 2046 §5.1.1 | `crates/mxkit-message/tests/multipart.rs::split_refuses_bad_boundaries_and_counts` |
| [ok] | `msg.entity.depth`: Nesting is bounded by the caller and by a fixed ceiling. | RFC 2046 §5.1.2 | `crates/mxkit-message/tests/multipart.rs::depth_is_bounded` |
| [ok] | `msg.entity.parts`: The number of parts is bounded over the whole tree. | RFC 2046 §5.1 | `crates/mxkit-message/tests/multipart.rs::part_count_is_bounded_over_the_whole_tree` |
| [ok] | `msg.entity.conflict`: Repeated Content-Type or Content-Transfer-Encoding and an encoded multipart are refused. | RFC 2045 §6.4 | `crates/mxkit-message/tests/multipart.rs::refuses_what_two_readers_would_read_differently` |
| [ok] | `msg.entity.defaults`: Absent or invalid types take the defaults, digest parts default to message/rfc822 and an unknown encoding makes the entity opaque. | RFC 2045 §5.2 | `crates/mxkit-message/tests/multipart.rs::defaults` |
| [ok] | `msg.entity.decode`: Each part decodes by its own transfer encoding. | RFC 2045 §6.4 | `crates/mxkit-message/tests/multipart.rs::part_bodies_decode` |
| [ok] | `msg.hostile.no-panic`: No generated garbage makes any reader or writer panic. | RFC 5322 §4 | `crates/mxkit-message/tests/garbage.rs::no_input_panics` |

## M2 message: addresses, dates and structured fields

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.address.list`: Mailbox and address lists parse, obsolete forms and group syntax in From and Sender included. | RFC 5322 §3.4, §4.4; RFC 6854 §2 | `crates/mxkit-message/tests/address.rs::address_lists` |
| [ok] | `msg.date.parse`: Date and time values parse, obsolete years and zones included, with errata 6639. | RFC 5322 §3.3, §4.3, erratum 6639 | `crates/mxkit-message/tests/date.rs::date_time` |
| [ok] | `msg.id.parse`: Message-ID, In-Reply-To and References parse, ignoring obsolete phrases. | RFC 5322 §3.6.4, §4.5.4 | `crates/mxkit-message/tests/id.rs::message_ids` |
| [ok] | `msg.field.occurrence`: A message can be checked against the per-field occurrence limits. | RFC 5322 §3.6, §3.6.6; RFC 6854 §2 | `crates/mxkit-message/tests/occurrence.rs::field_occurrence_limits` |
| [ok] | `msg.word.phrase`: Encoded words decode inside phrases and comments of structured fields, not in quoted strings, with errata 504. | RFC 2047 §5 | `crates/mxkit-message/tests/encoded_word.rs::encoded_words_in_phrases_and_comments` |

## M3 message: composing

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.param.write`: Parameters are written quoted, or split and percent-encoded when long or not ASCII. | RFC 2231 §3, §4, §7 | `crates/mxkit-message/tests/mime.rs::writing_parameters` |
| [ok] | `msg.multipart.write`: A multipart body is composed with a caller-supplied boundary that no part holds at the start of a line. | RFC 2046 §5.1.1 | `crates/mxkit-message/tests/multipart.rs::composing_multiparts` |
| [ok] | `msg.entity.message`: Encapsulated message/rfc822 and message/global entities are walked under the same depth and part limits. | RFC 2046 §5.2.1; RFC 6532 §3.7; RFC 2045 §6.4 | `crates/mxkit-message/tests/multipart.rs::encapsulated_messages` |
| [ok] | `msg.mailbox.write`: Whatever the display name holds, the written mailbox reads back as that name and the one address given, folded or not. | RFC 5322 §3.4; RFC 2047 §5 | `crates/mxkit-message/tests/mailbox.rs::any_name_reads_back_as_one_mailbox` |
| [ok] | `msg.mailbox.phrase`: A written phrase is atoms, a quoted string or encoded words, with no special outside quotes and no encoded word inside them. | RFC 5322 §3.2; RFC 2047 §5, §6.2 | `crates/mxkit-message/tests/mailbox.rs::a_phrase_shows_no_specials_outside_quotes` |
| [ok] | `msg.mailbox.refuse`: Controls, line separators, directional formatting characters and an address a reader could split are refused. | RFC 5322 §3.4.1; RFC 2047 §5 | `crates/mxkit-message/tests/mailbox.rs::an_address_that_readers_could_split_is_not_written` |

## M3 message: building

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `msg.date.write`: A date is written with the day of the week it implies and a numeric zone, `-0000` when unknown, and reads back as the same date. | RFC 5322 §3.3 | `crates/mxkit-message/tests/date.rs::written_dates_read_back` |
| [ok] | `msg.date.make`: A year, day, time or offset that does not exist cannot be made into a date. | RFC 5322 §3.3 | `crates/mxkit-message/tests/date.rs::a_date_that_does_not_exist_cannot_be_made` |
| [ok] | `msg.build.read-back`: A built message with non-ASCII names, subject, bodies and file names reads back through the parsers, in US-ASCII CRLF lines of at most 78 characters. | RFC 5322 §3.6; RFC 2047 §5; RFC 2231 §3, §4 | `crates/mxkit-message/tests/builder.rs::a_full_message_reads_back` |
| [ok] | `msg.build.shape`: Text and HTML are alternatives with plain text first, inline parts are related to the HTML, and attachments wrap the whole in mixed. | RFC 2046 §5.1.4; RFC 2387 §3 | `crates/mxkit-message/tests/builder.rs::each_body_shape` |
| [ok] | `msg.build.envelope`: The envelope holds To, Cc and Bcc, each address once, and the message has no Bcc field or blind address. | RFC 5322 §3.6.3 | `crates/mxkit-message/tests/builder.rs::bcc_is_in_the_envelope_and_not_in_the_message` |
| [ok] | `msg.build.text`: Text line breaks become CRLF, and a text that 7bit cannot carry safely is quoted-printable or base64, never holding a boundary. | RFC 2045 §2.7, §6; RFC 2046 §4.1.1, §5.1.1 | `crates/mxkit-message/tests/builder.rs::text_takes_the_encoding_it_needs` |
| [ok] | `msg.build.smtputf8`: The envelope says when an address, in it or in a header field, needs SMTPUTF8. | RFC 6531 §3.2; RFC 6532 §3.2 | `crates/mxkit-message/tests/builder.rs::non_ascii_addresses_need_smtputf8` |
| [ok] | `msg.build.injection`: CR, LF and NUL in a name, subject, identifier, file name or media type are refused, as are NUL and a bare CR in a text body. | RFC 5322 §2.2 | `crates/mxkit-message/tests/builder.rs::line_breaks_and_nul_cannot_be_injected` |
| [ok] | `msg.build.checks`: Identifiers that are not two dot-atoms, repeated Content-IDs, inline parts without HTML and multipart or message attachments are refused. | RFC 5322 §3.6.4; RFC 2045 §6.4, §7; RFC 2046 §5.2.1 | `crates/mxkit-message/tests/builder.rs::identifiers_and_media_types_are_checked` |
| [ok] | `msg.build.limits`: Contacts, parts, content, subject, identifiers, file names and the size of an address field are bounded. | RFC 5322 §2.1.1 | `crates/mxkit-message/tests/builder.rs::sizes_and_counts_are_bounded` |
| [ok] | `msg.build.debug`: The debug form of a draft, a built message and its envelope holds no address or content. | AGENTS.md invariant 7 | `crates/mxkit-message/tests/builder.rs::debug_output_holds_no_address_or_content` |
| [ok] | `msg.build.reply-fields`: `In-Reply-To` and `References` are written from the caller's identifiers, folded between them, and read back. | RFC 5322 §3.6.4 | `crates/mxkit-message/tests/builder.rs::a_reply_names_what_it_answers` |
| [ok] | `msg.build.reference-checks`: A referenced identifier that is not a `msg-id` without obsolete forms is refused, and count, identifier and field length are bounded. | RFC 5322 §3.6.4, §2.1.1 | `crates/mxkit-message/tests/builder.rs::referenced_identifiers_are_checked_and_bounded` |
| [ok] | `msg.build.thread`: A reply's fields are derived from the parent's Message-ID, References or single In-Reply-To; unreadable, repeated and unwritable values are left out; a long conversation keeps its root and newest. | RFC 5322 §3.6.4 | `crates/mxkit-message/tests/builder.rs::a_thread_is_derived_from_the_parent` |
| [ok] | `msg.build.sender`: A Sender other than the author is written and is the envelope sender; one with the author's address is not written. | RFC 5322 §3.6.2 | `crates/mxkit-message/tests/builder.rs::a_sender_is_written_when_it_is_not_the_author` |
| [ok] | `msg.build.extra`: Fields chosen by the caller, such as List-Unsubscribe, are written in order and folded at white space. | RFC 5322 §2.2.3, §3.6.8; RFC 2369 §3.2 | `crates/mxkit-message/tests/builder.rs::extra_fields_are_written_and_folded` |
| [ok] | `msg.build.extra-refuse`: CR, LF, NUL, other controls, non-ASCII, a bad name, a stretch that cannot fold, any name the builder writes (Bcc and Content-* too) and too many or too large extra fields are refused. | RFC 5322 §2.1.1, §2.2, §3.6.8 | `crates/mxkit-message/tests/builder.rs::extra_fields_cannot_inject_or_replace` |

## SASL M1: PLAIN, EXTERNAL, OAUTHBEARER, SCRAM (`mxkit-sasl`)

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `sasl.exchange.turns`: a one-message mechanism sends its message once, answers only the empty challenge, takes no success data and stays failed after a step out of turn | RFC 4422 §3 | `crates/mxkit-sasl/tests/plain.rs::one_message_mechanisms_refuse_steps_out_of_turn` |
| [ok] | `sasl.plain.message`: the PLAIN message is written and read as in the RFC examples, with or without an initial response | RFC 4616 §2, §4 | `crates/mxkit-sasl/tests/plain.rs::plain_rfc4616_examples` |
| [ok] | `sasl.plain.client.values`: NUL, CR, LF, an empty user or password and an over-long value are never sent | RFC 4616 §2 | `crates/mxkit-sasl/tests/plain.rs::plain_client_refuses_injection_and_empty_values` |
| [ok] | `sasl.plain.server.refuse`: a PLAIN message without exactly two NULs, with an empty user or password, non-UTF-8, CR or LF, or over the limit is refused | RFC 4616 §2 | `crates/mxkit-sasl/tests/plain.rs::plain_server_refuses_malformed_messages` |
| [ok] | `sasl.external`: EXTERNAL carries only the authorization identity, empty or not, on both sides | RFC 4422 Appendix A | `crates/mxkit-sasl/tests/plain.rs::external_rfc4422_examples` |
| [ok] | `sasl.secret.debug`: a password never appears in Debug output of a client, a response or a server request | RFC 4616 §5 | `crates/mxkit-sasl/tests/plain.rs::debug_output_holds_no_password` |
| [ok] | `sasl.oauth.client`: the OAUTHBEARER initial response matches the RFC's IMAP and SMTP examples octet for octet | RFC 7628 §3.1, §4.1 | `crates/mxkit-sasl/tests/oauth.rs::oauthbearer_client_matches_rfc7628` |
| [ok] | `sasl.oauth.error`: a server error result is kept, answered with %x01, bounded, and a success after it is refused | RFC 7628 §3.2.3, §4.3 | `crates/mxkit-sasl/tests/oauth.rs::oauthbearer_error_result_gets_the_dummy_response` |
| [ok] | `sasl.oauth.client.values`: a token outside b64token, a separator or line break in any value is never sent | RFC 6750 §2.1, RFC 7628 §3.1 | `crates/mxkit-sasl/tests/oauth.rs::oauthbearer_client_refuses_injection` |
| [ok] | `sasl.oauth.server.read`: the server reads authzid, host, port and token, ignores unknown keys and reports a discovery request | RFC 7628 §3.1, §4 | `crates/mxkit-sasl/tests/oauth.rs::oauthbearer_server_reads_the_request` |
| [ok] | `sasl.oauth.server.refuse`: a request outside the grammar, with repeated keys or over the limits is refused | RFC 7628 §3.1 | `crates/mxkit-sasl/tests/oauth.rs::oauthbearer_server_refuses_malformed_requests` |
| [ok] | `sasl.oauth.server.result`: the JSON error result is written only from values that need no escaping | RFC 7628 §3.2.2 | `crates/mxkit-sasl/tests/oauth.rs::oauthbearer_server_error_result_is_json_without_escapes` |
| [ok] | `sasl.scram.sha1.client`: the SCRAM-SHA-1 client reproduces the RFC exchange with a caller's nonce | RFC 5802 §5 | `crates/mxkit-sasl/tests/scram.rs::scram_sha1_client_rfc5802_vector` |
| [ok] | `sasl.scram.sha256.client`: the SCRAM-SHA-256 client reproduces the RFC exchange | RFC 7677 §3 | `crates/mxkit-sasl/tests/scram.rs::scram_sha256_client_rfc7677_vector` |
| [ok] | `sasl.scram.sha1.server`: the SCRAM-SHA-1 server verifies the RFC proof and writes the RFC signature | RFC 5802 §3, §5 | `crates/mxkit-sasl/tests/scram.rs::scram_sha1_server_rfc5802_vector` |
| [ok] | `sasl.scram.sha256.server`: the SCRAM-SHA-256 server verifies the RFC proof and writes the RFC signature | RFC 7677 §3 | `crates/mxkit-sasl/tests/scram.rs::scram_sha256_server_rfc7677_vector` |
| [ok] | `sasl.scram.credentials`: the server works from salt, count, StoredKey and ServerKey, without the password | RFC 5802 §2.1, §3 | `crates/mxkit-sasl/tests/scram.rs::stored_credentials_round_trip_without_the_password` |
| [ok] | `sasl.scram.proof`: a wrong password or any changed octet of the proof is invalid-proof | RFC 5802 §3, §7 | `crates/mxkit-sasl/tests/scram.rs::a_wrong_password_is_an_invalid_proof` |
| [ok] | `sasl.scram.server-signature`: a success without a correct server signature is a failure and stays one | RFC 5802 §5 | `crates/mxkit-sasl/tests/scram.rs::success_without_the_server_signature_fails` |
| [ok] | `sasl.scram.iterations`: an iteration count outside the caller's bounds is refused before any hashing | RFC 5802 §5.1, §9; RFC 7677 §4 | `crates/mxkit-sasl/tests/scram.rs::iteration_count_bounds` |
| [ok] | `sasl.scram.nonce`: the server nonce must extend the client's, and the final message must repeat the whole nonce | RFC 5802 §5.1, erratum 2651 | `crates/mxkit-sasl/tests/scram.rs::the_nonce_must_extend_and_then_repeat` |
| [ok] | `sasl.scram.values`: non-ASCII or control characters in a user name or password, and weak or malformed nonces, are refused | RFC 5802 §2.2, §5.1 | `crates/mxkit-sasl/tests/scram.rs::caller_values_are_checked` |
| [ok] | `sasl.scram.saslname`: comma and equals in names are quoted and unquoted | RFC 5802 §5.1, RFC 5801 §4 | `crates/mxkit-sasl/tests/scram.rs::names_are_quoted_and_unquoted` |
| [ok] | `sasl.scram.binding`: channel binding selects -PLUS, is verified by the server, and a removed -PLUS offer is detected | RFC 5802 §6, RFC 9266 §2 | `crates/mxkit-sasl/tests/scram.rs::channel_binding_is_checked_both_ways` |
| [ok] | `sasl.scram.extensions`: unknown optional extensions are ignored and a mandatory one fails the exchange | RFC 5802 §5.1, §7 | `crates/mxkit-sasl/tests/scram.rs::extensions_are_ignored_and_mandatory_ones_refused` |
| [ok] | `sasl.scram.malformed`: truncated, reordered and over-long messages and salts out of bounds are refused | RFC 5802 §7, erratum 2652 | `crates/mxkit-sasl/tests/scram.rs::malformed_and_truncated_messages_are_refused` |
| [ok] | `sasl.scram.debug`: the password, proof and stored keys do not appear in Debug output | RFC 5802 §9 | `crates/mxkit-sasl/tests/scram.rs::debug_and_errors_hold_no_secret` |
| [ok] | `sasl.hostile`: no input makes a reader or a state machine panic | RFC 4422 §3 | `crates/mxkit-sasl/tests/hostile.rs::garbage_never_panics` |

## SASL M2: what deployed servers still ask for

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `sasl.select`: pick a mechanism from the advertised list, preferring -PLUS and never a cleartext one without TLS | RFC 5802 §6, §9; RFC 4422 §3.1 | `crates/mxkit-sasl/tests/select.rs::mechanism_selection` |
| [ok] | `sasl.login.client`: the obsolete LOGIN mechanism, off unless the caller asks for it | draft-murchison-sasl-login-00 (expired, read on the IETF archive) | `crates/mxkit-sasl/tests/login.rs::login_client` |
| [ok] | `sasl.xoauth2.client`: the vendor XOAUTH2 mechanism and its empty answer to an error, off unless the caller asks for it | Google "XOAUTH2 mechanism" page (not an RFC, not in primarysource) | `crates/mxkit-sasl/tests/oauth.rs::xoauth2_client` |
| [ok] | `sasl.anonymous`: ANONYMOUS with its trace string, both sides; right-to-left text is refused | RFC 4505 §2, §3; RFC 3454 tables C and D.1 | `crates/mxkit-sasl/tests/anonymous.rs::anonymous` |
| [ok] | `sasl.cram-md5.client`: CRAM-MD5 for old servers, behind the `cram-md5` feature, off unless the caller asks and never chosen over a better mechanism | RFC 2195 §2 | `crates/mxkit-sasl/tests/cram_md5.rs::cram_md5_client` |
| [ok] | `sasl.scram.decoy`: a server answers an unknown user with stable made-up credentials | RFC 5802 §7 (unknown-user), §9 | `crates/mxkit-sasl/tests/scram.rs::scram_decoy_credentials` |

## SASL M3: internationalised strings

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `sasl.scram.saslprep`: non-ASCII user names and passwords, prepared with SASLprep before hashing | RFC 4013 (errata 1812), RFC 3454, RFC 5802 §2.2, §5.1 | `crates/mxkit-sasl/tests/scram.rs::scram_non_ascii` |

## Host: identity and mail store (`mxkit-host`)

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [ok] | `host.account`: an account name that is not safe as a directory name on every system is refused | `smtpkit/docs/store.md`, mailbox names | `crates/mxkit-host/tests/account.rs::names_that_are_not_safe_directory_names_are_refused` |
| [ok] | `host.identity`: what an identity source does not provide is refused | RFC 4422 §3 | `crates/mxkit-host/tests/identity.rs::a_password_only_source_offers_nothing_else` |
| [ok] | `host.layering`: no crate of the workspace depends on the host crate | `docs/host-layers.md` | `crates/mxkit-host/tests/dependencies.rs::no_protocol_crate_depends_on_the_host_crate` |
| [ok] | `host.store.read`: delivered messages are listed oldest first and read unchanged | `smtpkit/docs/store.md`, what a reader may do | `crates/mxkit-host/tests/dir_store.rs::delivered_messages_are_listed_oldest_first_and_read` |
| [ok] | `host.store.ignore`: only regular files of `new` with a message name are listed; `tmp` and everything else are ignored | `smtpkit/docs/store.md`, what a reader must ignore | `crates/mxkit-host/tests/dir_store.rs::only_message_files_of_new_are_listed` |
| [ok] | `host.store.readonly`: nothing in the delivery store is created, renamed or changed; a message is only deleted | `smtpkit/docs/store.md`, what a reader must not do | `crates/mxkit-host/tests/dir_store.rs::the_delivery_store_is_only_ever_changed_by_deleting` |
| [ok] | `host.store.links`: no link or junction is followed to list, read or delete | `smtpkit/docs/store.md`, what a reader must not do | `crates/mxkit-host/tests/dir_store.rs::links_and_junctions_are_not_followed` |
| [ok] | `host.store.case`: a directory written in another case is not the mailbox | `smtpkit/docs/store.md`, mailbox names | `crates/mxkit-host/tests/dir_store.rs::a_directory_in_another_case_is_not_the_mailbox` |
| [ok] | `host.store.delete`: only a regular file is deleted | `smtpkit/docs/store.md`, what a reader may do | `crates/mxkit-host/tests/dir_store.rs::what_took_the_place_of_a_message_is_not_deleted` |
| [ok] | `host.id.persist`: identifiers and UIDs last across restarts and are not reused | RFC 9051 §2.3.1.1; RFC 1939 §7 | `crates/mxkit-host/tests/dir_store.rs::identifiers_last_across_restarts_and_are_not_reused` |
| [ok] | `host.id.anew`: state made anew repeats no identifier and lowers no UIDVALIDITY | RFC 9051 §2.3.1.1; RFC 1939 §7 | `crates/mxkit-host/tests/dir_store.rs::state_made_anew_repeats_no_identifier` |
| [ok] | `host.folder`: a move gives a new, higher UID, and a folder made again a higher UIDVALIDITY | RFC 9051 §2.3.1.1, §5.1 | `crates/mxkit-host/tests/dir_store.rs::folders_are_kept_and_moving_gives_a_new_uid` |
| [ok] | `host.folder.rename`: a rename changes the name only: messages, UIDs, flags, UIDVALIDITY and UID counter stay, in one save, and a failed save changes nothing | RFC 9051 §6.3.6 | `crates/mxkit-host/src/dir/tests/write.rs::renaming_changes_the_name_and_nothing_else_in_one_save` |
| [ok] | `host.folder.rename.again`: a folder made again under the old name has a UIDVALIDITY no folder of the account has had | RFC 9051 §6.3.6 | `crates/mxkit-host/src/dir/tests/write.rs::a_folder_made_again_under_the_old_name_is_a_new_one` |
| [ok] | `host.folder.rename.refuse`: the inbox, a missing folder and a name in use are refused; names are flat, so no other folder is renamed with it | RFC 9051 §6.3.6 | `crates/mxkit-host/tests/folder_ops.rs::renaming_refuses_the_inbox_missing_folders_and_names_in_use` |
| [ok] | `host.append`: an appended message is listed in its folder with its flags and a UID of its own, read back unchanged, in one state save, and the delivery store gains one file and changes nothing else | RFC 9051 §6.3.12 | `crates/mxkit-host/tests/folder_ops.rs::appended_mail_is_a_message_of_the_delivery_store_that_changes_nothing_else_there` |
| [ok] | `host.append.bounds`: a message over the bound, or with a NUL octet, is refused, the reader is not read past the bound by more than one octet, and nothing is left | RFC 9051 §6.3.12, §9 | `crates/mxkit-host/src/dir/tests/write.rs::a_message_over_the_bound_or_with_a_nul_is_refused_and_leaves_nothing` |
| [ok] | `host.append.crash`: a failure before the state is saved leaves no trace and no UID used; one after it burns the UID, shows no message, and no UID is given twice | RFC 9051 §2.3.1.1 | `crates/mxkit-host/src/dir/tests/write.rs::a_failure_after_the_state_is_saved_burns_the_uid_and_shows_no_message` |
| [ok] | `host.append.crash.early`: a failure before the state is saved leaves no file and no UID used | RFC 9051 §2.3.1.1 | `crates/mxkit-host/src/dir/tests/write.rs::a_failure_before_the_state_is_saved_leaves_no_trace` |
| [ok] | `host.append.aside`: a file left aside by a crash is no message, and a write never removes or writes through it | `smtpkit/docs/store.md`, what a reader must ignore | `crates/mxkit-host/src/dir/tests/write.rs::a_file_a_crash_left_aside_is_not_a_message_and_is_left_be` |
| [ok] | `host.append.post-rename`: a flush that fails after the rename does not fail the append or the copy: the message is stored, recorded and answered `Ok` once | RFC 9051 §6.3.12 | `crates/mxkit-host/src/dir/tests/write.rs::a_flush_that_fails_after_the_rename_does_not_fail_the_append` |
| [ok] | `host.append.stage-unique`: two stores over one delivery store that draw the same staging name keep each other's data | `smtpkit/docs/store.md`, one writer's file is not another's | `crates/mxkit-host/src/dir/tests/write.rs::two_stores_that_draw_the_same_staging_name_keep_each_others_data` |
| [ok] | `host.append.no-replace`: a message name that appears as the message takes it is not replaced, and the record is taken back | `smtpkit/docs/store.md`, a message is never replaced | `crates/mxkit-host/src/dir/tests/write.rs::a_name_that_appears_as_the_message_takes_it_is_not_replaced` |
| [ok] | `host.state.validity-floor`: a lost state file, or one put back from a backup, does not take UIDVALIDITY back: the next one is above every validity the account gave | RFC 9051 §2.3.1.1 | `crates/mxkit-host/src/dir/tests/write.rs::a_lost_state_file_does_not_take_validities_back` |
| [ok] | `host.state.validity-backup`: a state restored from a backup is raised to the account's last validity | RFC 9051 §2.3.1.1 | `crates/mxkit-host/src/dir/tests/write.rs::a_state_restored_from_a_backup_does_not_take_validities_back` |
| [ok] | `host.append.orphans`: files made by append and copy are marked, are not new mail when the state is lost, are counted by `orphaned` and filed by `recover_orphans` | `smtpkit/docs/store.md`, names | `crates/mxkit-host/src/dir/tests/write.rs::what_append_and_copy_make_is_not_new_mail_when_the_state_is_lost` |
| [ok] | `host.state.corrupt.names-file`: the corrupt-state error names the file `state` and nothing of its path | AGENTS.md invariant 7 | `crates/mxkit-host/src/dir/tests/write.rs::the_corrupt_state_error_names_the_file` |
| [ok] | `host.append.sweep`: staged files older than an hour are removed when an account is first written to and then at most every five minutes; young ones, other names, directories are not touched | `smtpkit/docs/store.md`, what a reader must ignore | `crates/mxkit-host/src/dir/tests/write.rs::old_staged_files_are_swept_when_the_account_is_written_to` |
| [ok] | `host.append.cap`: `append` keeps at most `MAX_APPEND_BYTES` whatever `max` is, and does not read past the cap by more than one octet | AGENTS.md invariant 4 | `crates/mxkit-host/src/dir/tests/write.rs::append_keeps_no_more_than_the_stores_own_bound` |
| [ok] | `host.copy.size`: a copy reads no more than the size of its original | AGENTS.md invariant 4 | `crates/mxkit-host/src/dir/tests/write.rs::a_copy_is_bounded_by_the_size_of_its_original` |
| [ok] | `host.append.reader`: a reader that is interrupted without end, or says it read more than it had room for, is an error and not a hang or a panic | AGENTS.md invariant 4 | `crates/mxkit-host/src/dir/tests/write.rs::a_reader_that_misbehaves_is_an_error` |
| [ok] | `host.append.lock`: the data is read with no lock held, so a slow peer holds nobody up | AGENTS.md invariant 4 | `crates/mxkit-host/src/dir/tests/write.rs::the_data_is_read_without_the_accounts_lock` |
| [ok] | `host.append.limit`: an account at its message limit takes no more until one is gone | RFC 1939 §8 | `crates/mxkit-host/src/dir/tests/write.rs::an_account_at_its_limit_takes_no_more_until_a_message_is_gone` |
| [ok] | `host.copy`: a copy has the flags and arrival of the original, a UID and an identifier of its own and a file of its own, in one state save; the original stays | RFC 9051 §6.4.7 | `crates/mxkit-host/src/dir/tests/write.rs::a_copy_has_the_flags_and_arrival_of_the_original_and_a_uid_and_identifier_of_its_own` |
| [ok] | `host.copy.where`: a copy may go to the folder it is in or to the inbox of a held maildrop, and no UID is repeated | RFC 9051 §2.3.1.1, §6.4.7 | `crates/mxkit-host/src/dir/tests/write.rs::a_copy_may_go_to_the_folder_it_is_in_or_the_inbox_and_never_repeats_a_uid` |
| [ok] | `host.copy.refuse`: a missing message or folder, a full account and another account's identifier are refused and leave nothing | RFC 9051 §6.4.7 | `crates/mxkit-host/src/dir/tests/write.rs::copying_what_is_not_there_is_refused_and_leaves_nothing` |
| [ok] | `host.copy.crash`: a failure before the state is saved leaves no trace; one after it burns the UID only, and no partial or stray file is visible | RFC 9051 §6.4.7 | `crates/mxkit-host/src/dir/tests/write.rs::a_copy_that_fails_early_leaves_no_trace_and_one_that_fails_late_burns_only_its_uid` |
| [ok] | `host.copy.shift`: making room drops the records of vanished messages, and the message to copy is looked for after that | RFC 9051 §6.4.7 | `crates/mxkit-host/src/dir/tests/write.rs::a_copy_at_the_limit_copies_the_message_asked_for_when_an_earlier_one_has_gone` |
| [ok] | `host.expunge`: the `\Deleted` messages of a folder, or those among the named, are removed in order of UID, in one state save and one directory sync, and nothing else goes | RFC 9051 §6.4.3 | `crates/mxkit-host/src/dir/tests/write.rs::expunging_removes_exactly_the_deleted_in_one_save_and_one_directory_sync` |
| [ok] | `host.expunge.only`: a named message that is not deleted, not in the folder, unknown or named twice is left alone or removed once, and is no error | RFC 9051 §6.4.3; RFC 4315 §2.1 | `crates/mxkit-host/src/dir/tests/write.rs::expunging_the_named_ones_leaves_the_other_deleted_and_ignores_what_does_not_fit` |
| [ok] | `host.expunge.lock`: the account is locked from choosing the deleted messages to removing them, so no flag change comes between | RFC 9051 §6.4.3 | `crates/mxkit-host/src/dir/tests/write.rs::the_account_is_locked_between_choosing_the_deleted_and_removing_them` |
| [ok] | `host.expunge.race`: a flag cleared while an expunge runs, by `update_flags` or `update_flags_many`, never loses the message: the change is told it was made only if the message stays | RFC 9051 §6.4.3, §6.4.6 | `crates/mxkit-host/src/dir/tests/write.rs::a_flag_cleared_while_an_expunge_runs_never_loses_the_message` |
| [ok] | `host.expunge.before`: a message whose `\Deleted` was cleared before the expunge looked stays | RFC 9051 §6.4.3 | `crates/mxkit-host/src/dir/tests/write.rs::a_message_whose_deleted_flag_was_cleared_before_the_expunge_stays` |
| [ok] | `host.expunge.holder`: the holder of the maildrop expunges, and others are refused for the inbox while it is held | RFC 1939 §4 | `crates/mxkit-host/src/dir/tests/write.rs::the_holder_of_the_maildrop_expunges_and_others_are_kept_out_of_the_inbox` |
| [ok] | `host.expunge.crash`: a crash after the files go and before the state is saved leaves records a scan drops, and no UID is given twice | RFC 9051 §2.3.1.1 | `crates/mxkit-host/src/dir/tests/write.rs::an_expunge_that_cannot_save_leaves_what_a_scan_cleans_and_reuses_no_uid` |
| [ok] | `host.folder.other`: a folder other than the inbox lists, opens and keeps flags and UIDs across restarts, in order of UID, and UIDs are not reused | RFC 9051 §2.3.1.1 | `crates/mxkit-host/tests/folder_ops.rs::a_folder_other_than_the_inbox_lists_opens_and_keeps_flags_and_uids_across_restarts` |
| [ok] | `host.folder.other.cost`: a batch of flags in another folder is one save, a move is one save, looking is none | RFC 9051 §6.4.6 | `crates/mxkit-host/src/dir/tests/write.rs::operations_in_another_folder_cost_what_they_cost_in_the_inbox` |
| [ok] | `host.folder.other.gone`: a message that left the delivery store leaves its folder and keeps its UID taken | RFC 9051 §2.3.1.1 | `crates/mxkit-host/tests/folder_ops.rs::a_message_that_went_from_the_store_leaves_its_folder_and_keeps_its_uid_taken` |
| [ok] | `host.folder.other.limit`: messages of every folder count against the account's limit | RFC 1939 §8 | `crates/mxkit-host/tests/folder_ops.rs::messages_of_every_folder_count_against_the_account` |
| [ok] | `host.folder.other.move`: a move that cannot be saved moves nothing and takes no UID | RFC 9051 §2.3.1.1 | `crates/mxkit-host/src/dir/tests/write.rs::a_move_that_cannot_be_saved_moves_nothing_and_burns_no_uid` |
| [ok] | `host.scoped.default`: the folder-scoped calls (`open_in`, `update_flags_in`, `update_flags_many_in`, `move_to_from`, `copy_to_from`) answer `NotSupported` by default, so another store keeps building and never loses the check | RFC 9051 §2.3.1.1, §7.5.1 | `crates/mxkit-host/src/dir/tests/scoped.rs::the_defaults_of_the_scoped_calls_say_not_supported` |
| [ok] | `host.scoped.cost`: a scoped call in the right folder costs what the unscoped one costs (saves, reads, syncs) and gives the same answer; a batch is one save | RFC 9051 §6.4.6, §6.4.7 | `crates/mxkit-host/src/dir/tests/scoped.rs::reading_and_flagging_in_the_right_folder_cost_what_the_unscoped_calls_cost` |
| [ok] | `host.scoped.cost.transfer`: `move_to_from` and `copy_to_from` cost what `move_to` and `copy_to` cost, keep flags and arrival and take the same UIDs | RFC 9051 §6.4.7, §6.4.8 | `crates/mxkit-host/src/dir/tests/scoped.rs::moving_and_copying_from_the_right_folder_cost_what_the_unscoped_calls_cost` |
| [ok] | `host.scoped.wrong-folder`: `open_in`, `update_flags_in` and `update_flags_many_in` for a message of another folder are `NoSuchMessage` (a missing folder, `NoSuchFolder`) and change no state, no file and no UID | RFC 9051 §7.5.1 | `crates/mxkit-host/src/dir/tests/scoped.rs::a_message_of_another_folder_is_no_message_and_nothing_changes` |
| [ok] | `host.scoped.wrong-folder.transfer`: `move_to_from` and `copy_to_from` for a message of another folder are refused as above and leave the state, the files and every listing as they were | RFC 9051 §6.4.7, §6.4.8 | `crates/mxkit-host/src/dir/tests/scoped.rs::a_move_or_copy_from_the_wrong_folder_is_refused_and_nothing_changes` |
| [ok] | `host.scoped.race`: a message moved by another session between the caller's listing and its `open_in`, `update_flags_in` or `update_flags_many_in` is not read or changed | RFC 9051 §7.5.1 | `crates/mxkit-host/src/dir/tests/scoped.rs::a_message_moved_between_the_listing_and_the_call_is_not_acted_on` |
| [ok] | `host.scoped.race.transfer`: a message moved between the listing and `move_to_from` or `copy_to_from` is neither moved on nor copied | RFC 9051 §6.4.7, §6.4.8 | `crates/mxkit-host/src/dir/tests/scoped.rs::a_message_moved_between_the_listing_and_the_move_or_copy_is_left_alone` |
| [ok] | `host.scoped.lock`: the folder check and the read or flag change are one step under the account's lock: a mover that starts after the check waits | RFC 9051 §7.5.1 | `crates/mxkit-host/src/dir/tests/scoped.rs::the_check_and_the_change_are_one_step_under_the_lock` |
| [ok] | `host.scoped.lock.transfer`: the folder check and the move or copy are one step under the account's lock | RFC 9051 §6.4.7, §6.4.8 | `crates/mxkit-host/src/dir/tests/scoped.rs::the_check_and_the_move_or_copy_are_one_step_under_the_lock` |
| [ok] | `host.scoped.held`: `move_to_from` takes no message out of a held inbox, and `copy_to_from` may copy it | RFC 1939 §4 | `crates/mxkit-host/src/dir/tests/scoped.rs::a_held_inbox_is_not_moved_out_by_the_scoped_call_either` |
| [ok] | `host.state.corrupt`: state that cannot be read, or would give an identifier twice, is refused and left as it is | RFC 9051 §2.3.1.1 | `crates/mxkit-host/tests/dir_store.rs::state_that_cannot_be_read_is_left_alone` |
| [ok] | `host.state.outside`: the state directory is never inside the delivery store, nor around it | `smtpkit/docs/store.md`, what a reader must not do | `crates/mxkit-host/tests/dir_store.rs::the_state_directory_is_outside_the_store` |
| [ok] | `host.state.owner`: one store at a time holds a state directory | RFC 9051 §2.3.1.1 | `crates/mxkit-host/tests/dir_store.rs::a_state_directory_serves_one_store_at_a_time` |
| [ok] | `host.state.stale`: a lock file left by a killed or crashed process does not block the next store, and a process that dies frees the directory (Windows, and Unix built with Rust 1.89 or later) | RFC 9051 §2.3.1.1 | `crates/mxkit-host/tests/dir_store.rs::a_state_directory_whose_holder_was_killed_is_free_again` |
| [ok] | `host.state.stale.file`: a lock file with no holder is not trusted, and a drop or a failed open never removes one | RFC 9051 §2.3.1.1 | `crates/mxkit-host/tests/dir_store.rs::a_lock_file_left_behind_does_not_block_and_is_not_removed_by_a_drop` |
| [ok] | `host.state.lockname`: no account's directory can collide with the lock file | `smtpkit/docs/store.md`, mailbox names | `crates/mxkit-host/src/dir/tests.rs::an_account_in_a_domain_called_lock_has_a_directory_of_its_own` |
| [ok] | `host.state.lockmode`: which lock a build has is the one its compiler allows, and `STATE_LOCK_RELEASED_BY_KERNEL` says so; a build on a new compiler that fell back fails loudly | RFC 9051 §2.3.1.1 | `crates/mxkit-host/tests/lock_mode.rs::the_lock_is_the_one_the_compiler_allows` |
| [ok] | `host.state.builds`: the build without the kernel lock has a file name of its own, so a leftover of either never blocks the other, and a running holder of it (Linux, proved by start time) is refused | RFC 9051 §2.3.1.1 | `crates/mxkit-host/tests/dir_store.rs::a_running_holder_of_the_older_lock_file_is_refused` |
| [ok] | `host.remove.rank`: a real error from `remove_many` is returned before `NoSuchMessage`, in any order | RFC 1939 §6 | `crates/mxkit-host/tests/dir_store.rs::removing_many_reports_a_real_error_before_a_missing_message` |
| [ok] | `host.remove.many`: removing many messages saves the state once and makes the deletions durable once | RFC 1939 §6 | `crates/mxkit-host/src/dir/tests.rs::removing_many_saves_state_once_and_makes_the_deletions_durable_once` |
| [ok] | `host.remove.crash`: a crash in a batch leaves valid state, and no UID or identifier is given twice | RFC 1939 §7 | `crates/mxkit-host/src/dir/tests.rs::a_crash_in_a_batch_leaves_listed_messages_that_scan_drops_and_reuses_no_uid` |
| [ok] | `host.cache`: a held maildrop reads state and checks directory names once | RFC 1939 §4 | `crates/mxkit-host/src/dir/tests.rs::a_held_maildrop_reads_state_and_lists_the_directories_once` |
| [ok] | `host.cache.checked`: a kept state is used only while the file still has the generation, length and time it was read or written with, so a change behind it is read | RFC 9051 §2.3.1.1 | `crates/mxkit-host/src/dir/tests.rs::a_change_made_behind_the_kept_state_is_read` |
| [ok] | `host.cache.burst`: a burst of calls without a held maildrop reads the state once; only a few accounts keep state that way | RFC 9051 §6.4.5 | `crates/mxkit-host/src/dir/tests.rs::without_a_held_maildrop_a_burst_of_calls_reads_state_once` |
| [ok] | `host.flags.many`: many flag changes are one look at the state and one save, and a failed save changes none | RFC 9051 §6.4.6 | `crates/mxkit-host/src/dir/tests.rs::updating_many_flags_reads_and_saves_state_once` |
| [ok] | `host.accounts.prune`: a table of accounts that are all in use is searched now and then, not on every call | RFC 1939 §4 | `crates/mxkit-host/src/dir/tests.rs::a_table_of_busy_accounts_is_searched_now_and_then` |
| [ok] | `host.accounts.independent`: an account whose state is being read does not hold up another | RFC 1939 §4 | `crates/mxkit-host/src/dir/tests.rs::an_account_whose_state_is_being_read_does_not_hold_up_another` |
| [ok] | `host.lock`: while the maildrop is locked no one else removes a message of the inbox or moves it out | RFC 1939 §4 | `crates/mxkit-host/tests/dir_store.rs::a_locked_maildrop_loses_no_message_to_others` |
| [ok] | `host.bounds`: messages and folders held for an account are bounded, and a full listing says there are more | RFC 1939 §8 | `crates/mxkit-host/tests/dir_store.rs::listing_and_folders_are_bounded` |
| [ok] | `host.debug`: Debug output of the store holds no account and no message text | RFC 1939 §4 | `crates/mxkit-host/tests/dir_store.rs::errors_and_debug_output_hold_nothing_of_the_mail` |
| [ok] | `host.users.format`: a users-file line written by `smtpkit-server` signs its account in, under any ASCII case | `smtpkit/docs/config.md`, the users file; RFC 5802 §2.1, §3 | `crates/mxkit-host/tests/users_file.rs::lines_smtpkit_wrote_are_accepted` |
| [ok] | `host.users.refuse`: a wrong password and an unknown name are refused alike | RFC 4616 §2 | `crates/mxkit-host/tests/users_file.rs::a_wrong_password_or_unknown_name_is_refused` |
| [ok] | `host.users.timing`: an unknown name, and an account with fewer iterations, cost what the dearest account costs | RFC 5802 §9; AGENTS.md invariant 4 | `crates/mxkit-host/tests/users_file.rs::an_unknown_name_costs_what_a_wrong_password_does` |
| [ok] | `host.users.lines`: a line that is not an entry, or repeats an account, refuses the file and is named by number alone | `smtpkit/docs/config.md`; AGENTS.md invariant 7 | `crates/mxkit-host/tests/users_file.rs::a_line_that_is_not_an_entry_is_named_and_not_quoted` |
| [ok] | `host.users.bounds`: a users file over 1 MiB is refused, not cut short | AGENTS.md invariant 4 | `crates/mxkit-host/tests/users_file.rs::the_file_is_bounded` |
| [ok] | `host.users.debug`: Debug output of the accounts holds no name or key | AGENTS.md invariant 7 | `crates/mxkit-host/tests/users_file.rs::debug_output_holds_no_secret` |
| [ok] | `host.quota.none`: without a byte quota nothing is refused for size of the account and there is no room to report | RFC 9051 §6.3.12 | `crates/mxkit-host/tests/quota.rs::without_a_quota_nothing_is_refused_and_there_is_no_room_to_tell` |
| [ok] | `host.quota.append`: `append` may reach an account's byte quota and not pass it; a refused message leaves no file and no UID used; each account has the quota to itself | RFC 9051 §7.1 | `crates/mxkit-host/tests/quota.rs::an_append_may_reach_the_quota_and_not_pass_it` |
| [ok] | `host.quota.copy`: `copy_to` and `copy_to_from` that do not fit are refused and leave nothing | RFC 9051 §6.4.7, §7.1 | `crates/mxkit-host/tests/quota.rs::a_copy_that_does_not_fit_is_refused_and_leaves_nothing` |
| [ok] | `host.quota.over`: delivered mail counts, listed or not; an account over its quota is listed, read, flagged, moved, expunged and emptied as before | RFC 9051 §7.1 | `crates/mxkit-host/tests/quota.rs::delivered_mail_counts_and_an_account_over_quota_is_still_read_moved_and_emptied` |
| [ok] | `host.quota.race`: two writers of one account that each fit, and do not fit together, do not both get in | AGENTS.md invariant 4 | `crates/mxkit-host/src/dir/tests/quota.rs::two_writers_cannot_jointly_pass_the_quota` |

## Host: accounts and remote sign-in (`mxkit-host`)

Written 2026-12-28 for hosting used from elsewhere and for the webmail's administration. The servers that enforce these are `smtpkit` (its M7), `imapkit` and `pop3kit`.

| Status | Obligation | Anchor | Test |
|---|---|---|---|
| [open] | `host.account.id`: an account has a stable identifier that is not its address; changing the address keeps its mail, its app passwords and what others key on it. | `../mxweb/PLAN.md` | `crates/mxkit-host/tests/roadmap_stubs.rs::an_address_change_keeps_the_account` |
| [open] | `host.account.manage`: a library API creates, disables, enables and deletes a mailbox and sets its quota, with no I/O beyond the store and nothing web-shaped. | `docs/host-layers.md` | `crates/mxkit-host/tests/roadmap_stubs.rs::a_mailbox_is_created_disabled_and_deleted` |
| [open] | `host.account.addresses`: addresses are added to and removed from an account, and one call answers which addresses it may send as. | RFC 6409 §6.1 | `crates/mxkit-host/tests/roadmap_stubs.rs::the_addresses_an_account_may_send_as_are_one_list` |
| [open] | `host.apppassword.create`: an app password is created with a label; the host generates it, returns it once and stores only a SCRAM-SHA-256 verifier. | RFC 5802 §3; RFC 7677 §3 | `crates/mxkit-host/tests/roadmap_stubs.rs::an_app_password_is_returned_once_and_stored_as_a_verifier` |
| [open] | `host.apppassword.manage`: app passwords are listed with label, creation and last use, and one is revoked without touching the others. | `../mxweb/docs/threat-model.md` requirement 22 | `crates/mxkit-host/tests/roadmap_stubs.rs::one_app_password_is_revoked_and_the_others_work` |
| [open] | `host.reload`: what a server reads about accounts reflects changes made by another process without a restart. | `../mxweb/PLAN.md` | `crates/mxkit-host/tests/roadmap_stubs.rs::a_change_by_another_process_is_seen` |
| [open] | `host.revoke`: a server can ask whether the credential a live session signed in with still stands, so it can end the session. | `../mxweb/docs/threat-model.md` requirement 22 | `crates/mxkit-host/tests/roadmap_stubs.rs::a_revoked_credential_no_longer_stands` |
| [open] | `host.limits.auth`: failed sign-ins are counted per account and per source address in bounded memory, shared by the servers of one host; over the limit is a refusal distinct from a wrong password. | RFC 4954 §9 | `crates/mxkit-host/tests/roadmap_stubs.rs::sign_ins_over_the_limit_are_refused_distinctly` |
| [open] | `host.events`: sign-in events are recorded and read back per account, bounded, with no password, token or key. | AGENTS.md invariant 7 | `crates/mxkit-host/tests/roadmap_stubs.rs::sign_in_events_hold_no_secret` |

## Open owner decisions

- **host-D3, several app passwords and SCRAM.** A SCRAM server sends one salt before it knows which password the
  client holds. Recommendation: the app passwords of one account share a salt and iteration count, and the proof is
  tried against each stored key; the alternative is a separate login name per device.
- **W1, name of this workspace (settled 2026-12-12).** The owner asked for `mailkit` and named `mxkit` as the fallback.
  `mailkit` is taken on crates.io, PyPI, npm and NuGet; `mxkit` was free on crates.io, PyPI and NuGet and taken on npm.
  It is one letter from `mkit`, a taken crate. Nothing is published.
- **W2, SASL in its own project.** LDAP or XMPP work would want `mxkit-sasl` too. Recommended: keep it here until a
  second consumer outside mail exists.

- **host-D1, where `mxkit-host` lives** and the questions of `docs/host-layers.md`: `SendAs` for `may_send_as`,
  and whether POP3, IMAP and a webmail must be separate programs over one state directory (today they cannot).
- **host-D2, `AGENTS.md`.** Its list of crates and invariant 3 (no file or clock in library crates) do not yet name
  `mxkit-host`, which needs both. Recommendation: say that it is the exception.
- **message-D1. Leniency for common non-conforming fields.** Unquoted file names with spaces or UTF-8, and encoded
  words inside parameter values, are respectively refused and left as literal text (RFC 2047 §5 forbids the latter).
  Recommendation: keep the strict reader; add a separate opt-in lenient one only when a client needs it.
- **message-D2. Lines that only start like a delimiter.** RFC 2046 §5.1.1 tells readers that a prefix match is
  enough; §5.1 forbids senders to put such a line in a part. The reader refuses it. Recommendation: keep refusing,
  since readers that differ here can be made to see different parts.
- **message-D3. `filename` together with `filename*`.** Refused as a repeated attribute. Recommendation: keep; if
  real mail forces it, prefer the extended form for `filename` only and never for `boundary`.
- **message-D4. More charsets and aliases.** Only the three preferred names are converted; the IANA registry is not
  imported in primarysource, so no alias was verified. Recommendation: keep; callers get the raw octets.
- **message-D5. Bare CR and LF in header sections.** RFC 5322 §4 asks receivers to accept obsolete syntax, which
  includes them; the workspace invariant refuses them. Recommendation: keep the invariant; a mailbox-file reader
  can normalise line ends before parsing.
- **message-D6. Default received-line limit of 8192 octets** rather than 998. Recommendation: keep; the limit is a
  field of `Limits`.

- **message-D7. Control characters in structured fields.** The obsolete syntax allows them inside quotes and
  comments, and section 4 asks receivers to accept it; addresses, identifiers, dates and phrases with one are
  refused, as are quoted pairs in a domain literal. Recommendation: keep.
- **message-D8. Impossible dates.** A day, time or zone that does not exist is refused; a wrong day of the week
  only sets `weekday_mismatch`. Recommendation: keep.

- **SASL-D1, LOGIN and XOAUTH2 (built 2026-12-13 as recommended).** LOGIN is an expired draft and both are marked
  OBSOLETE in the IANA SASL registry, but large providers and old servers still offer them. Client side only, never
  chosen by `Selector` unless the caller allows them; no server side. LOGIN keeps the draft's limit of fewer than 64
  characters on a user name, which a long mail address can exceed: relax it if a server needs that.
- **SASL-D2, CRAM-MD5 (built 2026-12-13).** The recommendation was to wait for a server that offers nothing better;
  it was asked for, and is built as recommended otherwise: client only, behind the `cram-md5` cargo feature.
  `Selector` picks it only when allowed, after PLAIN when there is TLS.
- **SASL-D3, SASLprep or PRECIS (settled 2026-12-13: SASLprep).** SCRAM's RFC names SASLprep (obsoleted); its
  successor PRECIS OpaqueString maps differently (NFC, not NFKC) and can derive another key from the same password.
  SASLprep is built, with the tables generated by `tools/gen_saslprep.py`. A password with a code point Unicode 3.2
  does not assign, most emoji among them, is refused, as a stored string must be.
- **SASL-D4, iteration bounds.** Defaults are 4096 to 1,000,000 for a client. Recommended: keep; the floor is the
  RFCs' SHOULD for servers, the ceiling is our own choice against a hostile server.
- **SASL-D5, a PBKDF2 in cryptokit.** `Hi()` is written here over cryptokit's HMAC. Recommended: switch to
  cryptokit when its open row `kdf.pbkdf2` lands.
- **SASL-D6, right-to-left ANONYMOUS traces.** The "trace" profile allows them under a check that needs RFC 3454
  table D.2; they are all refused. The table arrived with SASL-D3, so the check can now be made when someone needs
  such a trace.
- **SASL-D7, SCRAM without TLS.** `Selector` picks SCRAM on a clear connection, where an eavesdropper can try
  passwords offline. Recommendation: keep; a protocol crate that wants TLS first does not ask before it has it.
- **SASL-D8, U+200B in SASLprep.** It is both in table C.1.2 (becomes a space) and in B.1 (removed), and RFC 4013
  does not say which wins. It becomes a space, the mapping the section names first. Recommendation: keep.
- **SASL-D9, erratum 4577 of RFC 3454** (U+1806 should not be mapped to nothing) is held for document update, not
  verified, so the table is kept as published. Recommendation: keep.
