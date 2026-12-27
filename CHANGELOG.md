# Changelog

## 1.0.1 (28 Dec 2026)

- **A short `429` during a wait no longer fails it.** When several tests or jobs wait on one key at once, the API can answer "too many concurrent wait requests" with a `Retry-After` of a few seconds. The wait now pauses for that long (5 seconds if none is given) and keeps waiting within its timeout. A `Retry-After` over 30 seconds is a real limit, such as the free tier's daily cap, and still fails at once.

## 1.0.0 (2026-12-27)

First release.

- Inboxes: create, bulk create (up to 50), read, delete (idempotent), and `test_inbox()`, a guard that
  deletes the inbox when dropped, even after a panic.
- Messages: list with every server-side filter (`from`, `subject`, `q`, `to`, `body`, `exclude_from`,
  `exclude_subject`, `attachment_name`, `attachment_type`, `has_attachments`, `has_code`, `has_link`,
  `since`, `until`, `order`), read one, download attachments.
- Waiting: `wait_for_message`, `wait_for_code`, `wait_for_otp`, `wait_for_action_url`, `wait_for_links`.
  Looks at mail that already arrived before long-polling, polls the listing when a filter is set, and
  honours the full timeout across as many requests as it takes.
- Code and link extraction, usage, webhooks with signature verification.
- Blocking, built on `ureq`; no async runtime needed.
