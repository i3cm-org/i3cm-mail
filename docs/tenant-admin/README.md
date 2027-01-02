# Tenant administration

What a tenant administrator sets up for mail: activating the module, mailboxes and their readers,
and the profiles of people, agents, drones and workers. Profiles are assigned with
`POST /v1/assignments` as for every module (see the kernel's tenant administrator guide).

## Activating

The module is mandatory: it is active in every tenant from the start, together with `base` and
`dms`. Activation creates the module rooms (`mail`, `mail-private` and the work rooms
`mail-work/smtp`, `mail-work/imap-proposal`, and `mail-work/tnef` and `mail-work/archive`, which
only earlier versions filled), the profiles
below, the carriers `system` and `owner`, and the room kind `mail:mailbox` (see Seats), and runs
the lifecycle hook `setup`, which only gives rooms of mailboxes made before the room kind their
kind (`prepareStock` gives mailboxes without a room one).

## Profiles

Rights act at rooms. Profiles carry no conditions: every right names a fixed room. This is the
kernel's rule for assignments:

- An assignment **without a room** lies in the root room, and each right of its profile acts at
  the room the profile names. The profiles of people name the module room `mail`, so assigned
  without a room they reach every mailbox below `mail` (not `mail-private`).
- An assignment **at a room** (`room` on the assignment) makes every right of the profile act at
  that room. Assigned at the room of a mailbox, a profile reaches that mailbox and what lies in its
  room.
- **Do not assign profiles of people with `room` set to the root room's id.** Every right would
  then act at the root room and reach everything below it: `mail-private`, the work rooms, and the
  rooms of other
  modules.

Create mailbox rooms below `mail` (`createMailbox` does).

| Profile | For | What it allows |
|---|---|---|
| `mail:reader` | people and agents who read mail; the readers of a mailbox (at its room) | reads mailboxes, mails, attachments (with their loose `dms` documents and images), deposits, archive PDFs, the origins of mails (`mail:Source`, `mail:Imported`), the orders to send, unpack, archive, cut and re-check with their send logs and failures, and delivery events |
| `mail:importer` | importers that also read | `reader`, and creates mails and attachments; changes nothing |
| `mail:drafter` | people and agents who work with mail but do not send | `importer`, and writes, moves and deletes mails and attachments (drafts among them); deletes and moves archive PDFs; deletes deposits (cancels them); uses letterheads read with `tpl:user` (see Letterheads) (and archive tasks of earlier versions); may put drafts into the drafts folder, but not `send`. Received and sent mails it cannot change beyond folder and flags until they freeze, nor delete; it moves only plain drafts: a mail placed for sending, sent, failed or received carries parts (`mail:SendOrder`, `mail:SendLog`, `mail:Imported`) on which the profile blocks place and remove, and a block on any type of the object stops the move (the kernel runs no hook on place and remove); the block binds the person also where another profile gives place or remove on `mail:Mail`, so only a tenant administrator moves such mails by hand; frozen mails, attachments and archive PDFs it can no longer change or delete |
| `mail:sender` | people and agents who send mail | `drafter`, and sends from the mailboxes below the room it is assigned at (`send`, `cancelSend`, `sendRendered` without a mailing): it may create the marker `mail:SendRight` there |
| `mail:clerk` | existing assignments only (deprecated) | the same as `sender`; kept so that existing assignments keep working. Assign `drafter` or `sender` instead |
| `mail:mailboxAdmin` | administrators of mailboxes | creates, writes and deletes mailboxes (with their `dms:Channel` part; a mailbox with live mails is not deleted; its room goes with it, with its seats, unless another group, assignment or membership lies there or the kernel finds something else in the way; then it stays with its seats and the phase `leftRooms` of `prepareStock` lists it) and their settings (and `bounceWait`, how long sent mails wait for bounces); it does not seat readers, unless it may also grant at the mailbox's room; reads archive tasks of earlier versions and, from 0.25.0, the letterheads of earlier versions (`mail:Letterhead` in `mail`, for the page Letterheads); `createMailbox`, `linkMailboxRoom`, `retryCut`, `freezeStock`, `prepareStock`, `upgradeStock` |
| `mail:mailboxUser` | modules that build their own messages; people who bring in their own mail with a client on their computer | reads mailboxes (`compose`; letterheads with `tpl:user`); may make one own mailbox per address with `createOwnMailbox`, in a room below `mail-private` that no drafter or sender reads, and is then seated on its seat `owner` by the module |
| `mail:letterheadEditor` | kept for series of kind `other` (a series of kind `letterhead` needs no mark and no right of this module) | attaches the mark `mail:LetterheadSeries` to template series of `tpl` of kind `other` or `letterhead` (in `tpl` and below; give it together with `tpl:user` or `tpl:author` at the series' room, else it cannot see the series); nobody takes it off, a letterhead ends with `tpl:retire`; writing the series, its editions and assets, and publishing them, needs `tpl:author` at the series' room |
| `mail:deliveryReporter` | a drone or module that reports bounces and complaints (included in its own profile) | reads mails and reports their bounces and complaints (`recordDeliveryEvent`, marker `mail:DeliveryReport`) |
| `mail:fetcher` | the fetching drone only | reads mailboxes in `mail` and `mail-private`, stores mails with `import`; reads no mail |
| `mail-smtp:dispatcher` | the sending drone only (way module `mail-smtp`, a signed asset of each release from 0.22.1: the operator installs and activates it first, see [Way modules](../operator/README.md#way-modules)) | reads mailboxes and campaigns; reads the mails in `mail-work/smtp`, writes them only to lock them, and reports on them |
| `mail-imap-proposal:depositor` | the depositing drone only (way module `mail-imap-proposal`) | reads mailboxes; reads and writes the deposits in `mail-work/imap-proposal` and reports on them; reads no mails |
| `mail:archiver` | the archiving worker only | reads mails, attachments and archive PDFs in `mail` and `mail-private`; locks (writes) the archive orders (`mail:ArchiveOrder`) and the open archive PDFs of mails frozen before, and reports on them; reads their failures (`mail:ArchiveOrderFailure`, `mail:ArchivePdfFailure`) |
| `mail:tnefReader` | the TNEF worker only | reads mails and attachments in `mail` and `mail-private`; locks (writes) the orders to unpack TNEF attachments (`mail:TnefOrder`) and reports on them; reads their failures (`mail:TnefOrderFailure`) |
| `mail:cutter` | the cutting drone only | reads mails and attachments in `mail` and `mail-private`; locks (writes) the uncut mails (`mail:CutRecord`) and the re-checks (`mail:RecheckOrder`, `mail:Recheck`) and reports on them; reads the failures of the cuts and re-checks (`mail:CutRecordFailure`, `mail:RecheckOrderFailure`, `mail:RecheckFailure`) |

Assign the drone and worker profiles (the last six) **without a room**: each of their rights then
acts at the room it names (reading in `mail` and `mail-private`, writing the program's order types
there, or in its work room for the sending and depositing drones). A program reports only on work
it may lock (its order types, or for the depositing drone the marker type `mail:Report` in its work
room); a drafter or sender cannot report in its place. Failed attempts the programs report to the
kernel (see Failures).

A mailing module whose carrier changes or deletes unsent campaign mails holds `create` on the
marker `mail:CampaignWrite` at the rooms of those mails (its own profile names it); without it
such a mail is written only by the module.

`keeper` belongs to the module's carrier `system`, `ownerGrant` to its carrier `owner`; do not
assign them. `owner` only seats a person on the seat `owner` of the room of their own mailbox,
below `mail-private`, in `createOwnMailbox`, which only a person starts (not an agent or drone).
For that it reads accounts and groups (`base:Carrier`, no attributes) at the root room: the kernel
seats no one the seating identity cannot read.
The profiles `seatReader`, `seatDrafter`, `seatSender` and `seatOwner` are the profiles of the
seats (below); they carry no room, and the kernel assigns them through the seats.

## Seats

The room of every mailbox is of the room kind `mail:mailbox` (a folder as well, which shows only
the mails). It has four seats, named after roles; holding a seat gives its profile at the
mailbox's room and below:

| Seat | Profile | Holders | Seated by |
|---|---|---|---|
| `informed` (Informed / Informierte) | `seatReader` (as `mail:reader`) | accounts and groups | whoever may grant memberships at the room and holds the seat's rights there (the tenant administrator); `createMailbox {readers}` in the caller's name; the phase `seats` of `prepareStock` |
| `handler` (Handlers / Bearbeiter) | `seatDrafter` (as `mail:drafter`, with the same block on moving protected mails) | accounts and groups | as `informed` |
| `responsible` (Responsible / Verantwortliche) | `seatSender` (as `mail:sender`) | accounts and groups | as `informed` |
| `owner` (Owner / Inhaber) | `seatOwner` (as `mail:importer`) | one account | `createOwnMailbox`, for the person whose own mailbox it is; the phase `seats` of `prepareStock` for own mailboxes of earlier versions |

A mailbox's `readers` are derived from the four seats by the kernel; nobody writes them. Seat
someone with

```sh
curl -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
     -d '{"holder": "<account or group id>"}' \
     $SERVER/v1/rooms/<mailbox room id>/seats/informed/holders
```

and take them off with `DELETE /v1/rooms/<mailbox room id>/seats/informed/holders/<id>` (every
holder may leave a seat on their own). `GET /v1/rooms/<mailbox room id>/seats` lists the seats and
their holders. Seating needs `grant` on group memberships at the room and the seat's rights there
(the kernel refuses beyond them, `grant.beyond_own`). Agents a person invited hold no seats.

**Drafters on a seat.** The kernel runs no hooks on placing and removing yet, so `seatDrafter`
blocks moving a mail placed for sending, sent, failed or received, as `drafter` does, and
`seatSender` includes that block. Plain drafts stay movable. This is interim, until the kernel
runs hooks on place and remove.

The profiles `mail:reader`, `mail:drafter` and `mail:sender` assigned at a mailbox's room keep
working; seats are the way for new readers. The phase `seats` of `prepareStock` moves such
assignments onto the seats `informed`, `handler` and `responsible` (see the operator guide).
Run it as the tenant administrator: a caller who may not grant at a mailbox's room gets that room
counted in `unchecked`, which means not done.

**`mail-private`.** The mailboxes of mailbox connections, and their mails, lie in `mail-private`
as well as in the mailbox's own room below the connection's room. No profile of a person names
`mail-private`, so `reader`, `importer`, `drafter` or `sender` assigned without a room (acting at
`mail`) does
not reach them; only drone and worker profiles do. Such a mailbox has no readers: who reaches it
follows from the rights at the connection's room, which its room lies below. To give a person a
connection mailbox, seat them at the mailbox's room (or assign `mail:reader` or `mail:importer`
there).

Points to watch:

- **Whoever publishes a letterhead's editions** (`tpl:author` at the room of the series) decides
  what every mail framed by that letterhead shows: give it with care.
- **Drone and worker profiles** carry plain write rights on the objects in their work rooms; give
  them only to their programs.
- **Moving mailboxes.** Do not grant `place` or `remove` on `mail:Mailbox` in profiles of your own:
  whoever can move mailboxes may get one past the room check. No type of another module should
  bring `mail:Mailbox` along.
- **Moving mails.** A mail moved out of its mailbox room is no longer read by the mailbox's
  readers.

## Who may send

| Action | Needs |
|---|---|
| Write a draft (`draft`, `forward`) | read the mailbox, and the rights of `importer` |
| Send a draft (`send`) | write the draft (`drafter`) and send from the mailbox (`sender` at its room or above); the mailbox needs `smtpServer` |
| Take a queued mail back (`cancelSend`) | write the mail and send from its mailbox (`sender`) |
| Put a draft into the drafts folder | write the draft: `depositPreview`, `confirmDeposit`, `deposit`; a person's or an agent's account may confirm, since a deposited draft sends nothing |
| Queue a mailing (`sendRendered`) | read the mailbox and create mails in its room (`importer`); with a campaign, be the approved mailing's dispatcher, and the mailing must be one of this mailbox (the mailing's approval decides who sends; else `mail.campaign_not_released`); without one, send from the mailbox (`sender`) |
| Stop a campaign (`cancelCampaign`) | create mails in the room of the mailbox, and be the mailing's dispatcher, or the mailing (or its campaign) is cancelled and the caller sends from the mailbox (`sender`) |
| Pause, resume or delete a campaign (`pauseCampaign`, `resumeCampaign`, `deleteCampaign`) | create mails in the room of the mailbox, and be the mailing's dispatcher or send from the mailbox (`sender`) |
| Build a message only (`compose`) | read the mailbox (`mailboxUser`) |

The module itself sends nothing: a mail goes out only when the sending drone takes it.

## Setting up a mailbox

From module 0.25 the page **Mailboxes** (Administration › Mail) does this in the browser: "New
mailbox" calls `createMailbox`, and at a mailbox its switches, "Link to its room" and the seats of
its room are at hand. **Mail stock** runs the stock operations until they are through, and
**Letterheads** shows the letterheads of earlier versions. People who may make an own mailbox find
**My mailbox** in the person menu. Through the API, create it with the operation, not with a plain
create, so that it gets its room:

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/createMailbox -d '{
    "name": "Accounting inbox", "server": "imap.example.org", "account": "accounting@example.org",
    "credentialRef": "accounting-imap", "readers": ["<group id>"],
    "smtpServer": "smtp.example.org:465", "smtpSecurity": "tls", "appendSent": true }'
# {"mailbox": "<id>", "room": "<id>", "seated": ["<group id>"],
#  "readers": {"seat": "informed", "kind": "mail:mailbox", "room": "<id>", "notSeated": [], "hint": "..."}}
```

- The caller needs `mailboxAdmin`. A mailbox with the same `server` and `account` is refused
  (`mail.mailbox_exists`). A `parent` outside `mail` is refused (`mail.bad_parent`).
- `readers` are accounts or groups, seated on the seat `informed` of the new room in the caller's
  name: only when the caller may grant memberships at the room and read the new mailbox. Names that
  could not be seated (no such account or group, a seat group, an agent account other than a drone's, which may be an agent a person invited, a deactivated account, or a caller who may not grant there)
  come back in `readers.notSeated` and are stored nowhere; seat them later as shown under Seats.
  The kernel still checks that the caller holds the seat's rights and may refuse the whole call
  (`grant.beyond_own`).
- Sending and depositing fields, `sendRate` and `sendWindow` are listed in the
  [operator guide](../operator/README.md#mailbox-fields).
- A mailbox without a room (made before module 0.7) gets one automatically: the first phase of
  `prepareStock` (`mailboxRooms`) links or creates rooms for them. `linkMailboxRoom {id}` remains
  for a single
  mailbox.
- When `linkMailboxRoom` links a mailbox to another room, its mails follow it: the module notes
  the rooms the mailbox lay in (`movedFrom`), and each mail still in one of them moves into the new
  room with its attachments, parts and images, its sources, delivery events and re-check; mails
  placed elsewhere on purpose stay. Call it again with the `next` of its
  answer until the answer has no `more`. `mails.left` names mails that stay (`type_outside_module_room`: a
  type of another module at the mail keeps the module from moving it outside `mail`;
  `not_removable`: the module may not take the mail out of a room it lies in, for example because
  of a block or a lock), and
  `mails.skippedCount` what `dms` passed over. If a `next` got lost, call `linkMailboxRoom {id}`
  again: while `movedFrom` is set, the pass aligns every mail of the mailbox again. Mails earlier
  versions left behind are moved by `prepareStock` (phase `rooms`; mailboxes with `movedFrom` in the phase `movedMailboxes`, as `linkMailboxRoom` does): there a room counts as one the
  mailbox lay in when the module made it and no mailbox points to it now.
- A mailbox reached through a mailbox connection is created with `createConnectionMailbox` by an
  account that may read the connection and create a mailbox in the connection's room (its owner or
  its drone). The mailbox lies in `mail-private` and in its own room below the connection's room.
  Nobody is seated: seat whoever should read it at its room (see Seats).

## Letterheads

A letterhead is a template series of the module `tpl` (`tpl:Template`) of `kind` `letterhead`
(`tpl` 0.5.0-alpha.3 or later), kept in the room `tpl` or a room below it (those brought over from
earlier versions lie in `letterheads` below `tpl`). Each published edition
holds the HTML frame with `{{ content }}` where the text goes as its file; its asset
`letterhead.txt` is the optional text frame, and its other assets are the images, stylesheets and
fonts, named as the frame uses them (no SVG; nothing loaded from the web). To make one: create the
series of kind `letterhead` and its draft with `tpl` (`tpl:author`) and publish the draft
(`tpl:publish`); no right of this module is needed. Series of kind `other` made before carry the
mark `mail:LetterheadSeries` and stay letterheads; without the mark a series of kind `other` is
none. A draft links one through `letterheadSeries` (only a letterhead
series with a published edition that the writer reads); a sent mail keeps the edition it was built
in (`letterheadEdition`). Retire a series (`tpl:retire`) to stop new drafts from using it: drafts
already linked to it are still built in it. The mark is not taken off (nobody holds that right);
deleting a marked series needs `delete@tpl:Template` on it (the kernel lets a right on one type of
an object delete the whole object; the module asks for this one, so a right on the mark alone
never deletes a series). A series a draft, or a mail not frozen yet, is built in cannot be deleted
(`object.referenced`, see Deleting and references): retire it instead.

Points to watch:

- Whoever drafts or sends with a letterhead needs `tpl:user` at the room of the series (by default
  `letterheads` below `tpl`); `mail:drafter`, `mail:sender` and `mail:mailboxUser` hold no right
  in `tpl`. Without it `send` fails with `mail.bad_letterhead` naming the missing right.
- A failed mail sent again is built in the edition it was first built in, not in a newer one. To
  send it in the newer edition, make a new draft.

Letterheads of earlier versions (`mail:Letterhead`, `mail:LetterheadFile`) are brought over by
`prepareStock` (phases `letterheads` and `letterheadDrafts`); see the operator guide.

## Deleting and references

**Filing into a `dms` archive.** An attachment or nested mail is already a part of its mail, and an
object has at most one whole (kernel 0.13.0-beta.6). To file a mail or an attachment into an
archive of `dms`, point to it with a reference (such as `concerns`) or file a clone, not
`container`.

From kernel 0.13.0-beta.1 a delete keeps the object's links, and a live reference protects its
target: an order that deletes something a live object still points at is refused at its end
(409 `object.referenced`, naming up to 100 such references in `params.blockers`). Frozen and
deleted objects do not count. What this means for mail:

- **The module releases its own references.** When a mail, an attachment, a campaign or a
  letterhead of an earlier version is deleted, the module's own objects that point at it let go
  of it in the same order (hook `releaseReferences`): the sources of a mail, its re-check, an
  archive task of earlier versions and an archive PDF or delivery event not frozen yet are
  deleted with it; a mail that replaces it, the cancelled or withdrawn mails of a campaign, the
  mails framed in a deleted letterhead of earlier versions and the parts unpacked from a deleted
  TNEF attachment let go of it. `deleteCampaign` unlinks the mails still pointing at the
  campaign itself before it deletes it (50 per call; `more: true`: call again).
- **References of other modules are released first.** A task that concerns a mail
  (`tasks:Task.concerns`), a binder that holds it (`dms:Binder.items`) and a document marked as
  its duplicate (`dms:Document.duplicateOf`) keep a mail or attachment from being deleted; release
  those references (unlink them or end the referencing object in its module), then delete.
  `GET /v1/objects/{id}/blockers` lists what stands in the way. `concerns` of a document
  (`dms:Document.concerns`) is a weak reference from `dms` 0.7.0-alpha.20 and keeps nothing: when
  its target is deleted, a mail or attachment not frozen yet loses that link (a frozen one keeps
  showing it).
- **What stays protected:** a mailbox while live mails point to it (finish, send or delete them,
  or retire the mailbox instead); the room of a mailbox while the mailbox points to it (the room of
  a deleted mailbox goes with it, and the kernel ends its seats; it stays, with its seats and their
  holders, when another group, assignment or membership lies there, such as a direct assignment
  of `mail:reader` from before the seats, when it lies outside `mail` and `mail-private`, or when
  the kernel finds something else in the way: the last phase `leftRooms` of `prepareStock` lists it with the
  reason, and whoever may grant there ends those and deletes it; the delete of the mailbox goes
  through either way); a
  letterhead series while a draft or a mail not frozen yet is built in it (`letterheadSeries`,
  `letterheadEdition`): it becomes deletable once no draft points at it any more (send, delete or
  re-frame the drafts), and is usually retired instead.
- **Readers do not hold an account or group.** `readers` of a mailbox is a weak reference, derived
  from the seats from 0.22: an account or group named there can be deleted; its seats end with it
  and the kernel derives the field anew. The rights of the deleted account end with it as before. Ending the link writes the mailbox: while a run holds it (a lock, an open
  transaction), deleting the account fails for the moment with `lock.held` or `order.retry`;
  repeat it. A mailbox left without readers stays as it is, with its room and mails; name new
  readers if it needs some (seat them). A person's own mailbox whose account was deleted is not handed to
  anyone (a person who calls `createOwnMailbox` for the same address gets a new mailbox): it
  stays with its room and mails. Its room lies below `mail-private`, which the profiles of people
  assigned without a room do not reach; to clean it up, the tenant administrator assigns
  `mail:drafter` and `mail:mailboxAdmin` at the mailbox's room. The drafter deletes the live mails
  first (drafts, failed or withdrawn ones; a sent mail waits for its bounces and freezes by
  itself), since a live mail keeps its mailbox from being deleted; frozen mails stay and do not
  hold the mailbox. Then the mailbox administrator deletes the mailbox. To keep the mailbox
  instead, seat readers at its room (see Seats).
- **Runs over many objects** do not fail on one of them: `freezeStock` keeps a deposit preview
  another module points at (it freezes with its mail, `deposits.referenced`), and the upgrade of
  the stock leaves such an archive task for a later run (`referenced`). When the kernel cannot
  tell what points at an object (a lock another holds, for example), that mail or task is passed
  over as a failure (`cannotFreeze`, `failed`, named in `firstFailure`) and taken up by a later
  run; a dry run of `freezeStock` asks the same and answers as the run would.
- **A restarted cut** (`failCut` of the cutting drone) deletes the parts stored so far. While a
  task or another object of another module points at one of them, the restart fails and the mail
  waits as it was: it is refused beforehand with `mail.cut_blocked`, naming the kind of a
  reference the module can see and saying `hidden` for one it cannot (a task, or a person's own setting: `hiddenSettings`). The
  records `dms` keeps of a document do not count (from `dms` 0.7.0-alpha.20 they are weak
  references, which end with the document). Release the reference (end or unlink it in its
  module), then let the drone report the restart again.
- **`deleteCampaign` with many mails:** while it answers `more: true` call it again; where a call
  stopped is kept at the campaign, and the probe counts from there. It deletes the campaign only
  once no mail points at it.
- **Who may delete:** the kernel lets a right to delete one type of an object delete the whole
  object, and `dms` asks for a right on a type of the document's own module (for mails and
  attachments the types of this module, or `dms:Document`). The module's hooks still keep
  received, sent and held mails from being deleted by anyone but the module.

## Bounces from delivery status notifications

When a mail server sends back a delivery status notification (a `multipart/report` of type
`delivery-status`) and it is imported into the mailbox a mail was sent from, the module records
the bounce at that mail: in its send log while it is open, as a delivery event once it is frozen.
The report is matched by the `Message-ID` of the returned message and only counts for recipients
the mail was sent to and only when it arrives in the same mailbox the mail was sent from;
delayed and delivered notices are no bounce, and a recipient already bounced (from a report or
reported otherwise) is not recorded twice. Like every such report, a forged one from outside
can record bounces for a mail whose `Message-ID` and recipients it knows: the module takes the
report as mail servers send it and does not check where it came from. The bounces are written
as the module, so an importer that may not read the sent mail (a fetching drone) records them all
the same; it only does not see the `dsn` answer. The report itself stays an
ordinary mail in the mailbox; one that matches nothing is only imported. The answer of the import
says what was matched and recorded (`dsn`) to a caller who may read the matched mail. A report
stored uncut (too large for the module to read) and an import into a room instead of a mailbox
are not evaluated; report such bounces with `recordDeliveryEvent`.

## Cloning mails

From kernel 0.13.0-beta.1 an object can be cloned. Only an ordinary draft of mail is cloned (with
its attachments, as a new draft); a received, sent, queued, failed or held mail, a mail of a
campaign, a finished original and a frozen mail are refused with `mail.not_clonable`, naming the
reason (also a draft with a deposit preview: `deposit`). A clone that gives its own value for
an attribute only the module writes (`sendStatus`, `campaign`, …) is refused with
`mail.module_only`. A clone never takes over a send log, that a mail was received, its campaign,
the letterhead edition it was built in, or the mail it replaces (the module marks them so). Nor
does it take over the Message-ID, the date or the send and queue state of the original: the clone
is a new message and gets its own Message-ID when it is built and sent. The clone lies in the room
of its mailbox, with its attachments, and counts as received and dated at the time of the clone. A
draft whose sending was withdrawn is not cloned either: it keeps its send log. Archive copies,
delivery events, deposits, re-checks, archive tasks, sources and campaigns are never cloned. A clone
of a channel that
is a mailbox is a plain channel: the mailbox stays with the original; make a new one with
`createMailbox`. Likewise a clone of a template series marked as a letterhead
(`mail:LetterheadSeries`) is a plain series without the mark; a series of kind `letterhead` is a
letterhead all the same, one of kind `other` needs the mark put on again. To send
something again, write a new draft or a reply.

## Failures

The work on a mail is an order the kernel counts: sending (`mail:SendOrder`, 5 attempts), and
unpacking TNEF, archiving, cutting and re-checking (`mail:TnefOrder`, `mail:ArchiveOrder`,
`mail:CutRecord`, `mail:RecheckOrder`, `mail:Recheck`, an open `mail:ArchivePdf`; 3 attempts each).
The programs report failed attempts to the kernel, which lets the order wait between attempts and,
after the last, attaches a failure. Failures stand in the kernel's failure list of the tenant
administrators; resolve them there, not in the module:

- Let the kernel offer the order again once the cause is fixed (for example a worker that was
  down, a server that refused).
- Discard the failure to give the work up: the order is detached and the mail freezes as it is.
  A discarded TNEF, cut or re-check failure marks the mail `incomplete` in `mail:Imported`
  (`incompleteReason`) and goes on to its archive PDF; a discarded archive failure sets `archive`
  of the mail to `false`, so it freezes without an archive PDF. A discarded send failure ends the
  order with the outcome `failed`.

While a failure hangs, the mail stays open and is not frozen. The filter `sendFailing` lists the
orders to send whose failure hangs.

## Freezing

Received and sent mails are records: once frozen, nobody, the tenant administrator included, can
change or delete them, their attachments or nested mails; only derived texts are still written.
Mails freeze last, once their work is done: the schedule `freezeReady` (every 10 minutes) freezes
a received mail when its unpacking, cut, re-check and archive PDF are done (or their failures
discarded), and a sent mail when it has waited for bounces (`bounceWait` of its mailbox, 1 to 365
days, default 30; set it on the mailbox, profile `mailboxAdmin`) and its archive PDF is made.
Whether a mail gets an archive PDF and a copy in the sent folder is decided by its flags `archive`
and `sentCopy`; a missing flag means yes, but no for a mail stored finished (`prerendered`) or of
a mailing, the same rule for both.
Until then a received or sent mail is protected: only its folder and flags, and the types other
modules attach to it (or to its attachments), can be changed, and it cannot be deleted. Drafts
and mails whose sending failed never freeze; received mails freeze in every folder (`Trash` and
`Drafts` too). Mails frozen by earlier versions stay frozen.

## After an upgrade to module 0.18

- Call `upgradeStock` again, with `flagsAfter: flags.next` while `flags.next` is set: open mails
  stored finished (`prerendered`) get the flags `archive` and `sentCopy` they miss as `false`, so
  they keep getting no archive PDF and no copy in the sent folder; a flag already set stays. A
  mail stored finished (`compose` with `original`) is sent unchanged as before; `sendRendered` is
  deprecated, use `compose` with `original`.

## After an upgrade to module 0.16

- Call `upgradeStock` until `inbox.more` is false and `next` is `null`, and while `busy` is
  true, call again later (the schedule
  `convertStock` does part of it every 10 minutes): archive tasks become archive work of their
  mails and are deleted, mails waiting for TNEF get orders, open received mails get
  `mail:Imported` (only `upgradeStock` does that). Since 0.16.2 uncut mails an earlier version
  gave up are reported to the kernel's failure list (`inbox.cutFailures`): retry them there;
  `inbox.failedCuts` counts those whose report was refused, which `retryCut` opens again. Ask the
  operator to stop and update the archiving
  worker, the TNEF worker and the cutting drone first.
- `retryArchive` and `failTnef` are gone: a stuck archive PDF or TNEF attachment is a failure in
  the kernel's failure list (see Failures). Assign the cutting drone `mail:cutter` without a room.
- Sent mails now wait `bounceWait` days (default 30) before they freeze.

## After an upgrade from module 0.12

Earlier versions; parts of it changed again in module 0.16 (see above).


Module 0.13 (kernel 0.12) replaces the profiles with conditions:

- `mailboxReader` is gone: give the readers of each mailbox `mail:reader` at the mailbox's room.
  The module records `readers` but does not assign profiles itself.
- `mail:dispatcher` and `mail:depositor` are gone: the drones get `mail-smtp:dispatcher` and
  `mail-imap-proposal:depositor` from their way modules (`mail-smtp`, a signed asset of
  each release from 0.22.1, is installed and activated by the operator before
  `mail-smtp:dispatcher` can be assigned, see [Way modules](../operator/README.md#way-modules)); `archiver` and
  `tnefReader` keep their
  names with new rights. Assign all of them without a room.
- Call `prepareStock` until `next` is `null`, before `freezeStock`. It brings what earlier versions
  stored into the rooms, phase by phase: open received mails under a localized or prefixed drafts
  or trash folder (`Entwürfe`, `INBOX.Drafts`, `Papierkorb`, …) get `Drafts` or `Trash` (they
  freeze like every folder); mailboxes without a room get one (phase `mailboxRooms`), mailboxes the
  depositing drone reaches go into its work room, mails into the room of their mailbox (those of
  connection mailboxes into `mail-private` as well), mails and attachments with work into the work
  rooms, and deposits to their way and work room. It handles at most `limit` objects per call
  (default 50, at most 200; at most 50 mails when it moves mails) and answers
  `{phase, done, skipped, next}`; call it again with `after` set to `next`. It touches only objects
  of mailboxes you may write (the tenant administrator may write all) and never readers. Running it
  again changes nothing.
- A mailbox administrator who reads only some mailboxes may run `prepareStock`, `freezeStock` and
  `upgradeStock` as well: their answers name no mailbox, mail, room or document you cannot read. A
  cursor that would name one comes sealed (`"next": "s1.…"`); pass it back unchanged, to the same
  operation and parameter. A cursor naming a mailbox or mail you cannot read is refused
  (`mail.bad_params`): a run begun with an earlier version that stops on that starts again without
  `after` (running it again changes nothing). The counts still cover the whole stock. The key of
  the sealed cursors (`mail:CursorKey`, in the room `mail`) is made when the module is set up;
  leave it: deleting it makes running cursors useless, and a backup or clone of the tenant takes it
  along.

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/prepareStock -d '{"limit": 200}'
# {"phase": "folders", "done": 3, "skipped": 0, "next": "mailboxRooms:"}
```

A mail placed for sending is fixed as a whole for everyone but the module, and keeps its mailbox;
take it back with `withdrawSending {id}` (or `cancelSend {id}`).

**Freezing the stock.** Module 0.13 to 0.15 froze received mails at import and sent mails when the
drone reported them sent; since 0.16 they freeze last (see Freezing). To freeze the mails stored
before that are ready, call `freezeStock` after `prepareStock` is through, or let `freezeReady`
do it: count first, then call it until `next` is `null`. `count: true` counts a whole stock fast
(200 mails per call by default, at most 500; per set of rooms, which names the mailbox's room;
without deposits); `dryRun: true` does each mail as a run would, without writing; mails with work
left count in `waiting`. It freezes the mails of every mailbox you may write, also as
`mail:mailboxAdmin` assigned at a mailbox's room, which reads no mails: the module freezes as its
carrier (also clearing up their deposits), and the answer names only mails you can read
(`firstFailure.mail` is `null` otherwise).
Mails of mailboxes you may not write count in `skippedFor.notWritable`.

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/freezeStock -d '{"limit": 100, "dryRun": true}'
# {"frozen": 87, "waiting": 2, "open": 11, "skipped": 0, "skippedFor": {"notWritable": 0, "cannotFreeze": 0}, "deposits": {"deleted": 1, "failed": 0, "referenced": 0}, "next": "<id>", "dryRun": true}
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/freezeStock -d '{"count": true}'
# {"frozen": 190, "open": 10, "skipped": 0, "skippedFor": {...}, "byRoom": {"<room>": {"frozen": 190, "open": 10, "skipped": 0}}, "next": "<id>", "dryRun": true, "count": true}
```

It deletes deposit previews of those mails and marks queued deposits `failed`. When a call runs
into the kernel's time limit, call it again with the same `after` and a smaller `limit`. A mailbox
with live mails cannot be deleted (frozen ones do not count from kernel 0.13.0-beta.1).

`freezeStock` cannot be undone: a frozen mail is never unfrozen. Note before running it: mails in
`Junk` freeze too and can then no longer be deleted (spam handling is planned); from kernel
0.13.0-beta.1 a frozen mail's references (`concerns`, `duplicateOf`) no longer keep their targets
from being deleted (the frozen mail shows them as they were), and `concerns` of a frozen mail can no
longer be changed (tasks, projects and binders that
should relate to a mail later must hold the reference on their side; binders of `dms` 0.5 hold
their documents at the binder and take frozen mails); a sent mail still linked to its
letterhead loses that link, so the letterhead stays deletable; `skipped` counts mails of mailboxes
you may not write (another administrator who may write
them must run it as well) and mails in rooms where the module may not freeze
(`skippedFor` says which).

A mail whose work failed for good stays open until its failure is resolved in the kernel's
failure list (see Failures). Under earlier versions a mail waiting for TNEF could only be released
with `failTnef` by the TNEF worker's account; that operation is removed.

## Planned

Not built yet: spam handling; showing in the views whether a mail is frozen. See
[architecture.md](../architecture.md#planned).
