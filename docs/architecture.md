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
    J["sendJob, beginAttempt,<br/>recordAttempt"]
    D["depositPreview, confirmDeposit,<br/>deposit, depositJob / deposited"]
    A["archiveJob / storeArchivePdf"]
    T["tnefJob / addTnefParts"]
    F["freezeReady (schedule)"]
  end
  Store[("Kernel: objects in rooms<br/>mail:Mail extends dms:Document")]
  Imp --> I --> Store
  Q --> W
  MM --> R --> W
  W --> Store
  SD -->|filter readyToSend| J --> Store
  DD -->|filter readyToDeposit| D --> Store
  AW -->|filter readyToArchive| A --> Store
  TW -->|filter readyToTnef| T --> Store
  F --> Store
```

## Types and rooms

| Type | Role |
|---|---|
| `mail:Mailbox` | One mail account: server, login, sending and depositing settings, readers. Lives in a room of its own. |
| `mail:Mail` | A mail. Extends `dms:Document`; its content is the original message (`message/rfc822`). |
| `mail:MailAttachment` | An attachment or inline part. Extends `dms:Document`; part of its mail. |
| `mail:ArchivePdf` | The PDF/A copy of a mail made by the archiving worker, beside its mail (`source`), frozen with its PDF; open (`state` `open`) while it is the archive work of a mail frozen before. Not a `dms:Document`. Earlier versions stored it as a part of the mail. |
| `mail:Imported` | Where a received mail was first found; part of its mail, freezes with it. |
| `mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder` | The work of the inbox and the archive: processing types the kernel counts (attempts, waits, failures), attached and detached only by the module. `mail:CutRecord` (an uncut mail) and `mail:Recheck` (re-check of a frozen mail) work the same way. |
| `mail:SendOrder`, `mail:SendLog` | The order to send a mail (a processing type) and what happened to its sending. |
| `mail:DeliveryEvent` | A bounce or complaint for a mail that froze before it came. |
| `mail:Deposit` | A draft frozen for the drafts folder of its mailbox: the exact message and where it goes. Part of its mail. |
| `mail:LetterheadSeries` | The mark of a template series of `tpl` that frames the text of outgoing mails: its published editions hold the frame, their assets the images, stylesheets and fonts. |
| `mail:Letterhead`, `mail:LetterheadFile` | Kept for the stock: letterheads of earlier versions, brought over to `tpl` by `prepareStock`. |
| `mail:Report` | An empty marker type of the work rooms: nobody creates objects of it; the right to create it marks the drone that may report on an object in its work room (depositing drone, mails queued by earlier versions). |
| `mail:CampaignWrite`, `mail:SendRight`, `mail:OwnMailbox` | Empty marker types: the right to create them is the right to change unsent campaign mails (the mailing module's carrier), to send from a mailbox, and to make an own mailbox. |

Details: [developer/types.md](developer/types.md).

**Rooms.** Rights act at rooms, and an object may lie in several rooms. The module declares these
rooms, all directly below the root room (the `/` is part of the name):

| Room | Holds |
|---|---|
| `mail` | the mailbox rooms (one per mailbox, below it), and every mail, attachment, deposit, archive PDF, delivery event and source of the mailboxes below it |
| `mail-private` | the mailboxes of mailbox connections and their mails; no profile of a person names it |
| `mail-work/smtp` | mails with an order to send (filter `sendWork`) and mails queued by earlier versions the sending drone may report on (filter `reportable`) |
| `mail-work/imap-proposal` | queued deposits of the way `mail-imap-proposal`, and mailboxes the depositing drone reaches (filter `reachedOverImap`) |
| `mail-work/tnef` | no longer used: earlier versions put TNEF attachments waiting to be unpacked here; they leave when `upgradeStock` gives them orders |
| `mail-work/archive` | no longer used: earlier versions put open archive tasks here; `upgradeStock` turns them into archive work and deletes them |

`createMailbox` creates a room for each mailbox below `mail` (or below a given parent room inside
`mail`), puts the mailbox into it and points the mailbox to it (`room`). The mails of a mailbox lie
in that room and follow their mailbox when it is relinked (hook `followMailbox`); attachments,
nested mails, archive PDFs of earlier versions and deposits are parts and follow their mail; new
archive PDFs, delivery events and sources are created in the room of their mail. The mailbox of a mailbox
connection lies in `mail-private` and in its own room below the connection's room; its mails are
created in `mail-private` and placed in the mailbox's room. An import into a mailbox takes the
attachments and nested mails out of the room they were created in, so they lie only where their
mail lies. Attachments stored by earlier versions keep their own placement in their creation room
as well: the kernel's view does not show which placements are an object's own, and a wrong remove
would abort the order. Whoever reads that creation room therefore still reads such an attachment
after its mail has moved to a mailbox room or to `mail-private`. While the sending or depositing
drone has work on an object, the object lies in that program's work room as well: filter hooks
(`placeWork`) put it there when it enters the filter and take it out when it leaves. The workers of
the inbox and the archive need no work room: their work is an order on the object itself.

The readers of a mailbox read what lies in its room through its seats: the room is of the room
kind `mail:mailbox`, and whoever holds its seat `informed`, `handler`, `responsible` or `owner` gets the
seat's profile (`seatReader`, `seatDrafter`, `seatSender`, `seatOwner`) there from the kernel.
`readers` at the mailbox is derived by the kernel from the holders of the four seats; nobody
writes it. Direct assignments of `mail:reader` and the like at the room, from before the seats,
keep working until the phase `seats` of `prepareStock` moves them onto seats. A mailbox of a mailbox connection has no
readers: who reaches it follows from the rights at the
connection's room, which its room lies below. The
module checks every link of a mailbox to a room itself: the room must have been made with the
mailbox (or for it, later, by the module itself) and hold no other mailbox (see [hooks](developer/hooks.md#checkmailboxroom)). `prepareStock`
gives mailboxes without a room their rooms and brings what earlier versions stored
into these rooms.

**Profiles.** Profiles carry no conditions: every right names a fixed room. An assignment without
a room lies in the root room and each right acts at the room it names; an assignment at a room
makes every right act at that room. The profiles of people name `mail`. Each drone and worker has
one profile, assigned without a room so that each right acts at the room it names. It reads in
`mail` and `mail-private` and writes its order types there (`archiver`: `mail:ArchiveOrder` and
`mail:ArchivePdf`; `tnefReader`: `mail:TnefOrder`; `cutter`: `mail:CutRecord`,
`mail:RecheckOrder` and `mail:Recheck`), or in its work room (the sending and depositing drones);
the write right serves only the write lock the program takes its work by. A report on an order is
taken only from a caller who may write the order's type at the object; failed attempts go to the
kernel (`fail`), which counts them and, after the last, attaches a failure that the tenant
administrators resolve in the kernel's failure list. Reports on objects in a work room are taken
only from a caller who may create the marker `mail:Report` in that work room. A drafter who may
write the object holds neither right.
The sending drone's profile comes from the way module `mail-smtp`, the depositing drone's from the
way module `mail-imap-proposal` (not part of this repository). The way module `mail-imap` of the
fetching drone is empty for now: that drone uses `mail:fetcher`.

**Carriers.** The module has two carriers: `system` (profile `keeper`) and `owner` (profile
`ownerGrant`, which only `createOwnMailbox` uses to hand on reader and importer at the room of a
person's own mailbox to that person). Operations check the caller's
rights first, then write the steps the caller may not write directly (orders, reports of
drones and workers, freezing, rooms of mailboxes, imports into a mailbox, placements in rooms) as
`system`. Every such write is listed in
[developer/ops.md](developer/ops.md). The carrier's rights are kept small: per room it places and
removes only the types placed there (in the rooms of mails and attachments on every type, `*`,
on purpose: a mail may carry parts of other modules), and at the root room it reads and creates
rooms (never writes them), reads mailboxes, places and removes `mail:Mailbox`, `dms:Channel`,
`mail:Mail` and the parts of a mail of this module only (never part types of other modules), places
`mail:Recheck`, because the rooms of connection mailboxes lie below the connections' rooms,
outside the module's rooms. It also reads rooms in `mail` and `mail-private` (named there as
well: a carrier's view lists only the rooms it may read, which the room checks of
`dms:adoptChannel` rely on), and there deletes the rooms of deleted mailboxes and reads the
groups, assignments and memberships placed in them (`dropMailboxRoom`). It reads no accounts or
groups (`base:Carrier`): the readers are seated in the caller's name, and `readers` is derived by
the kernel. `createMailbox` judges which readers it can seat in the caller's view, since the seats are
ordered in the caller's name and a view shows only the parts its reader may read. The carrier `owner` reads accounts and groups
(`base:Carrier`) at the root room as well: the kernel seats no holder the seating identity cannot
read (`object.not_found` on the holder), and the person it seats may lie in any room.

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
calls `import`. The mail stays open: it gets `mail:Imported` and its work as orders (TNEF, re-check,
then its archive PDF) and freezes once they are done (see Freezing). An importer may say that a
mail needs no archive PDF (`archive: false`) or bring one made elsewhere (`archivePdf`).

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
with its header data, key and texts, fixes the envelope recipients and places the order to send
(`mail:SendOrder`, with its `mail:SendLog`); folder `Sent`, Bcc stays out of the message. A mailbox
without `smtpServer` is refused (`mail.no_smtp`), and so is a draft queued for the drafts folder
(`mail.deposit_queued`) or a received mail (`mail.imported`). The sending drone takes orders from
the filter `readyToSend` (the send window), reads each with `sendJob`, notes the attempt
(`beginAttempt`), sends the message unchanged and reports it (`recordAttempt`: `sent`, `retry`,
`failed`, `unclear`). The kernel counts failed attempts and lets the order wait between them; a
final answer of the server ends the order at once. A mail with an order is fixed as a whole;
`withdrawSending` takes it back. A mail reported sent waits for bounces (`bounceWait` of its
mailbox, default 30 days), gets its archive PDF and then freezes.

```mermaid
stateDiagram-v2
  [*] --> draft: draft / forward
  draft --> placed: send / sendRendered
  placed --> placed: recordAttempt(retry)
  placed --> unclear: recordAttempt(unclear)
  unclear --> placed: resolveUnclear(resend)
  placed --> sent: recordAttempt(sent)
  unclear --> sent: resolveUnclear(sent)
  placed --> failed: recordAttempt(failed, final)
  placed --> draft: withdrawSending
  failed --> placed: send
  sent --> frozen: freezeReady (bounce wait over, archive PDF made)
