# 0010 — Mails freeze on import and when sent; the module becomes mandatory

- Status: proposed
- Date: 2026-12-06

## Context

Kernel 0.12 brings frozen objects: an object that can no longer be changed or deleted, while
derived texts may still be written. Received and sent mail is a record and should be final. The
kernel 0.12 also drops conditions in profiles, on which the drone and worker profiles of this
module rely. This record describes planned work; nothing of it is built yet.

## Decision

1. `mail` becomes a mandatory module, delivered with the kernel and active in every tenant; type
   names, ids and operation paths stay.
2. A received mail is frozen in the order of `import`; a sent mail when the drone reports it
   sent. Attachments and nested mails freeze with it. Drafts, queued and failed mails stay open.
3. A mail with a TNEF attachment waits until the worker is done, then freezes.
4. A queued mail is written only by the module; `cancelSend` takes it back to `failed`.
5. New archive PDFs are objects of their own that point to their mail, frozen when stored; the
   work list becomes a task object per mail.
6. Profiles carry no conditions: each drone and worker gets a read profile on the module room and a
   write profile on a work room; delivery ways become small modules.
7. Existing mails are frozen in batches by `freezeStock`.

## Alternatives considered

- **Freezing later, after a grace period:** more states, more rules, and a window in which records
  could change.
- **Keeping archive PDFs as parts:** a part cannot be added to a frozen mail.

## Consequences

A received mail is final once imported. A mailbox with frozen mails can no longer be deleted.
Objects that relate to a mail keep the reference on their side. Operators reassign drone and worker
profiles at the upgrade.
