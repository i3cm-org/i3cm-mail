# Changelog

## 0.14.2

- `sendJob` failed for the sending drone with 404 `mail.not_a_mailbox` ("the mailbox has no
  room"), even when the drone could read the mailbox: it reads the room of the mail's mailbox,
  and a drone may not read rooms. `sendJob` now reads it as carrier `system`; it still writes
  nothing.
- The last cut report froze no mail (warning `mail.cannot_freeze`): the kernel asks `freeze` on
  every type the mail carries, and the carrier held no freeze right on `mail:CutRecord`, which is
  still attached when the report asks. The carrier now holds it where it freezes mails; the record
  is removed in the same order before the freeze.
- CI: the repository is public, so its checks never run on self-hosted runners.

## 0.14.1

- Views: the mail node no longer shows `cutStatus` and `cutRound`. They are attributes of the part
  type `mail:CutRecord`, which a path at `mail:Mail` cannot name; the kernel's model refuses such
  an aspect when the catalog is loaded (`aspect.unknown_name`), so 0.14.0 does not load. The
  filter `waitingForCut` shows the state of a cut.