```

Mails queued by earlier versions (`sendStatus` `queued`) become orders through `upgradeStock` and
the schedule `convertStock`.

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
`cancelCampaign` marks the campaign cancelled and cancels its queued mails, 50 per call. Such mails are `prerendered`
(stored finished: never rebuilt); their `archive` and `sentCopy` `false` give them no copy in the
IMAP sent folder and no archive PDF.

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

- **Archive PDF.** Before a received or sent mail freezes, the archiving worker makes its PDF/A
  copy: the mail carries `mail:ArchiveOrder` (filters `needsArchivePdf`, `readyToArchive`), unless
  its `archive` is `false` (mailing mails, or an importer's choice). The worker reads the job
  (`archiveJob`), makes the PDF and stores it with `storeArchivePdf` as a `mail:ArchivePdf` beside
  the mail, frozen with its PDF, which ends the order; a failed attempt it reports to the kernel.
  For a mail frozen before its PDF was made, the work is an open `mail:ArchivePdf`
  (`needsArchiveStock`). `attachArchivePdf` (and `import` with `archivePdf`) stores a PDF made
  elsewhere.
- **TNEF.** Each TNEF attachment (`winmail.dat`) of a received mail carries `mail:TnefOrder`
  (filters `needsTnef`, `readyToTnef`). The TNEF worker unpacks it and stores the files as further
  attachments of the same mail (`addTnefParts`), which ends the order; a failed attempt it reports
  to the kernel. When the mail's last inbox work ends, it gets its archive order.

The module renders and parses neither PDF nor TNEF itself.

## Guard hooks

Ordinary writes through the API are checked by hooks of the module
([developer/hooks.md](developer/hooks.md)):

| Hook | Guards |
|---|---|
| `checkMail` | attributes of the queue and the window are written only by the module; a mail placed for sending or uncut is fixed as a whole; a received or sent mail until it freezes, and an unsent mail of a campaign (except for the mailing module's carrier), keep their header data, content, texts, attachments, nested mails and links, while folder, flags and attachable types stay free; only a draft gets a letterhead |
| `checkForwarded` | the writer of `forwarded` must read every object named |
| `checkMailboxRoom` | the room of a mailbox; `connection` only by the module; `sendRate`, `sendWindow`, `bounceWait`, `sendFrom` in range |
| `fillWindow` | refills the send window when `sendWindow` changes |
| `checkAttachment` | TNEF state and parts; an attachment is not unlinked from its mail; attachments of a protected mail are fixed |
| `checkModuleOnly` | orders, `mail:Imported`, delivery events, archive PDFs, sources, cut records and re-checks are written only by the module (the kernel detaching an order whose failure was discarded passes) |
| `onOrderDetached` | when an administrator discards a failure of the inbox or archive work, the mail is marked `incomplete` (or gets `archive: false`) and freezes as it is |
| `checkArchivePdf` | an archive PDF points to exactly one mail (`source`, or `mail` for earlier versions) |
| `checkDeposit` | deposits are written only by the module's operations |
| `checkLetterheadSeries` | a draft points only to a marked series with an edition in force that the writer reads; `letterheadEdition` only from the module; the mark is taken off only by the module, a marked series deleted only with `delete@tpl:Template` |
| `checkLetterhead` | a letterhead of an earlier version can frame a mail; no SVG files; `convertedTo` only from the module |
| `releaseReferences` | a delete keeps the links and a live reference protects its target (kernel 0.13.0-beta.1): the module's own objects that point at a deleted mail, attachment, campaign or letterhead of an earlier version let go of it in the same order (deleted with it, or unlinked); a mailbox with live mails, a letterhead series in use and references of other modules stay protected |
| `dropMailboxRoom` | the room of a deleted mailbox goes with it as the carrier, in the same order (kernel 0.13.0-beta.5 ends its seat groups, their memberships and assignments with it); a refused delete would abort the delete of the mailbox, so the room stays when anything could refuse it: the carrier may not delete it, another group, assignment or membership lies there, the carrier cannot see into it (outside `mail` and `mail-private`), or the kernel's trial (`blockers`) finds something in the way; such a room keeps its seats and `prepareStock` lists it (phase `leftRooms`) |

Other hooks keep the rooms in order: `placeWork` (filter hooks) puts the objects of the sending and
depositing drones into their work rooms and takes them out again, `followMailbox` keeps a mail in the room of its mailbox, and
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

Received and sent mail is a record. The module freezes it: the kernel then refuses every change
and every deletion of the mail, its attachments and its nested mails (`object.frozen`), while
derived texts (`md`, `mdplain`) stay writable. Mails freeze last, once the module's work on them is
done. See [decision 0010](decisions/0010-freeze-mails-with-kernel-0-12.md) for freezing itself;
earlier versions froze a mail at its import or when it was reported sent.

- **When.** The schedule `freezeReady` (every 10 minutes, as the carrier) freezes a page of the
  filter `readyToFreeze`: received mails (`mail:Imported`) once no order and no failure hangs at
  them or their parts (cut, TNEF, re-check, archive, and processing types of other modules), sent
  mails once their send log is closed (the wait for bounces, `bounceWait` of the mailbox, is over,
  or every envelope recipient bounced). It pages through `freezeCandidate`, the filter without the
  attributes of the attached types and without `_freezable`, and checks those per mail: the kernel
  tests such an attribute with a subquery per mail and `_freezable` with a recursive query over
  the parts per mail, which takes minutes on a tenant with a hundred thousand mails. Work types
  and open failures on the mail itself are told from the page; a part held open deeper makes the
  kernel refuse the freeze (`object.no_freeze`), and the mail is passed over. A mail
  whose archive PDF is wanted and not made is never
  frozen: it gets its archive order instead. Drafts and mails whose sending failed never freeze;
  received mails freeze in every folder (`Trash`, `Drafts` and `Junk` too). The schedule pages on
  past mails the kernel refuses, so they do not hold back the others; the carrier may freeze every
  type, so part types of other modules freeze with the mail. `import` into a room where the carrier may not freeze is
  refused as a whole (`mail.cannot_freeze`); any error, the 10 s limit included, aborts the whole
  import.
- **Until then.** A received or sent mail, and every unsent mail of a campaign, is protected by the
  guard hooks: only the module changes its header data, content, texts, attachments, nested mails
  and links; its folder, flags and the attachable types of other modules (at its attachments too)
  stay free. A module that
  wants its own work on a mail done before the freeze attaches a processing type of its own: the
  mail waits for it.
- **Failures.** The inbox and archive work are orders the kernel counts. After the last failed
  attempt the kernel attaches a failure, which the tenant administrators resolve in the kernel's
  failure list. Discarding it ends the work: the mail is marked `incomplete` (`mail:Imported`) or
  gets no archive PDF (`archive: false`), and freezes as it is.
- **Bounces.** `recordDeliveryEvent` records a bounce or complaint for a reporter holding the marker
  `mail:DeliveryReport` (profile `deliveryReporter`): in the send log while the mail is open (the
  newest 200 events, all counted), as a `mail:DeliveryEvent` pointing to it, frozen when it is
  made, once the mail is frozen.
- **What depends on `dms`.** The module waits for no renderer or unpacker of `dms`; the workers of
  `dms` write the derived texts of attachments with their own profiles, also at frozen ones. Page
  images and unpacked archive parts of frozen attachments are loose objects of `dms`, objects of
  their own beside the attachment; after moving a mail the module lets `dms` align their rooms
  (`dms:alignRooms`).
- **Deposits.** `send` deletes deposits of the draft in `preview` or `confirmed`, since a frozen mail
  could not end them later.
- **Stock.** `freezeStock` freezes the mails of `readyToFreeze` in pages for a mailbox
  administrator (`dryRun` counts first). The work of earlier versions (archive tasks, mails waiting
  for TNEF in `mail-work/tnef`) becomes orders through `upgradeStock` and the schedule
  `convertStock`; received mails without `mail:Imported` get it through `upgradeStock` only.
- **Origins.** `import` records the first origin of a mail itself, in `mail:Imported` at the mail
  (`importedVia` the origin, the mailbox account, the folder or file name, the time). A further
  origin of a stored mail is a `mail:Source` beside it, added by `addSource` after
  `mail.duplicate`, also at a frozen mail.
- **Links.** A frozen mail keeps the references it holds itself (`mailbox`, `carrier`,
  `duplicateOf`, `concerns`); the module never writes `concerns`. Objects of other modules that
  relate to a mail hold the reference on their side, which stays free at a frozen mail. The
  module's own later references lie at the new object (`source` of archive PDFs and origins,
  `mail` of delivery events and re-checks); the links to a letterhead and a campaign end when the
  mail freezes. The guards leave frozen mails to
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
