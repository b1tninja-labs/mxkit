# Portfolio position

Written by hand in the shape `projecthub shells generate` gives generated projects. `D:\code\PORTFOLIO.md` is the
authority on sequencing; `../ROADMAP.md` governs the work itself.

**Tier: not assigned. Wave: not assigned.** Registered 2026-12-12.

## Depends on

- Nothing outside the portfolio. `mxkit`'s `sasl` feature uses `cryptokit` (path) for HMAC, SHA-1, SHA-256 and, behind the `cram-md5`
  feature, MD5.

## Consumed by

`smtpkit`, `pop3kit`, `imapkit`.

## Before a first push

The path dependencies need sibling checkouts in CI. `.github/workflows/ci.yml` is the template's and checks out this
repository only.
