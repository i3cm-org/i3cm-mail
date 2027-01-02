# 0004 — Duplicates are found by a content hash, per room

- Status: accepted, amended by [0010](0010-freeze-mails-with-kernel-0-12.md) (point 2)
- Date: 2026-11-29

## Context

The same mail reaches a tenant several times: fetched twice, through several mailboxes, from a
mirror and from the server, or as the sent copy of a mail sent here. Mail servers change headers on
the way, so the bytes differ although the mail is the same.

## Decision

1. Each directly imported or sent mail gets a key `contentHash` = `mailv2:` and a SHA-256 over its
   parsed, normalised content (Message-ID, subject, sender address, sorted `To` addresses, date,
   plain text, HTML without tags, and name, type, size and hash of every other part).
2. The key is unique per room among mails (`@uniqueIn("room", "contentHash")`): a second import
   into the same mailbox is refused with `mail.duplicate`, or by the kernel with
   `integrity.not_unique` when two imports race. (Superseded since module 0.13, see
   Consequences: the key is no longer unique per room, and two racing imports are both stored.)
3. A mail already stored in another room is stored again and linked as `duplicateOf` the original
   (the oldest mail with the key that is not a duplicate itself).
4. Nested mails have no key; they belong to their carrier.

## Alternatives considered

- **Hash of the raw bytes:** changes with every relay header.
- **Message-ID alone:** missing or reused by some senders.
- **Unique per tenant:** a mail in two mailboxes with different readers would be visible to only
  one of them.

## Consequences

Since module 0.13 ([0010](0010-freeze-mails-with-kernel-0-12.md)) the key is no longer declared
unique per room, because a mail also lies in work rooms that hold mails of several mailboxes:
`import` still refuses a second mail with the same key in the mailbox's room (`mail.duplicate`),
but two imports of the same mail at the same moment are not caught: imports are not serialised.
Into a mailbox the duplicate in its room is looked for as the module's carrier; an original in
another room is linked and named only when the caller reads it, so no id of another mail leaks
(since 0.22.5 also for a mail stored uncut, whose original is looked for as the carrier, and for
stage 2 at the end of its cut; a mail whose original nobody calling reads gets no `duplicateOf`).
Since 0.23.0 stage 2 links a twin in the same room even when the cutting drone does not read it,
without naming it: the mail cannot hold the key beside its twin, so the link is its only record
of it, and the kernel shows a link only to those who read its target.

Repeating an import is safe. `send` stores the key of the message it built, so a later import of
the sent copy into the same mailbox is a duplicate. Two concurrent imports into different
mailboxes may both miss the `duplicateOf` link.
