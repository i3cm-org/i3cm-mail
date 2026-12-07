# 0004 — Duplicates are found by a content hash, unique per room

- Status: accepted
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
   `integrity.not_unique` when two imports race.
3. A mail already stored in another room is stored again and linked as `duplicateOf` the original
   (the oldest mail with the key that is not a duplicate itself).
4. Nested mails have no key; they belong to their carrier.

## Alternatives considered

- **Hash of the raw bytes:** changes with every relay header.
- **Message-ID alone:** missing or reused by some senders.
- **Unique per tenant:** a mail in two mailboxes with different readers would be visible to only
  one of them.

## Consequences

Repeating an import is safe. `send` stores the key of the message it built, so a later import of
the sent copy into the same mailbox is a duplicate. Two concurrent imports into different
mailboxes may both miss the `duplicateOf` link.
