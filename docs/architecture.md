# Architecture

The mail module stores e-mails and prepares mails for sending. It holds data and rules; programs
outside it talk to mail servers. This page explains how the parts fit together; the details are in
the [developer guide](developer/ops.md).

```mermaid
flowchart LR
  subgraph Outside["Programs outside the module"]
    Imp["Importer<br/>(fetches over IMAP)"]
    SD["Sending drone<br/>(SMTP)"]
    DD["Depositing drone<br/>(IMAP APPEND)"]
    AW["Archiving worker<br/>(PDF/A)"]
    TW["TNEF worker<br/>(winmail.dat)"]
    MM["Mailing module"]
  end
  subgraph Mail["mail module (operations and hooks)"]
    I["import"]
    Q["draft, forward, send"]
    R["sendRendered,<br/>pause-, resume-, cancel-,<br/>deleteCampaign"]
    W["send window"]
    J["sendJob / sent"]
    D["depositPreview, confirmDeposit,<br/>deposit, depositJob / deposited"]
    A["archiveJob / storeArchivePdf"]
    T["tnefJob / addTnefParts"]
  end
  Store[("Kernel: objects in rooms<br/>mail:Mail extends dms:Document")]
  Imp --> I --> Store
  Q --> W
  MM --> R --> W
  W --> Store
  SD -->|filter readyToSend| J --> Store
  DD -->|filter readyToDeposit| D --> Store
  AW -->|filter readyToArchive| A --> Store
  TW -->|filter readyForTnef| T --> Store
```

## Types and rooms

| Type | Role |
|---|---|
| `mail:Mailbox` | One mail account: server, login, sending and depositing settings, readers. Lives in a room of its own. |
| `mail:Mail` | A mail. Extends `dms:Document`; its content is the original message (`message/rfc822`). |
| `mail:MailAttachment` | An attachment or inline part. Extends `dms:Document`; part of its mail. |
| `mail:ArchivePdf` | The PDF/A copy of a mail made by the archiving worker; part of its mail. Not a `dms:Document`. |
| `mail:Deposit` | A draft frozen for the drafts folder of its mailbox: the exact message and where it goes. Part of its mail. |
| `mail:Letterhead`, `mail:LetterheadFile` | A frame for the text of outgoing mails, and its images, stylesheets and fonts. |
| `mail:Report` | An empty marker type of the work rooms: nobody creates objects of it; the right to create it marks the drone or worker that may report. |

Details: [developer/types.md](developer/types.md).

**Rooms.** Rights act at rooms, and an object may lie in several rooms. The module declares these
rooms, all directly below the root room (the `/` is part of the name):

| Room | Holds |
|---|---|
| `mail` | the mailbox rooms (one per mailbox, below it), and every mail, attachment, deposit, archive PDF, archive task and source of the mailboxes below it |
| `mail-private` | the mailboxes of mailbox connections and their mails; no profile of a person names it |
| `mail-work/smtp` | mails the sending drone may report on (filter `reportable`) |
| `mail-work/imap-proposal` | queued deposits of the way `mail-imap-proposal`, and mailboxes the depositing drone reaches (filter `reachedOverImap`) |
| `mail-work/tnef` | TNEF attachments of received mails that wait to be unpacked (placed by `import`, `prepareStock`, `freezeStock`) |
| `mail-work/archive` | open archive tasks (filter `needsArchivePdf`) |

`createMailbox` creates a room for each mailbox below `mail` (or below a given parent room inside
`mail`), puts the mailbox into it and points the mailbox to it (`room`). The mails of a mailbox lie
in that room and follow their mailbox when it is relinked (hook `followMailbox`); attachments,
nested mails, archive PDFs of earlier versions and deposits are parts and follow their mail; new
archive PDFs, archive tasks and sources are created in the room of their mail. The mailbox of a mailbox
connection lies in `mail-private` and in its own room below the connection's room; its mails are
created in `mail-private` and placed in the mailbox's room. An import into a mailbox takes the
attachments and nested mails out of the room they were created in, so they lie only where their
mail lies. Attachments stored by earlier versions keep their own placement in their creation room
as well: the kernel's view does not show which placements are an object's own, and a wrong remove
would abort the order. Whoever reads that creation room therefore still reads such an attachment
after its mail has moved to a mailbox room or to `mail-private`. While a drone or worker has work on an
object, the object lies in that program's work room as well: filter hooks (`placeWork`) put it there
when it enters the filter and take it out when it leaves.

