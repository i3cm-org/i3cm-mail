# 0005 — Each mailbox has a room of its own, and its readers read that room

- Status: accepted, amended by [0010](0010-freeze-mails-with-kernel-0-12.md) (point 2)
- Date: 2026-11-30

## Context

Who may read a mailbox is decided per mailbox, often per person. Rights in the kernel come from
profiles on rooms; a rights path per mail would be costly in every list. Readers must also read
what other modules put next to the mails (for example objects that relate to them).

## Decision

1. `createMailbox` creates a room for the mailbox, puts the mailbox into it and points the mailbox
   to it (`room`); mails of the mailbox are created in that room.
2. The profile `mailboxReader` lets every account named in `readers` (or in one of its groups)
   read what lies in the room of that mailbox.
3. The module checks every link of a mailbox to a room as its carrier: the room must have been made
   with the mailbox and hold no other mailbox; attaching `mail:Mailbox` to an existing object is
   refused.

## Alternatives considered

- **A rights path on each mail (`mailbox.readers`):** kept only for mailboxes from before rooms.
- **Assigning profiles per mailbox room by hand:** easy to forget and to get wrong.

## Consequences

Since module 0.13 ([0010](0010-freeze-mails-with-kernel-0-12.md)) profiles carry no conditions:
`mailboxReader` is gone, and the readers of a mailbox get `mail:reader` at its room from the
tenant administrator. That per-mailbox-room assignment, the alternative rejected above as easy to
forget, is what is built now: the kernel no longer offers conditions, and `readers` at the mailbox
remains a record that the module does not turn into assignments.

Lists of mails page by room, at the same cost for every page. A mail moved out of its mailbox room
is no longer read by the mailbox's readers. Whoever can move mailboxes could get one past the room
check, so tenant profiles should not grant `place` or `remove` on `mail:Mailbox`.
