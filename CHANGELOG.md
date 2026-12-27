# Changelog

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