The readers of a mailbox read what lies in its room through the profile `mail:reader`, which the
tenant administrator assigns to them at that room; `readers` at the mailbox records them only. A
mailbox of a mailbox connection has no readers: who reaches it follows from the rights at the
connection's room, which its room lies below. The
module checks every link of a mailbox to a room itself: the room must have been made with the
mailbox (or for it, later, by the module itself) and hold no other mailbox (see [hooks](developer/hooks.md#checkmailboxroom)). `prepareStock`
gives mailboxes without a room their rooms and brings what earlier versions stored
into these rooms.

**Profiles.** Profiles carry no conditions: every right names a fixed room. An assignment without
a room lies in the root room and each right acts at the room it names; an assignment at a room
makes every right act at that room. The profiles of people name `mail`. Each drone and worker has
one profile that reads in `mail` and `mail-private` and writes in its work room, assigned without a
room so that each right acts at the room it names; the write right serves only the write lock the
program takes objects by. A
report is taken only for an object that lies in the work room and only from a caller who may
create the marker `mail:Report` in that work room; a drafter who may write the object does not hold it.
The sending drone's profile comes from the way module `mail-smtp`, the depositing drone's from the
way module `mail-imap-proposal` (not part of this repository). The way module `mail-imap` of the
fetching drone is empty for now: that drone uses `mail:fetcher`.

**Carriers.** The module has two carriers: `system` (profile `keeper`) and `owner` (profile
`ownerGrant`, which only `createOwnMailbox` uses to hand on reader and importer at the room of a
person's own mailbox to that person). Operations check the caller's
rights first, then write the steps the caller may not write directly (queue states, reports of
drones and workers, rooms of mailboxes, imports into a mailbox, placements in rooms) as `system`. Every such write is listed in
[developer/ops.md](developer/ops.md). The carrier's rights are kept small: per room it places and
removes only the types placed there, and at the root room it reads and creates rooms (never writes
them), reads mailboxes, places and removes `mail:Mailbox`, `dms:Channel` and `mail:Mail`, places
`mail:Recheck` and reads `base:Carrier`, because the rooms of connection mailboxes lie below the
connections' rooms, outside the module's rooms. It also reads rooms in `mail` and `mail-private`
(named there as well: a carrier's view lists only the rooms it may read, which the room checks of
`dms:adoptChannel` rely on); the read on accounts and groups (`base:Carrier`) at the root room
serves to link a mailbox to its readers.

## How a mail is stored

1. **The original** is the mail's content, byte for byte as received (`message/rfc822`, file name
   `mail.eml` unless the importer gives one). Nothing the module derives replaces it.
2. **Header data** become attributes, decoded and on one line each: `title` (subject, or
   "(no subject)"), `subject`, `sender`, `from`, `to`, `cc`, `bcc`, `replyTo`, `recipients`,
   `sentAt`, `receivedAt`, `messageId`, `inReplyTo`, `references`, `contentType`, `folder`,
   `flags`; `documentDate` is the day sent, else the day received.
3. **Texts** are texts of `dms:Document`: `txt` and `html` are the bodies verbatim, `md` is the best
   Markdown (from the HTML, else the plain text; images link to the attachment files). `txt` and
   `html` are content; `md` and `mdplain` are derived texts of `dms`, and `dms` cuts `mdplain` from
   `md` itself, so the module writes `txt`, `html` and `md` only.
4. **Attachments** (inline images included) are `mail:MailAttachment` objects, each a `dms:Document`
   with its file, its texts and `concerns`. They are parts of the mail and read and written with the
   rights on the mail.
5. **Nested mails** (a `message/rfc822` part) are mails of their own, parts of their `carrier`, up to
   depth 3; deeper ones stay `.eml` attachments.
6. **The duplicate key** `contentHash` (`mailv2:<hex>`) is a SHA-256 over the normalised content.
   `import` refuses a second mail with the same key in the mailbox's room; a mail already stored in
   another room is linked as `duplicateOf`. The key is not declared unique per room, since work
   rooms hold mails of several mailboxes. Nested mails have no key.

All of it is written in one order: the mail, its attachments and nested mails exist completely or
not at all.

## Paths

### Import

`import` takes a mailbox (or a room) and the original as an upload handle (or base64), parses it
and writes the order above. The importer hands in only the original, whatever its size: a mail the
module cannot read or cut itself (over 16 MiB, or beyond its limits) is stored uncut and cut later
by the cutting drone ([decision 0012](decisions/0012-large-mails-are-cut-by-a-drone.md)). A mail already in the same room is refused (`mail.duplicate`);
two imports of the same mail at the same moment are not caught (imports are not serialised).
Into a mailbox the caller must be
allowed to create mails and attachments in the mailbox's room (`mail.not_importer` otherwise); the module
then searches duplicates and writes as its carrier, so a fetching drone (profile `fetcher`) stores
mails without reading any. The module does not fetch mail; an importer (a drone, a tool, an agent)
calls `import`.

### Draft, reply, forward, compose

- `draft` stores a mail with `sendStatus` `draft` in the room of a mailbox: recipients, subject,
  Markdown text, attachments from upload handles. A draft has no original yet.
- `reply` returns a reply draft (recipients, subject, thread ids, start of the body, a message)
  and writes nothing.
- `forward` stores a new draft forwarding a mail: its text quoted, its attachments named in
  `forwarded` (the same objects, not copies), or the original itself as `<subject>.eml`.
- `compose` builds a finished message and stores nothing, for modules that keep their own letters.

Every message is built in one place, by the message builder of the kernel's text library: the
Markdown text becomes a text part and an HTML part, optionally framed by a letterhead whose images
are embedded. See [decision 0008](decisions/0008-one-message-builder.md).

### Send

`send` builds the final message of a draft (or of a failed mail), stores it as the mail's content
with its header data, key and texts, fixes the envelope recipients and queues the mail
(`sendStatus` `queued`, folder `Sent`). Bcc stays out of the message. A mailbox without
`smtpServer` is refused (`mail.no_smtp`), and so is a draft queued for the drafts folder
(`mail.deposit_queued`). The sending drone takes queued mails from the filter `readyToSend`, reads
each with `sendJob`, sends it unchanged and reports with `sent` (`sent`, `failed` or `retry`). A
retry waits 1, 5, 15, then 60 minutes. A queued mail is fixed as a whole and keeps its mailbox;
`cancelSend` takes it out of the queue (`failed`, `sendError` `cancelSend`) for a caller who may
write it.

```mermaid
stateDiagram-v2
  [*] --> draft: draft / forward
  draft --> queued: send
  queued --> sent: sent(sent)
  queued --> failed: sent(failed)
  queued --> queued: sent(retry)
  failed --> queued: send
  queued --> failed: cancelSend
  queued --> cancelled: cancelCampaign
  [*] --> queued: sendRendered
```

### Mailings

`sendRendered` queues up to 50 mails rendered elsewhere (one per item) in one call, from a
mailbox. With `campaign` the mailing must be approved and name the caller as its dispatcher.
Each item's `key` makes a repeated call safe: a key already queued comes back as `existing`.
Calls into one mailbox are serialised through the mailbox's `queueSeq`: of two at the same moment
the later fails with `version.changed` and, called again, finds the keys of the first.
The mails of one mailing from one mailbox share a `mail:Campaign` in the mailbox's room (created
with the first mails, never frozen, the mailing named by its id only); each open mail points to it
(`campaignRef`) until it freezes. `pauseCampaign` and `resumeCampaign` change only the campaign;
`deleteCampaign` releases its cancelled mails from the send window and deletes it once no open
(neither frozen nor cancelled) mail of it is left.
`cancelCampaign` marks the campaign cancelled and cancels its queued mails, 50 per call. Such mails are `prerendered`:
never rebuilt, no copy in the IMAP sent folder, no archive PDF.

### Send window

Of the queued mails of a mailbox at most `sendWindow` (1 to 1000, default 10) are in its window
(`inWindow` true). Only those stand in the drone's filters; the others wait queued, oldest first.

- Every drone report takes the mail out of the window. A retried mail goes to the back of the
  queue, so a mail to an unreachable domain rotates instead of blocking the others.
- A retried mail may wait for its next try inside the window ("parked") only while fewer than
  half the window is parked.
- The window is filled, oldest first, whenever mails are queued, a report comes in, a campaign is
  cancelled or resumed, or `sendWindow` is written. One fill moves at most 10 mails in.
- Waiting mails of a campaign move in only while their campaign is neither paused nor cancelled
  and their mailing is `approved`; the drone is not offered the mails of a paused campaign
  (`readyToSend`).
- It is a soft limit: orders at the same moment may put a few more mails in.
- `sendRate` (1 to 600 mails per minute, default 30) is handed to the drone with every job; the
  drone keeps the pace.

See [decision 0006](decisions/0006-send-through-a-window-with-module-only-queue-states.md).

### Deposit

A draft can be put into the drafts folder of its mailbox instead of being sent:
`depositPreview` builds and freezes the exact message (with Bcc and an `X-I3cm-Deposit-Id`
header) and its target as a `mail:Deposit` with a fingerprint; an account that may write the draft
confirms that fingerprint (`confirmDeposit`); `deposit` queues it; the depositing drone appends it
over IMAP and reports with `deposited`. The preview records the way module that deposits it
(`way`, `mail-imap-proposal` for a mailbox reached over IMAP or DavMail); a deposit without a known
way (a mailbox reached over `graph`) is refused (`mail.no_deposit_way`). A queued deposit lies in
the work room of its way. A deposited draft sends nothing: whoever sends it from the
mail program is the control. See [decision 0009](decisions/0009-deposit-only-what-was-confirmed.md).

### Archive PDF and TNEF

- **Archive PDF.** A frozen received or sent mail with an original (not a mailing mail) gets an
  archive task (`mail:ArchiveTask`), which stands in the filter `needsArchivePdf` while open. The
  archiving worker reads the job (`archiveJob`), makes a PDF/A copy and stores it with
  `storeArchivePdf` as a frozen `mail:ArchivePdf` beside the mail, or reports a failed try with
  `failArchivePdf` (three tries; `retryArchive` reopens a failed task).
- **TNEF.** Attachments of type TNEF (`winmail.dat`) of a received mail stand in `needsTnef`, and
  the mail waits. The TNEF worker unpacks them and stores the files as further attachments of the
  same mail (`addTnefParts`), or reports a failed try (`failTnef`); the report that ends the
  waiting freezes the mail.

The module renders and parses neither PDF nor TNEF itself.

## Guard hooks

Ordinary writes through the API are checked by hooks of the module
([developer/hooks.md](developer/hooks.md)):

| Hook | Guards |
|---|---|
| `checkMail` | attributes of the queue and the window are written only by the module; a queued mail (and one cancelled in the window) and a mail waiting for TNEF are fixed as a whole, with their nested mails, keep their ends and are not deleted; only a draft gets a letterhead |
| `checkForwarded` | the writer of `forwarded` must read every object named |
| `checkMailboxRoom` | the room of a mailbox; `connection` only by the module; `sendRate`, `sendWindow`, `sendFrom` in range |
| `fillWindow` | refills the send window when `sendWindow` changes |
| `checkAttachment` | TNEF state and parts; an attachment is not unlinked from its mail; attachments of a queued or waiting mail are fixed |
| `checkModuleOnly` | archive tasks, sources and cut records are written only by the module |
| `checkArchivePdf` | an archive PDF points to exactly one mail (`source`, or `mail` for earlier versions) |
| `checkDeposit` | deposits are written only by the module's operations |
| `checkLetterhead` | a letterhead can frame a mail; no SVG files |

Other hooks keep the rooms in order: `placeWork` (filter hooks) puts objects with work into the
work rooms and takes them out again, `followMailbox` keeps a mail in the room of its mailbox, and
`setup` (lifecycle hooks `activate` and `upgrade`) does no work over the stock, so it always fits
the kernel's time limit.

## Errors

Every error of the module is a JSON object with `error_id` (`mail.<what>`), `description`,
`params`, a `hint` naming the next step, and an HTTP `status`: 409 for conflicts, 404 for objects
the caller cannot see or act on, 422 for well-formed input that cannot be processed, 400 otherwise
(limits included). Errors of the kernel (rights, uploads, `integrity.not_unique`,
`version.changed`, `lock.held`) come back unchanged. The full table is in
[developer/ops.md](developer/ops.md#errors).

## Freezing

Received and sent mail is a record. With kernel 0.12 the module freezes it: the kernel then
refuses every change and every deletion of the mail, its attachments and its nested mails
(`object.frozen`), while derived texts (`md`, `mdplain`) stay writable. See
[decision 0010](decisions/0010-freeze-mails-with-kernel-0-12.md).

- **When.** `import` freezes a received mail in the same operation, as the carrier; `sent` freezes
  a sent mail with the drone's report. Drafts, queued, failed and cancelled mails stay open (except a
  cancelled mail the drone had already taken and reports sent), and so
  do mails delivered into the folders `Trash` and `Drafts`; `Junk` freezes like any other folder.
  `import` into a room where the carrier may not freeze is refused as a whole
  (`mail.cannot_freeze`); any error, the 10 s limit included, aborts the whole import. A drone's or
  worker's report on a mail the carrier may not freeze is recorded with a warning and the mail
  stays open, so that no work is done twice.
- **TNEF.** A received mail with a TNEF attachment waits for the TNEF worker (`waitsFor: "tnef"`,
  the attachment in `mail-work/tnef`) and freezes with the report that ends the waiting of its
  last TNEF attachment; the parts are created before, so they freeze with it. While it waits it is
  written only by the module, like a queued mail. TNEF attachments of sent mails are not unpacked.
- **What depends on `dms`.** The module freezes at once and waits for no renderer or unpacker of
  `dms`. The workers of `dms` write the derived texts of frozen attachments with their own
  profiles. Page images and unpacked archive parts of frozen attachments are loose objects of `dms`,
  objects of their own beside the attachment; after moving a mail the module lets `dms` align
  their rooms (`dms:alignRooms`).
- **Archive PDF.** The work list is one `mail:ArchiveTask` per mail, made when it freezes and
  written only by the module; the archiving worker stores the PDF as a new frozen
  `mail:ArchivePdf` beside the mail (`source`), and the task is deleted. `retryArchive` reopens a
  failed task. Archive PDFs of earlier versions stay parts of their mail and freeze with it.
- **Deposits.** `send` deletes deposits of the draft in `preview` or `confirmed`, since a frozen mail
  could not end them later.
- **Stock.** `freezeStock` freezes the mails of earlier versions in pages, with the same rules
  (`dryRun` counts first).
- **Origins.** A further origin of a stored mail is a `mail:Source` beside it, added by `addSource`
  after `mail.duplicate`, also at a frozen mail.
- **Links.** A frozen mail keeps the references it holds itself (`mailbox`, `carrier`,
  `duplicateOf`, `concerns`); the module never writes `concerns`. Objects of other modules that
  relate to a mail hold the reference on their side, which stays free at a frozen mail. The
  module's own later references lie at the new object (`source` of archive PDFs, tasks and
  origins); the link to a letterhead ends before the mail freezes. The guards leave frozen mails to
  the kernel (`object.frozen`). See [decision 0011](decisions/0011-links-to-a-frozen-mail-lie-at-the-other-object.md).

## Planned

The following is **not built yet**. Names and details may change.

- **Full-text search** over mails through the kernel's search index. Until then mails are found
  through views, lists and filters on their attributes.
- **Spam handling.** A mail marked as spam is kept unchanged (never redacted) but is removed
  from direct access and from search.
- **Frozen state and incoming links in the views.** Showing whether a mail is frozen needs the
  kernel to resolve `_frozen` in view paths; a tab "Linked with" listing objects of other modules
  that point to a mail needs a general form in the user interface.
- **The first origin of a mail** recorded by `import` itself as a `mail:Source`; today only further
  origins are recorded, with `addSource`.
