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
- `reply` and `forward` failed on every call (404 `module.impersonate_denied`): they read the mail
  as carrier `system` to refuse a mail that is still being cut, but were not declared to
  impersonate it. `compose` and `draft` (and `forward`, which stores its draft like `draft`) read
  the room of the mailbox as the carrier; undeclared, that read failed and they fell back to the
  room the caller sees, so they failed (`mail.not_a_mailbox`, "the mailbox has no room") for a
  caller without an assignment in the mailbox's room. All four are now declared with
  `impersonates: ["system"]`; what they write is still written in the caller's identity.
- A test checks, for every operation, that each carrier its code can reach is declared in its
  `impersonates`.
- CI: the repository is public, so its checks never run on self-hosted runners.

Upgrading from 0.14.1:
- Mails whose last cut report ran under 0.14.1 were not frozen and stay open without an archive
  task. `freezeStock`, run by an administrator who may write their mailboxes (see the operator
  guide, "Freezing"), freezes them and gives them their archive tasks; run it until it answers
  `next: null`, with `dryRun: true` first to count.
- Mails queued while `sendJob` failed stay queued; the sending drone sends them after the update.
  Nothing needs to be done.

## 0.14.1

- Views: the mail node no longer shows `cutStatus` and `cutRound`. They are attributes of the part
  type `mail:CutRecord`, which a path at `mail:Mail` cannot name; the kernel's model refuses such
  an aspect when the catalog is loaded (`aspect.unknown_name`), so 0.14.0 does not load. The
  filter `waitingForCut` shows the state of a cut.
