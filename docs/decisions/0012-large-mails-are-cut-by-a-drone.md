# 0012 — Large mails are cut by a drone

- Status: accepted
- Date: 2026-12-09

## Context

Module code reads at most 16 MiB of an object's content or an upload, and parses inside a
WebAssembly sandbox with fixed limits on time and memory. Mails can be larger than that, or have
more parts or deeper nesting than the module's own reading allows. Until now an importer had to
split such a mail itself and hand in the original, a stripped copy and the large parts separately.
Importers should only have to hand in the original, whatever its size; and a mail that cannot be
read must still be stored, so that nothing fetched is lost.

## Decision

1. `import` reads and cuts a mail itself when it can (up to 16 MiB, within its limits), as before:
   header data, texts, attachments and the key at once.
2. A mail it cannot read or cut itself, handed in as a complete upload, is stored **uncut**: the
   original as content (attached from the upload, of any size), header data empty, with the part
   `mail:CutRecord` attached: partly done work on the mail itself, which the drone finds by a
   named filter on that type, not a job in a queue or a work room. A mail with the same original in the room
   is refused as a duplicate (stage 1, by the content's SHA-256).
3. A cutting drone (profile `mail:cutter`) reads the original outside the module, with the same
   reading code as the module but higher limits, and reports header data, texts, attachments and
   nested mails in groups (`cutMail`). The module checks every group (content unchanged, round,
   order, idempotency key, limits) and writes it as the carrier.
4. The last group computes the key as the module's own reading would, applies the duplicates of
   stage 2 (same key), ends the waiting and settles the mail as `import` does: an open folder,
   TNEF, or archive task and freezing.
5. Until then the mail is written only by the module; `reply` and `forward` are refused
   (`mail.not_cut`), and `freezeStock` leaves it alone. A failed cut is retried three times, may
   be restarted in a new round, and is opened again by `retryCut`.

## Alternatives considered

- **Every mail uncut, always cut by the drone:** costs every mail the drone's round trip and keeps
  no parser out of the module, which needs it for composing and sending anyway.
- **Importers cut large mails themselves** (`stripped`, `parts`): every importer would have to
  carry the same cutting logic and its limits. Rejected: an importer hands in the original and the
  mailbox, nothing else. The module still takes `stripped` and `parts` from earlier importers as a
  transition; they are not part of the contract for importers and will be removed.
- **Refuse what the module cannot read:** the mail would stay on the server or be lost.

## Consequences

- A large mail is stored at once but has no header data, texts or key until the drone has cut it;
  lists and searches show it as "being cut".
- Duplicates of a large mail in other rooms are found only after the cut (stage 2).
- The drone's reports are checked like other reports (decision [0007](0007-reports-written-as-the-carrier.md)):
  only the drone (it may write the mail's `mail:CutRecord`, which it locks the mail by; it has no
  write on the mail) may report, and a report on a changed
  original is refused.
- The module and the drone must use the same reading code, or the key of a cut mail would differ
  from that of the same mail read by the module. The reading code is the crate `mail-read` in
  `ops/read` (the module's `mail-logic` uses it too); the drone pins it by tag and reads with
  `parse::parse_limited` and limits of its own (more parts and nested mails, the same `level`).
