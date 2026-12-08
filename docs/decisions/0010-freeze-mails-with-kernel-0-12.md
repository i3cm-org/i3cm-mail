# 0010 — Mails freeze on import and when sent; the module becomes mandatory

- Status: accepted (module 0.13): all points are built.
- Date: 2026-12-06; amended 2026-12-07 and 2026-12-08

## Context

Kernel 0.12 brings frozen objects: an object that can no longer be changed or deleted, while
derived texts may still be written. Received and sent mail is a record and should be final. The
kernel 0.12 also drops conditions in profiles, on which the drone and worker profiles of this
module relied: rights act at rooms, and every right of a profile names a fixed room.

## Decision

1. `mail` becomes a mandatory module, active in every tenant; type names, ids and operation paths
   stay. *(Built.)*
2. A received mail is frozen in the operation `import`; a sent mail when the drone reports it
   sent. Attachments and nested mails freeze with it. Drafts, queued and failed mails stay open,
   and so do mails delivered into the folders `Trash` and `Drafts`, which are not records yet;
   `Junk` freezes, since spam is handled by hiding, not by changing. The module freezes at once and
   does not wait for renderers or unpackers of `dms`: page images and unpacked archive parts of
   frozen attachments depend on a later `dms` that makes them objects of their own. An import into
   a room where the module's carrier may not freeze is refused as a whole. *(Built.)*
3. A received mail with a TNEF attachment waits until the worker is done (`waitsFor`), then
   freezes; while it waits only the module writes it, its attachments and nested mails. TNEF
   attachments of a sent mail are not unpacked. *(Built.)*
4. A queued mail is written only by the module and keeps its mailbox; `cancelSend` takes it back
   to `failed`. *(Built.)*
5. New archive PDFs are objects of their own that point to their mail (`source`), frozen when
   stored; the work list becomes a task object per mail (`mail:ArchiveTask`), written only by the
   module. *(Built.)*
6. Profiles carry no conditions; every right names a fixed room. *(Built.)*
   - The module declares the rooms `mail` (mailbox rooms, and the mails, attachments, deposits and
     archive PDFs of the mailboxes below it), `mail-private` (mailboxes of mailbox connections and
     their mails; no profile of a person names it) and
     one work room per drone or worker (`mail-work/smtp`, `mail-work/imap-proposal`,
     `mail-work/tnef`, `mail-work/archive`), all directly below the root room.
   - An object lies in several rooms: a mail in the room of its mailbox, and, while a drone or
     worker has work on it, in that program's work room as well. Filter hooks put it there and take
     it out again.
   - Each drone and worker gets one profile that reads in `mail` and `mail-private` and writes in
     its work room, assigned without a room. It may report only on an object in its work room and
     only if it may create the empty marker type `mail:Report` at that object, which its profile
     allows in its work room only; so a clerk who may write the object cannot report in its place.
     The sending drone and the two workers keep `write` on the mail or attachment in their work
     room only because the kernel's write lock, by which they take an object, needs it; the
     object itself is changed by their reports, written as the carrier.
   - The readers of a mailbox get `mail:reader` at the mailbox's room from the tenant
     administrator; `readers` at the mailbox is a record only. A mailbox of a mailbox connection
     has no readers at all: who reaches it follows from the rights at the connection's room, which
     its room lies below.
   - The carrier `system` gets only the rights its writes need, per room. It places and removes
     only the types placed in a room: mailboxes, mails and attachments in `mail` and
     `mail-private` (a mailbox moves into its room, a mail follows its mailbox, imported parts
     leave the room they were made in); mails in `mail-work/smtp` and `mail-work/archive`;
     mailboxes and deposits in `mail-work/imap-proposal`; attachments in `mail-work/tnef`. At the
     root room it reads rooms and mailboxes, creates rooms but writes none, and places and removes
     mailboxes and mails: the rooms of connection mailboxes lie below the connections' rooms,
     wherever those lie, outside the module's rooms. It no longer reads accounts, since nobody is
     made a reader of a connection mailbox.
   - The sending drone's profile comes from a small way module `mail-smtp`; the depositing drone's
     from a way module `mail-imap-proposal` outside this repository. The way module `mail-imap` of
     the fetching drone exists but brings no profile yet (the drone uses `mail:fetcher`).
7. Existing mails are frozen in batches by `freezeStock`; what earlier versions stored is brought
   into the rooms in batches by `prepareStock`. *(Built.)*
8. A further origin of a stored mail is a `mail:Source` beside it, added by `addSource`, also at a
   frozen mail. *(Built; `import` does not record the first origin yet.)*

## Alternatives considered

- **Freezing later, after a grace period:** more states, more rules, and a window in which records
  could change.
- **Keeping archive PDFs as parts:** a part cannot be added to a frozen mail.
- **Two profiles per drone (a read profile at `mail`, a write profile at the work room):** one
  profile assigned without a room says the same with one assignment.
- **Asking for the right to report at the work room:** a room object lies in the root room, which a
  drone assigned without a room cannot read; the right is asked at the object reported on.

## Consequences

Operators reassign drone and worker profiles at the upgrade, and tenant administrators assign
`mail:reader` at each mailbox room for its readers. A mail moves with its mailbox: relinking its
`mailbox` puts it into the new mailbox's room. The duplicate key can no longer be declared unique
per room, because work rooms hold mails of several mailboxes: two imports of the same mail at the
same moment are not caught (this changes [0004](0004-duplicates-by-content-hash-per-room.md)).
Calls of `sendRendered` into one mailbox are serialised through a counter at the mailbox
(`queueSeq`), so a campaign key is still queued once. Attachments stored by earlier versions keep
their own placement in the room they were created in, since the kernel's view does not show which
placements are an object's own.
A received mail is final once imported, a mailbox with frozen mails can no longer be deleted, and
objects that relate to a mail keep the reference on their side. Deposits of a draft that is sent
are deleted unless queued, since a frozen mail cannot end them later. Asking whether the module may
freeze in a room is not possible before the mail exists (a room does not carry the type), so
`import` asks at the new mail within the operation and aborts it when the answer is no. A clerk
can no longer correct a received mail; a correction is a new object that refers to it.

Parts take every right of their whole from kernel 0.12 on, deleting and freezing included. The
type check therefore warns for the two parts without `@inheritsRights` (`Mail.carrier`, a nested
mail, and `Deposit.mail`) and notes `@inheritsRights` as redundant at the three parts that keep it
(`MailAttachment.mail`, `ArchivePdf.mail`, `LetterheadFile.letterhead`). Both are expected and
left visible: the widening is intended (a nested mail and a deposit belong to their mail), and the
redundant marker records that those parts always took the rights of their whole. Dropping it would
turn the three notes into three more warnings. The check runs over the catalog with the required
modules, whose parts add warnings of their own: with `dms` (`Image.document`) and `tasks`
(`Task.parent`) next to the two of `mail`, four `partOf.rights_widened` warnings are expected (the
check's output does not name the attributes).
