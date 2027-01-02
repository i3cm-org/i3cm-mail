# i3cm-mail

**i3cm brings agentic work to systems of record.** AI agents are fast, flexible and productive. Business software has to be traceable, true to its data and reliable. i3cm joins the two. Every change is a transaction and creates a new version, nothing is overwritten, and every state can be traced and restored. That makes it safe to let agents work directly on the data a business depends on. The same base scales from one person's knowledge store to replacing an ERP.

**Agents work the way they already do.** Today's agents are at home with Unix tools and file systems: `ls`, `cat`, `grep`, `find`, editors and pipes. i3cm meets them there instead of inventing a protocol of their own. The data appears as a file system, and Unix tools read and write it, with the same rights and the same versioning as the API. Agents need no adapter and no training on a new interface, so they work at full speed; our current tests confirm this.

**From notes to an application — if you want one.** Agents like to work in plain Markdown files: notes, decisions, task lists. In i3cm such a working folder is data from the first line — every file is an object with a type and a history — and it can stay that way: flexible, changed by agents and people as the work requires. When a way of working has proven itself, it can be turned into an application with rights, checks and a user interface, while the files remain the same objects. An existing wiki is brought in with one tool, and a mere pile of documents is first turned into such a wiki the way agents already do well.

**Quickstart.** One command starts i3cm on your machine: `podman run --rm -it -v $XDG_RUNTIME_DIR/podman/podman.sock:/run/podman.sock ghcr.io/i3cm-org/i3cm-start:<version> up single`. Details, Docker, macOS and Windows, and the start prompts for agents are in [i3cm-start](https://github.com/i3cm-org/i3cm-start) ([start prompts](https://github.com/i3cm-org/i3cm-start/tree/main/prompts)).

**Under heavy development.** i3cm is young and moves fast. Interfaces, data formats and module contracts are not stable yet, and by design they will change until 1.0. Pin exact versions and expect breaking changes.

**Built with agentic software engineering.** Agents write most of the code, tests and documentation. People set the direction, make the decisions and are responsible for the result. Agents built on other models than the one that wrote a change review it, and every design decision is recorded.

**Free as a base, open for business.** We believe that base software like this should be free: it opens up many possibilities and leaves users in control of their own systems. That is why i3cm is open source under Apache-2.0. We invite everyone to contribute general-purpose modules as open source too, and we also want specialised software on top of i3cm to be offered under commercial licenses. Apache-2.0 allows both, and its explicit patent grant protects everyone who uses or contributes to i3cm.

**Contributions welcome.** Ideas, questions, bug reports and code are all welcome. Topics where help is especially wanted are collected in the [Discussions](https://github.com/i3cm-org/i3cm-base/discussions). The [documentation](https://github.com/i3cm-org/i3cm-base/tree/main/docs) explains the concepts.

**This repository** is the `mail` module of [i3cm](https://github.com/i3cm-org/i3cm-base). Modules bring the business functions, such as tasks, documents and mail. The kernel provides objects, versions, rights and the interfaces for people and agents.

Mail module for [i3cm](https://github.com/i3cm-org/i3cm-base), namespace `mail:`.

It stores e-mails as documents of the `dms` module: the original message as `.eml`, the header
data as attributes, and three texts (`txt` and `html` verbatim, `md` as the best Markdown); `dms`
cuts the searchable text `mdplain` from `md` itself. Every attachment, inline images included, is a document of its own, so it
is searchable and can be attached to other objects. A mail forwarded as an attachment becomes a mail
of its own. Each mailbox has a room of its own; views file mails by day, recipient, folder and with
their attachments, and show the mails of a day, a folder or a recipient as a table or list.

Received mails enter through the operation `mail:import`, called by an importer, the tools or the
API. Mails to send are written as drafts and queued (`mail:draft`, `mail:send`); a sending drone (a
separate program that holds the SMTP credentials and talks to the mail server) takes them from the
queue and reports back. Received and sent mails are frozen: they can no longer be changed or
deleted. An archiving worker (also a separate program) makes a PDF/A copy of each frozen mail,
which the module stores beside the mail. The module does not fetch or send mail itself.

From 0.24 it needs kernel 0.13.0-beta.7 (`minKernel`, with the features `room-kind-later`,
`object-protected-by` and `hook-report`: only an object's own placements lift a protection, the
module answers with the object's `protectedBy`, gives rooms their kind in `prepareStock` and
reports what its lifecycle hook passed over). From 0.23 it needed kernel 0.13.0-beta.6 (with the
feature `host-room-protection`: a write refused under a room protected against writing answers
the kernel's `room.protected`).
From 0.22 it needed kernel 0.13.0-beta.5 with room kinds and seats (the kernel
features `room-kinds`, `seats` and `query-room`, besides `module-transactions`, `failures` and
`weak-references`): the room of every mailbox is of the room kind `mail:mailbox`, with the seats `informed`,
`handler`, `responsible` and `owner`, and a mailbox's `readers` are derived from them. From 0.21 it
needs kernel 0.13.0-beta.3 (`minKernel`; from 0.19 0.13.0-beta.2, from 0.18
0.13.0-beta.1, from 0.16.2
0.13.0-alpha.2): the component is built against WIT `i3cm:module@0.13.0`.
Runs over many mails (the schedules `freezeReady` and `convertStock`, `freezeStock`, `upgradeStock`)
write each mail in a transaction of its own, so a mail the kernel refuses is passed over without
stopping the others. From 0.13 it needs `dms` 0.6.0 or later (inbound channels: `dms:Channel`, `dms:adoptChannel`, `dms:mayIngest`), from 0.16.2 `dms` 0.7.0-alpha.9 or later (`formerRooms` of a channel; on kernel 0.13.0-alpha.2 and later `dms:adoptChannel` needs 0.7.0-alpha.9), from 0.18 `dms` 0.7.0-alpha.15 or later (its delete guard), from 0.19.1 `dms` 0.7.0-alpha.20 or later (its records of a document are weak references), from 0.20 `dms` 0.7.0-alpha.22 or later (the mails follow their mailbox into another room through `dms:alignRooms`), and it is mandatory: active in every tenant. Rights act at rooms and
profiles carry no conditions (see Rooms and Profiles). The module checks every link of a mailbox to
a room itself (see Mailboxes); this is a rule of the module and stays in force on kernels that
check room links as well.

From 0.17 letterheads are template series of the module `tpl`, which it requires: from 0.18 a
series of kind `letterhead` (`tpl` 0.5.0-alpha.3 or later; series of kind `other` marked
`mail:LetterheadSeries` before stay letterheads), whose published editions hold the frame and
whose assets are the images (see Letterheads).

From 0.9 a draft can be put into the drafts folder of its mailbox instead of being sent: an
account that may write the draft (from 0.11 a person or an agent) confirms exactly what will lie
there, and a depositing drone appends it over IMAP (see Deposit).

From 0.12 every message the module writes is built by the `compose` feature of `i3cm-text`: the
Markdown text becomes a text and an HTML part, optionally framed by a letterhead
(`mail:Letterhead` up to 0.16; from 0.17 a template series of `tpl`, see Letterheads). `sendRendered` queues mails rendered elsewhere (a mailing) for the sending
drone, and a mailbox names how many mails per minute it sends (`sendRate`).

**Upgrading to 0.23:** install kernel 0.13.0-beta.6 or later first. Depositing with a mailbox's
IMAP password then needs the new switch `depositWithPassword`, and `imap-oauth` mailboxes are no
longer deposited in: stop the depositing drone before the upgrade, set the switches, run
`prepareStock`, then start the drone again; otherwise queued deposits of password mailboxes may
end `failed` (see the operator guide, Upgrading to module 0.23).

**Upgrading to 0.22:** install kernel 0.13.0-beta.5 or later first (it has the features
`room-kinds`, `seats` and `query-room`). The
upgrade gives the rooms of existing mailboxes the room kind; it seats nobody and ends no
assignment. Save the `readers` of the mailboxes before (the kernel derives them from the seats from
now on), and seat the owners of own mailboxes on `owner` (see the operator guide, Upgrading to
module 0.22).

**Upgrading to 0.21:** install kernel 0.13.0-beta.3 or later first; nothing else is to be done.

**Upgrading to 0.19:** install kernel 0.13.0-beta.2 or later first; nothing else is to be done.
`readers` of a mailbox is now a weak reference: an account or group named there can be deleted,
and the kernel ends the link (see the tenant administration guide, Deleting and references).

**Upgrading to 0.12:**
- The `md` text of a draft is now rendered as Markdown into a text and an HTML part: raw HTML in it
  is escaped, not passed on, and the text part is derived from the Markdown (escapes no longer
  show as backslashes).
- A draft without letterhead whose text has a relative or `cid:` image fails to send with
  `mail.compose_failed`; images there must be absolute `http(s)` URLs, or come with a letterhead.
- An empty draft with attachments has no body part, only the attachments.
- Letterheads cannot use SVG images (embedded images are PNG, JPEG, GIF or WebP), also not as
  inline `data:` URLs; images in a draft without letterhead stay links as before. An SVG image
  part of a `sendRendered` item refuses that item (`mail.bad_params`).
- `mail.too_many_parts` is now answered with status 400 (a limit), not 422.
- The `eml` of `reply` is now a complete message with `From`, `Date` and `Message-ID`.
- `In-Reply-To` and `References` ids without `@` are left out of new messages.
- The bytes of a deposited draft differ from 0.11, so fingerprints of earlier previews no longer
  match: ask for a new preview.
- A forwarded mail goes as `<subject>.eml`: a `message/rfc822` part in 7bit when the original is
  ASCII with short lines, else `application/octet-stream` in base64 (so do attached `.eml` files).
- The content ids of embedded images are unique per mail (`img1.<seed>@<domain>`), no longer
  `img1`, `img2`, ….
- (Up to 0.16, letterheads of this module.) Deleting a letterhead unlinks the drafts that use it;
  they are then built without a frame. A failed mail whose letterhead was deleted is not sent
  again without it (`mail.bad_letterhead`): link another letterhead or clear `letterheadName`. A
  later change of a letterhead does not invalidate a deposit preview made before (the frozen
  message stays as previewed).
- (Up to 0.16.) Whoever holds `letterheadEditor` controls the content of every mail built with
  that editor's letterheads: give it with care. From 0.17 that is whoever may publish editions of
  a letterhead series in `tpl` (see Letterheads).

**Upgrading to 0.13 (kernel 0.12):**
- The module is mandatory and declares the rooms `mail`, `mail-private`, `mail-work` and below it
  `mail-work/smtp`, `mail-work/imap-proposal`, `mail-work/tnef` and `mail-work/archive` (see Rooms). The upgrade runs
  `setup`, which does no work over the stock; `prepareStock` gives mailboxes without a room one.
- Profiles have no conditions. `mailboxReader` is gone: the tenant administrator assigns
  `mail:reader` at a mailbox's room to its readers; `readers` is a record only. `dispatcher` and
  `depositor` are gone from `mail`: the sending drone gets `mail-smtp:dispatcher` from the way module
  `mail-smtp` (in `ways/`; from 0.22.1 a signed asset of each release, before that installed from
  source, see [Way modules from source](docs/operator/README.md#way-modules-from-source); activate
  it first), the depositing drone `mail-imap-proposal:depositor` from the way module
  `mail-imap-proposal` (not in this repository). A fetching drone gets the new `mail:fetcher`.
  Assign drone and worker profiles without a room.
- The filters `readyToDepositImap` and `mailboxesWithoutDraftsFolder` are gone; the lists of a way
  belong to its way module. The new filter `reachedOverImap` names the mailboxes the depositing
  drone reaches.
- Reports of drones and workers are taken only for objects in their work rooms, from a caller who
  may create the marker `mail:Report` there; a clerk can no longer store archive PDFs or report for
  workers.
- `import` into a mailbox writes as the carrier; `contentHash` and `campaignSlot` are no longer
  declared unique per room. Two imports of the same mail at the same moment are not caught;
  `sendRendered` calls into one mailbox are serialised through the mailbox's `queueSeq`. An
  original in another room (`duplicateOf`) is found only among the mails the caller reads.
- (Changed again in 0.16: mails now freeze last, see "Upgrading to 0.16: mails freeze last".)
  Received mails freeze at import and sent mails when the drone reports them sent;
  run `prepareStock` first, then `freezeStock` until `next` is `null` to freeze the mails of
  earlier versions (`dryRun: true` counts first). Deposits in `preview` or `confirmed` of a sent mail are deleted, and a mailbox
  with frozen mails can no longer be deleted.
- (Replaced in 0.16 by `mail:ArchiveOrder`.) The archive work list is now `mail:ArchiveTask`: the filters `needsArchivePdf` and
  `readyToArchive` list tasks, and the archiving worker takes a task (or its mail) as `id`. New
  archive PDFs are frozen objects beside the mail (`source`), no longer parts of it; `retryArchive`
  opens a failed task again. Archive PDFs of earlier versions stay where they are.
- `addTnefParts` answers `frozen` instead of `rearchive`; `failTnef` answers `frozen` as well
  (`failTnef` is removed in 0.16).
- `send` refuses a mailbox without `smtpServer` (`mail.no_smtp`) and a draft queued for the drafts
  folder (`mail.deposit_queued`); `cancelSend` takes a queued mail out of the queue. A queued mail
  is fixed as a whole and keeps its mailbox.
- `createMailbox` refuses a `parent` outside `mail` (`mail.bad_parent`); `deposit` refuses a deposit
  no way module takes (`mail.no_deposit_way`); `createConnectionMailbox` is open to whoever may
  create a mailbox in the connection's room (`rights.denied` otherwise), puts the mailbox into
  `mail-private` with its room below the connection's room, and makes nobody one of its readers
  (no `readers` in the answer).
- Call `prepareStock` until `next` is `null` to bring what earlier versions stored into the rooms.
  Its first phase `folders` renames localized or prefixed drafts and trash folders of open received
  mails (`Entwürfe`, `INBOX.Drafts`, `Papierkorb`, …) to `Drafts` and `Trash` (since 0.16 they
  freeze like every folder).
- Operations that take `upload` also take `ticket`, the name kernels from 0.12 use.

**Upgrading to 0.18: references protect their target.** Kernel 0.13.0-beta.1 or later is
required: the component imports `blockers`, which earlier kernels lack. A delete keeps the
object's links there, and an order that deletes what a live object still points at is refused at
its end (`object.referenced`). The module releases its own references to what is deleted (hook
`releaseReferences`: sources, re-checks, archive tasks and unfrozen archive PDFs or delivery events
of a deleted mail go with it; replacing mails, mails of a deleted campaign, mails framed in a
deleted letterhead of earlier versions and parts of a deleted TNEF attachment let go of it).
References of other modules, a task that concerns a draft for one, must be released before the
draft is deleted. `deleteCampaign` unlinks the cancelled and withdrawn mails of the campaign
(`unlinked`); `freezeStock` keeps a deposit preview another module points at
(`deposits.referenced`) and the stock upgrade such an archive task (`referenced`). A mailbox with
live mails and a letterhead series in use are not deleted.

**Upgrading to 0.17: letterheads move to `tpl`.** This version breaks the way letterheads are kept.
- Install `tpl` 0.5.0-alpha.2 or later (0.5.0-alpha.3 from mail 0.18) (and `tasks`, which it requires) before this version; the
  kernel activates the modules mail requires, so `tpl` and `tasks` become active in every tenant
  where mail is. The kernel must be 0.13.0-beta.1 or later for this version (mail 0.17 itself
  needed 0.13.0-alpha.3).
- Run `prepareStock` (as someone who manages mailboxes) through its phases `letterheads` and
  `letterheadDrafts`, or start with `after: "letterheads:"`: every `mail:Letterhead` becomes a
  series in the room `letterheads` below `tpl` (made when missing) with a published edition 1 (the
  frame as its content, the text frame as the asset `letterhead.txt`, each file an asset by its
  name), the letterhead records it (`convertedTo`, so it is never brought over twice), and the
  drafts that point to it point to the series (`letterheadSeries`). A letterhead whose edition
  `tpl` would refuse (no slot, an SVG file, a file without a name, two files of one name once
  trimmed, a file named `template` or `letterhead.txt`, more than 100 assets with the text frame)
  is checked before anything is written, counts in `failed` with `firstFailure` and stays; make
  its series by hand. The first call makes the room `letterheads` (answering `madeRoom`) and goes
  on with the letterheads in the next one. Each letterhead is written in a transaction of its own (one that fails
  counts in `failed`, the run goes on), and each call publishes at most one (a second
  publication in one call would meet `order.retry` and abort it): count on about one call per
  letterhead. A series whose publication was lost (an aborted call) is published by the next
  call. Should `tpl:publish` refuse one, the call stops with `mail.letterhead_not_published`
  naming it (a refused call cannot be caught by module code); its series stays with the draft
  edition, the next call tries again, and if it keeps refusing an author mends that edition and
  publishes it. Passing over a letterhead with `after: "letterheads:<its id>"` is left for
  emergencies.
- Senders now need to read the letterhead series: assign `tpl:user` at the room `letterheads`
  below `tpl` (or wherever the letterhead series lie) to whoever drafts or sends with a letterhead
  and to modules holding `mailboxUser`. mail's profiles grant no read on `tpl`'s own types, so
  they do not open invoice, dunning or other templates; without that right `send` fails with
  `mail.bad_letterhead` naming the right that is missing. The module itself looks at the mark.
- Dropping `mail:Letterhead` and `mail:LetterheadFile` in a later version needs a right to
  delete them for the module's carrier, given by that version.
- `mail:Letterhead` and `mail:LetterheadFile` are kept for the stock and written by nobody but the
  module; a mail still pointing to one (sent, or placed for sending) is built in it as before. A
  later version drops them.
- `letterheadEditor` no longer writes `mail:Letterhead`: it attaches the mark
  `mail:LetterheadSeries` in `tpl` (only to a series of kind `other` or `letterhead`, and only to
  one it can see: give it together with `tpl:user` or `tpl:author` at the series' room), and cannot
  take it off (no `delete`: a right to delete one type
  of an object would delete the whole series); a letterhead ends with `tpl:retire`. Authors need
  `tpl:author` at the room of the series to write and publish it. `drafter`, `sender` and
  `mailboxUser` hold no right in `tpl`; the series, editions and assets are read with `tpl:user`
  (above).
- New at the mail: `letterheadSeries` (the series a draft is framed by) and `letterheadEdition`
  (the edition it was built in, written by `send`); `letterhead` is kept for the stock.

**Upgrading to 0.16:** writing and sending are separate profiles. `drafter` holds what `clerk`
held: it writes drafts, attachments and deposits, but does not send. `sender` is `drafter` with the
right to send (`send`, `cancelSend`, `sendRendered` without a mailing), given by the marker
`mail:SendRight` at the room of the mailbox. `clerk` stays for existing assignments and is the same
as `sender`; assign `drafter` or `sender` instead. Nothing changes for an existing assignment of
`clerk`. An account that sent with rights of its own (create on `mail:Mail` and write on the draft,
not through `clerk`) now needs `sender`. A mailing module that hands over approved mailings with
`sendRendered` and a `campaign` needs no right to send, but the mailing must point to the mailbox
of the call through its reference `mailbox` (else `mail.campaign_not_released`). Sending a failed
mail of a mailing again (`send`) and taking a queued one back (`cancelSend`) are sending: they need
`sender`, also for the mailing's dispatcher. `cancelSend` of a mail whose mailbox the caller
cannot see reads the mailbox as the carrier, and refuses a mail of no mailbox (`mail.not_sender`).

**Upgrading to 0.16: mails freeze last.** Received and sent mails are no longer frozen at import or
when the drone reports them sent; the schedule `freezeReady` freezes them once their work is done
(see Freezing). The inbox and archive work are orders the kernel counts, like sending:
- Run `upgradeStock` until `inbox.more` is false (the schedule `convertStock` does the same every
  10 minutes, but for the open received mails): archive tasks of earlier versions become open
  archive PDFs of their frozen mails (or archive orders of open ones) and are deleted (only deleted
  when the frozen mail has an archive PDF; kept, and counted in `failed`, when its room cannot be
  told); mails waiting for TNEF get `mail:TnefOrder` at their TNEF attachments (or their archive
  order when none is left to unpack); open received mails get `mail:Imported`. Since 0.16.2 uncut
  mails an earlier version gave up are reported to the kernel's failure list (`cutFailures`);
  `failedCuts` counts those whose report was refused, which `retryCut` opens again. Stop the archiving and TNEF
  workers of earlier versions first.
- Mails freeze in every folder: `Trash` and `Drafts` are no longer exempt. A mail whose archive
  PDF is wanted and not made gets its archive order and freezes only once the PDF is stored.
- Workers and drones report failed attempts to the kernel (`fail` on `mail:ArchiveOrder`,
  `mail:ArchivePdf`, `mail:TnefOrder`, `mail:CutRecord`, `mail:RecheckOrder` or `mail:Recheck`).
  The operations `failTnef`, `failArchivePdf`, `failRecheck` and `retryArchive` are removed;
  `failCut` takes only `restart` (`failed` and `retry` answer `mail.report_to_kernel`). Failures
  are resolved in the administrators' failure list. The work rooms `mail-work/tnef` and
  `mail-work/archive` are no longer used: the workers lock the orders by their right to write them.
- The mail attributes `archivePdfAt`, `archiveTries`, `archiveError` and `archiveRetryAfter` are
  dropped; `waitsFor` and the TNEF and cut try counters are only read from earlier versions. New:
  `archive` at the mail, `bounceWait` at the mailbox (days a sent mail waits for bounces, default
  30), `bounceUntil`, `bouncedAll`, `lastBounceAt` and `events` in the send log.
- Received and sent mails are protected until they freeze, and so are mails of a campaign from
  compose on: only their folder, flags and attachable types of other modules stay free. The mailing
  module's carrier needs `create` on the marker `mail:CampaignWrite` at its mails' rooms to change
  an unsent campaign mail.
- `import` takes `archive`, `origin` and `archivePdf`; `attachArchivePdf` adds an archive PDF made
  elsewhere to a stored mail; `recordDeliveryEvent` records bounces and complaints for holders of
  the profile `deliveryReporter` (marker `create@mail:DeliveryReport` at the mail).
- From 0.18 `import` into a mailbox records the bounces of a delivery status notification
  (`multipart/report`, `delivery-status`) at the mail the module sent from that mailbox with the
  reported `Message-ID`, for its envelope recipients with `Action: failed` (answer `dsn`).

## Types

| Type | What it is |
|---|---|
| `mail:Mailbox` | One mail account (`bounceWait`? days a sent mail waits for bounces before it freezes, 1 to 365, default 30): `name`, `server`, `account`, `credentialRef`? (names the importer's credentials, never a secret), `description`?, `readers` (accounts and groups); for the sending drone `smtpServer`? (`host:port`), `smtpSecurity`? (`tls` or `starttls`), `smtpAccount`? and `smtpCredentialRef`? (the login, default `account` and `credentialRef`), `sendFrom`? (the sender address, for logins that are not addresses such as SES; the From of sent mails is `sendFrom`, else `smtpAccount`, else `account`, and must be an address; `sendFrom` is checked as an address when written), `appendSent`? (the drone also stores sent mails in the IMAP sent folder), `room`? (its room, set by the module), `queueSeq`? (counted up by `sendRendered`, written only by the module), `connection`? (the mailbox connection it is reached through, set only by `createConnectionMailbox`); for depositing drafts `access`? (`imap-password` when missing, `imap-oauth`, `graph`, `davmail`, or `client` for a person's own mailbox made by `createOwnMailbox`, `server` `client` too, reached by no drone), `depositWithPassword`? (from 0.23.0: drafts are deposited with the IMAP password only when `true`; off when missing), `draftsFolder`? (the drafts folder to use instead of the server's `\Drafts` folder), and as the depositing drone found it `draftsFolderName`?, `draftsUidValidity`?, `draftsResolvedAt`?; `sendRate`? (mails per minute the sending drone sends, a whole number from 1 to 600, default 30), `sendWindow`? (how many of its queued mails the drone sees at once, from 1 to 1000, default 10). `readers` are derived by the kernel from the seats of the mailbox's room (from 0.22; nobody writes them). It lives in a room of its own (room kind `mail:mailbox`), together with its mails. |
| `mail:Mail` | A mail, a `dms:Document` with the original as content (`message/rfc822`). It points to its `mailbox`; a nested mail is part of its `carrier` (other end: `embedded`). It lies in the room of its mailbox (and in a work room while a drone or worker has work on it). `import` refuses a second mail with the same `contentHash` in the mailbox's room (not declared unique, see Duplicates). Mails written here carry `sendStatus` (`draft`, `queued`, `sent`, `failed`, `cancelled`; `cancelled` only by `cancelCampaign`; a mail becomes `queued` only through the module: `send`, `sendRendered` or a retry report, else `mail.module_only`) and, once queued or reported, `queuedAt`, `sendAttempts`, `retryAfter`, `sendError` and `smtpResponse`; received mails have none of them. A draft made by `forward` names in `forwarded` the ids of objects sent along as files (see Forwarding). A draft (only a draft, hook `checkMail`) may point to a `letterhead` (other end: `mails`); `send` records its name in `letterheadName`, and the reference goes when the drone reports the mail sent (or, for a mail sent by an earlier version, when `freezeStock` freezes it). A mail queued by `sendRendered` is `prerendered` and names its mailing in `campaign`? (an id) and its item in `campaignKey`? (both together in `campaignSlot`?, queued once per mailbox); these four are written only by the module (`mail.module_only`), as are `inWindow`? and `queueMailbox`? of a queued mail (see Send window). A received or sent mail freezes last, once its work is done (see Freezing); `archive`? (missing counts as `true`; `false` at mails of `sendRendered`) says whether an archive PDF is made first; `waitsFor`? is written only by earlier versions. It lists its archive PDFs at `archiveCopies`, an archive task of an earlier version at `archiveTask`, its further origins at `sources` and delivery events after the freeze at `deliveryEvents`. |
| `mail:MailAttachment` | An attachment or inline part, a `dms:Document`: `mail` (other end: `attachments`), `contentId`?, `inline`; for TNEF (`winmail.dat`) `fromTnef`? (the TNEF attachment a part was unpacked from, other end: `tnefParts`), `tnefDepth`?, and at the TNEF attachment `tnefStatus`?, `tnefAt`?, `tnefFromSha256`?, `tnefNote`? (`tnefTries`?, `tnefError`?, `tnefRetryAfter`? only from earlier versions). It is part of its mail, is deleted with it, and is read and written with the rights the caller has on the mail. |
| `mail:ArchivePdf` | The archive copy of a mail as one PDF/A file (content `application/pdf`): `source`? (the mail, other end: `archiveCopies`), `tool`?, `toolVersion`?, `pdfA`? (level, for example `2b`), `pages`?, `fromSha256`? (hash of the original it was made from), `warnings`?, `state`? (`open` while the PDF of a mail frozen before is still to make, then `done`). Frozen with its PDF. Not a `dms:Document`, so document renderers leave it alone. It lies in the room of its mail; rights do not pass through `source`. Archive PDFs of earlier versions point to their mail through `mail`? (other end: `archivePdf`) instead, are parts of it and freeze with it; a PDF has exactly one of the two (`mail.bad_archive_ref`). |
| `mail:ArchiveTask` | Earlier versions only: the archive PDF still to make for a mail (`source`?, `status`, `tries`?, `error`?, `retryAfter`?). `upgradeStock` turns each into an open archive PDF or an archive order and deletes it. |
| `mail:Imported` | Where a received mail was first found, a part type of `mail:Mail`: `importedVia`? (`import`, `imap`, `client`, or `stock` for a mail of an earlier version), `importedAccount`?, `importedPath`?, `importedAt`?, `incomplete`? and `incompleteReason`? (`tnef`, `recheck`, `cut`: an administrator discarded the failure of that work). Freezes with the mail; written only by the module. |
| `mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder` | The orders of the inbox and the archive, processing types the kernel counts (`@retries(3)`, never frozen, `since`?): unpack a TNEF attachment (at the attachment), make the archive PDF of an open mail, re-check an open mail stored from a stripped copy. Attached and detached only by the module (see Freezing, Archive PDF, TNEF, Large mails). |
| `mail:DeliveryEvent` | A bounce or complaint that came after the mail froze: `mail`? (other end: `deliveryEvents`), `kind` (`bounce` or `complaint`), `at`, `recipient`?, `source`?, `report`?, `reportedBy`? (the reporting account). Frozen when it is made; written only by the module (`recordDeliveryEvent`). |
| `mail:CampaignWrite` | An empty marker type: nobody creates objects of it. The mailing module's carrier holds `create` on it at the rooms of its mails and so may still change an unsent campaign mail. |
| `mail:DeliveryReport` | An empty marker type: nobody creates objects of it. Whoever holds `create` on it at a sent mail (profile `deliveryReporter`) may report its bounces and complaints with `recordDeliveryEvent`. |
| `mail:CutRecord` | The cutting drone's work on an uncut mail, a part type of `mail:Mail` and a processing type (`@retries(3)`): `cutRound`, `cutGroups`?, `cutKey`?, `cutTotals`?, `cutRestarts`?, `cutReceivedGiven`? (whether the importer gave `receivedAt`); `cutTries`?, `cutRetryAfter`?, `cutError`?, `cutStatus`? only from earlier versions. Attached when the mail is stored uncut, detached by the drone's last report; written only by the module (see Large mails). |
| `mail:Recheck` | The one-time re-check of a frozen mail stored from a stripped copy, an object of its own beside the mail (never frozen; a processing type): `mail`? (the mail, other end: `recheck`), `status` (`open`, `matches`, `differs`, `failed` of earlier versions), `checkedAt`?, `replacement`? (on a difference the new mail stored from the same original, other end: `replacementFor`), `lastKey`? (`tries`?, `retryAfter`?, `error`? only from earlier versions). In the rooms of its mail; written only by the module (see Large mails). The new mail points to the old one through `replaces`? (other end: `replacedBy`). |
| `mail:Campaign` | The state of the mails of one mailing sent from one mailbox, an object in the mailbox's room (never frozen): `mailing` (the mailing's id, a plain value), `queueMailbox` (the mailbox's id), `slot` (`<mailing>\|<mailbox>`, unique), `paused`?, `cancelled`? (other end: `mails`, the open mails pointing to it through `campaignRef`). Created by `sendRendered` with the first mails of a mailing, changed by `pauseCampaign`, `resumeCampaign` and `cancelCampaign`, deleted by `deleteCampaign`. Written only by the module (`checkModuleOnly`). |
| `mail:Source` | A further origin of a mail: `mail`? (other end: `sources`), `origin` (`imap`, `import`, `send`, `deposit`, `client`), `account`, `path`?, `at`. Written only by the module, through `addSource` (see Sources). |
| `mail:Deposit` | A draft frozen for the drafts folder of its mailbox (content `message/rfc822`, the message as it will lie there): `mail` (other end: `deposit`), `depositStatus` (`preview`, `confirmed`, `queued`, `deposited`, `failed`, `unclear`), `fingerprint`, `target` (JSON), `access`, `depositId`, `messageId`, `previewAt`?, `confirmedBy`? (account id), `confirmedAt`?, `queuedAt`?, `depositAttempts`?, `retryAfter`?, `begun`? (`{at}`, the drone's note that it begins to append), `depositError`? (`{class, code}` as JSON), `folder`?, `uid`?, `uidValidity`?, `depositedAt`?, `letterheadName`?, `way`? (the way module that deposits it, `mail-imap-proposal` for a mailbox reached over IMAP or DavMail). Part of its mail and in its room (a queued deposit also in the work room of its way), at most one per mail; only the module writes it (see Deposit). |
| `mail:Letterhead` | Kept for the stock: a letterhead of an earlier version: `name`, `html` (with `{{ content }}` where the text goes), `txt`? (the frame of the text part, also with `{{ content }}`), `description`?. `convertedTo`? (the id of the series `prepareStock` made of it, written only by the module). Nobody but the module writes it (see Letterheads). |
| `mail:LetterheadSeries` | The mark of a template series of `tpl` (`tpl:Template`) that is a letterhead, without attributes. See Letterheads. |
| `mail:OwnMailbox` | An empty marker type: nobody creates objects of it. `mailboxUser` may create it at `mail`, and `createOwnMailbox` asks for that right there. |
| `mail:Report` | An empty marker type of the work rooms: nobody creates objects of it. A drone or worker may create it in its work room only, and its reports ask for that right at the work room the object reported on lies in (`create@mail:Report`). |
| `mail:LetterheadFile` | Kept for the stock: a file of a letterhead of an earlier version (image, stylesheet or font; no SVG image: `checkLetterhead` refuses a name ending in `.svg` and SVG content): `letterhead` (other end: `files`), `name` (the name the frame uses for it). Part of its letterhead. `prepareStock` makes it an asset of the first edition of the letterhead's series. |

### Inbound channels

A mailbox is an inbound channel of `dms`: `mail:Mailbox` requires `dms:Channel`, and one object
carries both. `createMailbox`, `createOwnMailbox` and `createConnectionMailbox` create the mailbox
as the module's carrier with its channel part (`name` the mailbox's name, `kind` `mailbox`,
`state` `active`, nothing else: no room link, no ingest lists, no channel readers), and in the same
operation, once the mailbox lies in its own room, call `dms:adoptChannel` as the carrier with
`{id, kind: "mailbox", name, room, ingestTypes: ["mail:Mail", "mail:MailAttachment"],
ingestRooms}`; `dms` links the channel's room and sets the lists. `ingestRooms` are the rooms
`import` creates mails in: the mailbox's room, or for a mailbox of a mailbox connection only
`mail-private` (its mails are placed in the mailbox's room afterwards; a fetcher holds its rights
in `mail-private`, not in the connection's room). Wherever the room of a mailbox changes (`linkMailboxRoom`, the phase
`mailboxRooms` of `prepareStock`, a taken-over connection mailbox) the module calls it again,
unless the lists fit already. The channel's readers (`channelReaders`) stay empty: who reads a
mailbox comes from the seats of its room (or `mail:reader` assigned there), and its `readers` stay the module's own. The mailbox's
`name` and `description` hide the channel's attributes of the same name in paths at a mailbox
(they read the mailbox's own; `typecat` warns `name.shadows_host`).

Mailboxes of earlier versions become channels without a new object: the phase `channel` of
`prepareStock` adopts those with a room, passing over (and reporting) any that
`dms:adoptChannel` would refuse. The lifecycle hook `setup` adopts nothing and calls no other
module, so that an upgrade never holds the module back in the tenant; it only answers
`pendingChannels` when such mailboxes are left (`dms` attaches `dms:Channel` itself; the module may not attach it). The channel's `state`
decides: `import` refuses `paused` and `retired`; `send`, `sendRendered` and `sendJob` refuse only
`retired` (`mail.mailbox_retired`, 409); `paused` stops only the inbound direction.

## Operations

All run in the caller's identity (`POST /v1/modules/mail/ops/<op>`); `import` (into a mailbox), `createMailbox`,
`linkMailboxRoom`, `createConnectionMailbox`, `createOwnMailbox` (also as its carrier `owner`), `send`, `cancelSend`, `sendRendered`, `cancelCampaign`, `pauseCampaign`, `resumeCampaign`, `deleteCampaign`, `sent`,
`archiveJob`, `storeArchivePdf`, `attachArchivePdf`, `addTnefParts`, `depositPreview`, `confirmDeposit`, `deposit`,
`beginDeposit`, `deposited`, `draftsFolderFound`, `prepareStock`, `freezeStock`, `freezeReady`, `addSource`, `recordDeliveryEvent`, `cutMail`, `failCut`, `retryCut`,
`recheckJob` and `recheckMail` write as the module's carrier `system` after their own checks (`tnefJob`, `cutJob`
and `recheckJob` read the mail as `system`; `reply` and `forward` read the mail as `system` to refuse one still
being cut; `compose`, `draft`, `forward` and `sendJob` read the room of the mailbox as `system`). Every operation
that acts as a carrier is declared with it (`impersonates`). Every operation a hook runs is declared
`hookOnly` (marked "as a hook only" below): the kernel refuses a request for it, or a call from
module code, with `module.hook_only` (400), so nobody can pass hook parameters of their own. Wherever an
operation takes an `upload`, it also takes `ticket`, the name kernels from 0.12 give an upload's pickup ticket:

| Operation | Parameters | Result |
|---|---|---|
| `import` | `mailbox` (id) or `room` (id); the original as `upload` (handle; any size the kernel takes, see below) or `base64` (at most 16 MiB, only for code in a module and for tests); `filename`?, `receivedAt`? (RFC 3339), `folder`?, `flags`?, `messageId`? (a search aid for an uncut mail until it is cut), `origin`? (`import`, `imap`, `client`), `archive`? (boolean; `false`: no archive PDF), `archivePdf`? (`{ticket, sha256}`, an archive PDF made elsewhere) | `{"mail", "attachments", "embedded", "duplicateOf", "frozen": false, "waiting", "warnings", "recheck"?, "archivePdf"?}` (`waiting` `cut`, `tnef`, `recheck`, `folder`, `archive` or `null`; see Freezing); an uncut mail adds `"cut": "pending"` |
| `createMailbox` | `name`, `server`, `account`, `credentialRef`?, `description`?, `readers`? (ids, at most 200), `parent`? (room id, `mail` or a room below it, default `mail`; else `mail.bad_parent`), for sending `smtpServer`?, `smtpSecurity`?, `smtpAccount`?, `smtpCredentialRef`?, `sendFrom`?, `appendSent`?, `sendRate`? (1–600), `sendWindow`? (1–1000) (later changes by writing the mailbox, profile `mailboxAdmin`) | `{"mailbox", "room", "seated", "readers"}`: a room of the kind `mail:mailbox` below `parent` and the mailbox in it, pointing to it; the readers the caller may seat (it may grant memberships at the room and read the new mailbox; accounts and groups only) are seated on `informed` in the caller's name (`seated`); `readers` `{"seat": "informed", "kind", "room", "notSeated", "hint"}` names the others, which are stored nowhere |
| `linkMailboxRoom` | `id` (a mailbox created before 0.7), `next`? (the `next` of the previous answer) | `{"mailbox", "room", "rehomed", "mails"?, "more"?, "next"?, "alignLeft"?}`: the mailbox points to the room it lies in (an earlier link is ended); `rehomed` true when `dms:adoptChannel` moved the channel's own room (`channelRoom`) to that room in this call; then its mails that still lie in a room the mailbox lay in before follow it, with their attachments, parts and images (`mails`: `moved`, and what stayed); `more` true while the move needs further calls (call again, with `next` when the answer has one) |
| `checkAttachment` | as a hook only (`id`, an attachment) | `{}`; runs as a hook before every update, delete, new content or new `txt` or `html` text of a `mail:MailAttachment` and before every link or unlink at its `mail`, `fromTnef`, `concerns` and `duplicateOf`: an attachment of a protected mail (placed for sending or uncut; received or sent and not frozen; of an unsent campaign, except for the mailing module's carrier) is written only by the module (`mail.module_only`; `contentHash`, derived texts and attachable types pass); before every update also `mail.tnef_fields` and at the end of every order that links or unlinks TNEF parts (`mail.tnef_fields`) or unlinks an attachment from its mail (`mail.attachment_fixed`) |
| `checkForwarded` | as a hook only | `{}`; runs before every create and update of a `mail:Mail` that writes `forwarded` (see Forwarding) |
| `fillWindow` | as a hook only | `{}`; runs after every update of a `mail:Mailbox` that writes `sendWindow`: the oldest waiting mails take the free places (see Send window) |
| `checkMail` | as a hook only | `{}`; runs before every create and update of a `mail:Mail` and before new content or a new `txt` or `html` text of one. A clone (`clonedFrom`) is refused with `mail.not_clonable` unless its source is an ordinary draft. Only from the module (`mail.module_only`; a value written back unchanged passes): `archive`, `sentCopy`, `campaign`, `campaignKey`, `campaignSlot`, `prerendered`, `inWindow`, `queueMailbox`, `queuedAt` and `retryAfter`; a `sendStatus` that sets or ends `queued` or `cancelled`; and, while a mail is placed for sending, uncut or queued by an earlier version, any change of its attributes, its content and its `txt` and `html` texts (it is sent as it was placed and cannot be withdrawn by editing it). A received or sent mail until it freezes, and an unsent mail of a campaign (except for the mailing module's carrier, `create@mail:CampaignWrite`), keep their header data, content, message texts, `archive` and links; their `folder`, `flags` and attachable types stay free. Nested mails share the protection of their top mail. Also before every link or unlink of `mailbox`, `carrier`, `concerns` and `duplicateOf` and before every delete of such a mail (`mail.module_only`; an unsent campaign mail may be deleted); only `contentHash`, which `dms` derives, and the derived texts pass. And at the end of every order that links a letterhead to a mail (only a draft: `mail.not_a_draft`) |
| `checkMailboxRoom` | as a hook only (`id`, a mailbox; the writer need not read it: one who cannot gets the same error ids without the rooms or mailboxes involved) | `{}` when the mailbox points to no room or to its own room, and for an id that is no mailbox or does not exist; runs as a hook at the end of every order that creates a mailbox, or links one to a room or unlinks it, and before every create to refuse attaching `mail:Mailbox` to an existing object (`mail.no_attach`); before every create and update it refuses a `sendRate` outside 1 to 600 or not a whole number (`mail.bad_send_rate`; a `bounceWait` outside 1 to 365: `mail.bad_bounce_wait`; a `sendFrom` that is not an address: `mail.bad_params`), and a `queueSeq` written by anyone but the module (`mail.module_only`) |
| `checkLetterhead` | as a hook only | `{}`; runs before every create and update of a `mail:Letterhead` of an earlier version, kept for the stock (see Letterheads) |
| `checkLetterheadSeries` | as a hook only | `{}`; runs before every link of a mail at `letterheadSeries` (read by the writer, asked first; a series of `kind` `letterhead`, or of `kind` `other` marked `mail:LetterheadSeries`, with an edition in force, not retired; else `mail.bad_letterhead`) and before every link at `letterheadEdition` of a mail (only the module: `mail.module_only`); see Letterheads |
| `reply` | `id` (a mail) | `{"to", "subject", "inReplyTo", "references", "markdown", "eml", "warnings"}`: a reply draft (a message, base64); nothing is written or sent |
| `compose` | `mailbox` (id), `to`?, `cc`?, `bcc`?, `replyTo`?, `fromName`? (as for `draft`), `subject`?, `markdown`?, `inReplyTo`? and `references`? (message ids), `attachments`? (`[{document, filename?}]` or `[{upload, filename?, mediaType}]`, at most 50) | `{"eml", "rcpt", "from", "messageId", "contentHash"}`: a finished message (base64) as `send` builds it; nothing is stored |
| `compose` with `original` | `mailbox` (id), `original` (`{ticket, sha256}` of the uploaded finished message), `to`?, `cc`?, `bcc`? (the envelope; `To` and `Cc` must match the original, which holds no `Bcc`), `campaign`? and `key`? (as for `sendRendered`, but the mailing's approval is not asked; `key` only with `campaign`), `archive`? and `sentCopy`? (booleans; false by default with `campaign`) | `{"mail", "messageId", "contentHash", "attachments", "embedded", "dateAdded", "sendStatus": "draft", "state": "draft"}`: the message stored unchanged (only a missing `Date` is added) and not built again; `mail.header_mismatch` (409) when `From`, `To` or `Cc` do not match or a `Bcc` header is in it |
| `forward` | `id` (a mail), `to`?, `cc`?, `bcc`? (as for `draft`, at least one), `mailbox`? (default the mailbox of the mail), `subjectPrefix`? (default `Fwd: `), `additionalText`? (`{md}`, `{txt}` or `{html}`), `asAttachment`? (default false) | `{"mail", "forwarded"}`: a new draft forwarding the mail |
| `draft` | `mailbox` (id), `to`?, `cc`?, `bcc`? (plain addresses, at least one, at most 100 together), `replyTo`? (addresses for `Reply-To`), `fromName`? (display name of the sender), `subject`?, `markdown`?, `answering`? (id of the mail answered), `attachments`? (`[{upload, filename?, mediaType}]`, at most 50) | `{"mail", "attachments"}`: a draft in the room of the mailbox |
| `send` | `id` (a draft, or a mail whose sending failed; the caller must be allowed to write it, else `mail.not_a_mail` (404), as `depositPreview` and `confirmDeposit` refuse a draft the caller may not write; the module writes as its carrier) | `{"mail", "messageId", "contentHash", "sendStatus", "inWindow", "warnings"}` (`sendStatus` is `queued`, `inWindow` whether it is in the send window or waits, `warnings` those of the builder): the final message stored and queued |
| `sendRendered` | `mailbox` (id), `replyTo`?, `fromName`? (with control characters refused, `mail.bad_params`), `headers`? (`[[name, value]]`, at most 20), `campaign`? (id of a mailing), `attachments`? (at most 50, ids of documents or `{document, sha256?, mediaType?}`; a content or media type other than given is `mail.attachment_changed` (409) and nothing is written), `items` (at most 50 of `{key?, to, cc?, bcc?, subject, headers?, parts: {text, html?, images?: [{cid, filename, mediaType, data}]}}`; `key` required with `campaign`; `headers` at most 5) | `{"results"}`: one `{"id", "messageId"}` (the queued mail), `{"id", "messageId", "existing": true, "sendStatus"}` (the key was queued before) or `{"error"}` per item, in order; an image whose `cid` holds a control character, whose `mediaType` is not `type/subtype`, or that is SVG (by `mediaType` or a `.svg` filename) refuses its item with `mail.bad_params`; `data` may be wrapped and unpadded (see Mailings) |
| `cancelCampaign` | `mailbox` (id), `campaign` (id of a mailing) | `{"cancelled", "more"}`: queued mails of the campaign from the mailbox cancelled (at most 50 per call; repeat while `more`; see Mailings) |
| `pauseCampaign` | `mailbox` (id), `campaign` (id of a mailing) | `{"campaign", "mailing", "mailbox", "paused": true, "cancelled", "changed"}`: the campaign of the mailing from the mailbox is paused (created when there is none, only when a mail of the mailing was queued from the mailbox, or for the dispatcher at the mailbox the mailing points to, else `mail.campaign_not_released`); see Mailings |
| `resumeCampaign` | `mailbox` (id), `campaign` (id of a mailing) | `{"campaign", "mailing", "mailbox", "paused": false, "cancelled", "changed", "promoted"?}`: the pause ends and the send window is filled |
| `deleteCampaign` | `mailbox` (id), `campaign` (id of a mailing) | `{"deleted", "campaign", "mailing", "mailbox", "released"}`: cancelled mails of the window are released first (`{"deleted": false, "released", "more": true}` while more are left: call again), then the campaign is deleted once no open (neither frozen nor cancelled) mail of it is left, else `mail.campaign_in_use` (409) with `open`, `sent`, `failed`, `until` and `more`; with `probe: true` it only looks: `{"probe": true, "allowed": true, "campaign", "mailing", "mailbox", "releasable", "open", "sent", "failed", "more", "until", "deletable"}`, never an error for the campaign's state; the refusals `mail.not_a_mailbox`, `mail.not_sender` and `mail.not_campaign_dispatcher` come back as `{"probe": true, "allowed": false, "reason", "mailing", "mailbox", "hint"?}` (check `allowed` before `deletable`), other errors still fail the probe |
| `sendJob` | `id` (a mail with an order the caller locked) | `{"attempt", "eml", "messageId", "rcpt", "mailbox": {"id", "smtpServer", "smtpSecurity", "account", "secretRef", "sendFrom", "rate"}, "sentCopy": {"wanted", "folder"}, "resendIfUnclear", "sendRate", "started"?}`: the next attempt, the stored message (base64), the envelope recipients (`recipients` as `send` fixed them), the mailbox to send from, its mails per minute (default 30), whether a copy goes to the sent folder, and `started` when an earlier attempt was begun and never reported; reads only, except two answers `{"mail", "state", "send": false, "hint"}` without a message: an order whose send log says `sent` is ended (`state` `sent`), and an attempt begun and never reported for a mailbox without `smtpServer` is recorded unclear (`state` `unclear`, never resent, a person decides); a refusal final for the mail (`mail.no_recipient`, `mail.no_sender`, `mail.no_smtp`) carries `params.attempt` and `params.final: true`, and the drone reports `recordAttempt` with that attempt, `failed` and `final`, without `beginAttempt` (see [interfaces.md](docs/developer/interfaces.md)) |
| `sent` | `id`, `status` (`sent` or its synonym `done`, `failed` or `retry`), `error`?, `smtpResponse`?, `at`? (RFC 3339) | `{"mail", "sendStatus", "sendAttempts"}` (`sendStatus` after the report: `sent`, `failed` or `queued`) |
| `cancelSend` | `id` (a queued mail the caller may write) | `{"mail", "sendStatus": "failed"}`: taken out of the queue, `sendError` `cancelSend`; `mail.not_queued` for a mail that is not queued |
| `archiveJob` | `id` (an open mail with its archive order, an open archive PDF, or a frozen mail) | `{"worker": "archive-pdf", "task": {}, "archiveOrder"? or "archivePdf"?, "inputs": [{"name": "eml", "object", "sha256"}]}`: the job of the archiving worker; for a frozen mail without any archive PDF it first makes the open one (see Archive PDF) |
| `storeArchivePdf` | `id`, `status` (`done`), `upload` (handle of the PDF, any size the instance takes), `mediaType`? (`application/pdf`, parameters ignored), `filename`? (default `archive.pdf`), `sha256`? (of the original, as `archiveJob` gave it), `tool`?, `toolVersion`?, `pdfA`?, `pages`? (number), `warnings`? (list of strings), `metrics`? (only `metrics.pages` is used, when `pages` is missing), `note`? (ignored); `id` as for `archiveJob` | `{"mail", "archivePdf"}`: the PDF stored beside the mail and frozen, the archive order detached (or the open archive PDF filled) |
| `attachArchivePdf` | `mail` (id), `ticket` (upload of the PDF), `sha256` | `{"mail", "archivePdf", "existing"}`: an archive PDF made elsewhere, for a caller who may import into the mail's room, also at a frozen mail (see Archive PDF) |
| `retryCut` | `id` (a mail whose cut failed under an earlier version; the caller must be allowed to write its mailbox, or the mail when it has none, else `mail.not_mailbox_admin`; from 0.26.1 `room.protected` instead when a protection against writing is why, to a caller who reads the mail and the mailbox) | `{"id", "round", "waiting": true}`: the cut opened again in a new round (see Large mails) |
| `tnefJob` | `id` (a TNEF attachment with its `mail:TnefOrder`) | `{"worker": "tnef", "task": {}, "inputs": [{"name": "tnef", "object", "sha256"}]}`: the job of the TNEF worker; reads only |
| `addTnefParts` | `id`, `status` (`done`), `sha256` (of the TNEF), `outcome` (`ok`, `partial` or `skipped`), `parts` (at most 100 of `{upload, filename, mediaType?, size?, sha256}`), `body`? (`{md}`, the RTF body), `note`?, `toolVersion`? (ignored) | `{"id", "mail", "parts" (ids of the new attachments), "skipped", "outcome", "bodyToMail", "frozen": false, "inboxDone", "dropped" (parts over the limit of the mail)}`; a `partial` report without a new part or a new body is `mail.no_progress` (409: report the attempt to the kernel) |
| `depositPreview` | `id` (a draft) | `{"mail", "deposit", "mailbox", "server", "account", "access", "folder", "from", "replyTo", "to", "cc", "bcc", "subject", "attachments" ([{name, size, mediaType}]), "size", "messageId", "fingerprint", "letterheadName", "warnings"}`: the draft frozen as its deposit, and what the confirming account must see |
| `confirmDeposit` | `id` (the draft), `fingerprint` | `{"mail", "deposit", "depositStatus", "confirmedBy", "confirmedAt"}`; for any account that may write the draft (over a connection it must also read the connection) |
| `deposit` | `id` (the draft), `fingerprint` | `{"mail", "deposit", "depositStatus"}` (`queued`) |
| `depositJob` | `id` (a queued deposit) | `{"eml", "target", "mailbox", "depositId", "messageId", "flags", "fingerprint", "confirmedBy", "confirmedAt", "begun"?}`: the frozen message (base64) and where it goes, and `begun` when an earlier holder began an append whose outcome was never settled (the drone then searches and never appends); reads only. Anyone who reads the queued deposit may call it (the drone, also a tenant administrator); the message holds `Bcc` |
| `beginDeposit` | `id` (a queued deposit the caller locked) | `{"deposit", "begun": {"at"}}`: the drone's note, right before its `APPEND`, that it begins to append; the same call again writes nothing and answers `repeated: true` (then the drone does not append) |
| `deposited` | `id` (the deposit), `status` (`deposited`, `retry`, `failed` or `unclear`), `folder` (required for `deposited`), `uid`?, `uidValidity`?, `error`? (`{class, code}`), `retryAfter`? (seconds), `written`? (boolean, for `retry`), `begun`? (the `begun.at` of the reporter's own `beginDeposit`, echoed), `at`? (RFC 3339) | `{"deposit", "depositStatus", "depositAttempts", "folderMismatch"}` |
| `checkDeposit` | as a hook only (`id`, a deposit) | `{}`; runs as a hook before every create or update of a `mail:Deposit` (only the module writes deposits) and at the end of every order that links or unlinks a deposit at `mail` (`mail.deposit_fixed`) |
| `draftsFolderFound` | `mailbox` (id), `name`, `uidValidity` | `{"mailbox", "draftsFolderName", "draftsUidValidity", "draftsResolvedAt"}` |
| `createConnectionMailbox` | `connection` (id of a mailbox connection) | `{"mailbox", "room", "created", "adopted"?, "stockPending"?, "hint"?}` (see Deposit) |
| `createOwnMailbox` | `account` (an address), `name`? (default `account`), `description`?; only a person starts it, holding `mailboxUser` (`create@mail:OwnMailbox` at `mail`, else `rights.denied`) | `{"mailbox", "room", "created", "seated"}`: the caller's own mailbox (`server` and `access` `client`, no credentials) in a room of the kind `mail:mailbox` below `mail-private` and in no other room, the caller seated on its seat `owner` by the module's carrier `owner`; called again for the same `account`, the existing one (found by the caller's own seat `owner`, not through a group) with `created: false`; while an own mailbox of an earlier version with that address (below `mail-private`), which the caller reads, has nobody on its seat `owner`, `mail.own_mailbox_unseated` (the operator seats its owner first) |
| `prepareStock` | `limit`? (1 to 200, default 50), `after`? (the `next` of the previous answer) | `{"phase", "done", "skipped", "next"}`: what earlier versions stored brought into the rooms, in batches; call again with `after` set to `next` until `next` is `null` (see Rooms) |
| `freezeStock` | `limit`? (default 50, at most 100; with `count` 500), `after`?, `dryRun`?, `count`? | `{"frozen", "waiting", "open", "skipped", "skippedFor", "deposits": {"deleted", "failed"}, "next", "dryRun"}` (see Freezing) |
| `freezeReady` | none (the schedule, every 10 minutes; only the carrier) | `{"frozen", "failed", "firstFailure"}`: a page of the mails ready to freeze frozen (see Freezing) |
| `addSource` | `mail` (id), `origin`, `account`, `path`? | `{"mail", "source", "created"}` (see Sources) |
| `recordDeliveryEvent` | `mail` (id of a sent mail), `kind` (`bounce` or `complaint`), `recipient`?, `at`? (RFC 3339), `source`?, `report`?; the caller holds `create@mail:DeliveryReport` at the mail (profile `deliveryReporter`, else `mail.not_a_mail`) | `{"mail", "recorded": "sendLog" or "event", "event"?}`: in the send log while the mail is open, else a `mail:DeliveryEvent` (see Freezing) |
| `recheckJob` | `id` (an open mail with its `mail:RecheckOrder`, a `mail:Recheck`, or a frozen mail, for which it makes the open re-check first) | `{"worker": "mail-recheck", "task": {"id", "mail", "tries", "limits", "stored": {"contentHash", "messageId", "subject", "from", "to", "sentAt", "attachments", "texts": {"txt", "html"}}}, "inputs": [{"name": "eml", "object", "sha256"}]}`: the cutting drone's job; `limits` (`module` or `cut`) names the parser limits the stored values were read with (see [interfaces.md](docs/developer/interfaces.md)); `null` in `stored` means not compared (as `mail_read::stored::Stored` gives it); reads only (see Large mails) |
| `recheckMail` | `id`, `sha256` (of the original read), `idempotencyKey` (the report's key, kept as `lastKey`), `key?` (the mail key the drone read, information only), `matches` (boolean, the drone's verdict) | `{"id", "status", "replacement", "keyMatches"}`: `matches`, or `differs` with the new uncut mail stored from the same original; the same `idempotencyKey` again answers the same with `repeated`; `keyMatches` compares `key` with the stored key (null without either); on an open mail the re-check order is detached |
| `checkModuleOnly`, `checkArchivePdf` | as hooks only | only the module writes orders, `mail:Imported`, delivery events, archive tasks, archive PDFs, sources, cut records and re-checks (`mail.module_only`; the kernel detaching an order whose failure was discarded passes); an archive PDF points to exactly one mail (`mail.bad_archive_ref`) |
| `onOrderDetached` | as a hook only | after the kernel detached an inbox or archive order (a discarded failure): the mail is marked `incomplete` or gets `archive: false`, and freezes as it is (see Freezing) |
| `placeWork`, `followMailbox`, `setup` | as hooks only | see Rooms |

**Sending:** the module writes and queues mails; a sending drone sends them over SMTP and reports
back, the module itself never connects to a server.
- `draft` stores a mail with `sendStatus` `draft` and folder `Drafts`, `from` the mailbox's sender
  address, `sender` the `fromName` (else the address), `replyTo` the given addresses, `recipients`
  `to`, `cc` and `bcc` together with each address once; every address is kept once per list (compared without case), `title` the subject (or "(no subject)"), `receivedAt` the time of the
  draft (so it shows under that day in the views), its text as `md` and its attachments from upload
  handles. Addresses are plain (`anna@example.org`, no names); one that cannot be used gives
  `mail.bad_params` with `params.address`. `answering` is the id of the mail answered:
  `inReplyTo` and `references` follow that mail. A draft has no content
  (`mail.eml`) and no `contentHash` yet. It can be changed like any mail (`mail.md`, the
  `attachments` folder, attributes). The caller must read the mailbox and needs the rights of
  `importer`.
- `send` builds the final RFC 822 message from the draft as it is then: `From` (with `sender` as
  display name unless it is an address; quoted or as encoded words when needed),
  `Reply-To` (from `replyTo`), `To`, `Cc` (`To: undisclosed-recipients:;` when there are only Bcc
  recipients), the subject (`title`, which the views show and edit, unless it is "(no subject)";
  else `subject`; so an API client changes the subject of a draft by writing `title`, and removes
  it by removing `subject` and setting `title` to "(no subject)"; encoded
  words when needed, also for a word too long to fold), `Date`, a new `Message-ID` at the sender's domain,
  `In-Reply-To`, `References`; long header lines are folded. The recipients are checked again as
  `draft` checks them, since they may have been edited (`mail.bad_params` with `params.address`,
  `mail.no_recipient`, at most 100). Then the `md` text as Markdown, built into a text and an HTML
  part (see Building; a plain empty text part when the mail has no `md`, an error when it cannot
  be read), framed by the draft's letterhead if it has one (`letterheadSeries`, or a letterhead of an earlier version at `letterhead`); every attachment of the mail and every object in `forwarded` (together at most 50,
  else `mail.too_many_parts`) as a part of `multipart/mixed`, base64, with its media type (only `charset` kept, for `text/*`; `application/octet-stream` for
  `message/*`, `multipart/*` and types that are not valid; a forwarded mail see Forwarding) and file name (repeated names get `_2`, `_3`). Bcc never goes into the message; it stays
  at the mail for the envelope. The message is read like an import and stored as the content with
  its header data, `contentHash`, `txt` and `html`, so a later import of the sent copy into the
  same mailbox is a duplicate; a `txt` or `html` of an earlier message that the new one has
  not is ended. The name of the letterhead goes to `letterheadName` (cleared without one), and the
  edition of the series it was built in to `letterheadEdition`; the
  reference to the letterhead stays until the drone reports the mail sent (`sent` removes it), so a
  mail sent again after a failure is built in the same frame, and in the same edition while it
  points to that series. A failed mail of `sendRendered`
  (`prerendered`) is never rebuilt: `send` checks its campaign again and queues the stored message
  unchanged, with its `Message-ID`. The mail becomes `queued` with `queuedAt`, folder `Sent` (it stays there if the
  sending fails) and `recipients` fixed as the envelope; a new sending starts afresh:
  `sendAttempts` becomes 0 and `retryAfter`, `sendError` and `smtpResponse` are cleared.
  `sentAt` stays unset until the drone reports the mail as sent. It needs `write` at the mail
  (profile `drafter`) and the right to send from its mailbox: `create@mail:SendRight` at the
  mailbox's room, for a mailbox of a mailbox connection there or in `mail-private` (profile
  `sender`, else `mail.not_sender`; also for a mail of no mailbox). A mail that is neither `draft` nor `failed` gives `mail.not_a_draft`; a mail
  whose mailbox has no `smtpServer` gives `mail.no_smtp` (put it into the drafts folder instead),
  and a draft whose deposit is queued for the drafts folder `mail.deposit_queued`.
- A queued mail (and one cancelled while in the send window, which the drone may still hold) is
  fixed as a whole: only the module changes it, and it keeps its mailbox (`mail.module_only`).
  `cancelSend {id}` takes a queued mail out of the queue for a caller who may write it
  (`mail.not_a_mail` otherwise) and send from its mailbox (`mail.not_sender` otherwise): as the carrier it becomes `failed` with `sendError` `cancelSend`,
  leaves the send window (the oldest waiting mails of its mailbox take the free place) and the work
  room of the sending drone. A mail the drone is sending already still goes out; its report then
  comes late (`mail.not_waiting`). A mail that is not queued gives `mail.not_queued`.
- `compose` builds the same message without a draft and stores nothing (with a new `Message-ID`
  each call; Bcc does not go into it), for modules that keep
  their own letters and send them through the drone. An attachment given as `document` must be
  an object with content that the caller may read (asked with the caller's rights, not the
  module's; else `mail.not_readable` or `mail.no_content`); `filename` overrides its file name.
  The two forms of attachments can be mixed. Repeated file names get `_2`, `_3`. `inReplyTo` and
  `references` are taken with or without angle brackets. `rcpt` are the envelope recipients (`to`,
  `cc`, `bcc`, each address once), `from` is the sender address; `contentHash` is the key an import of the message
  would get.
- **Send window:** of the queued mails of a mailbox at most `sendWindow` (from 1 to 1000, default
  10; else `mail.bad_send_window` when the mailbox is written) are in its window (`inWindow`);
  only those are in the filters of the drone, the others wait queued with `inWindow` `false`.
  Every mail in the window occupies a place, also one waiting for its `retryAfter`, so the window
  never holds more than `sendWindow` mails.
  - Every report of the drone (`sent`: sent, failed or retry) takes the mail out of the window. A
    retried mail goes to the back of the queue (`queuedAt` becomes the time of the report;
    `retryAfter` and `sendAttempts` stay), so a mail to an unreachable domain rotates instead of
    blocking the others.
  - A mail may wait for its `retryAfter` inside the window ("parked", in `needsSend` until it is
    due) only while fewer than half the window (at least one) is parked in that mailbox: then a
    retried mail takes a place still free after the waiting mails at once (in a quiet mailbox it
    is back in the same report), and a waiting mail whose `retryAfter` lies ahead is moved in.
    Otherwise it waits outside. So retried mails hold at most half the places and fresh mails still
    get in; with a window of 1 its one place may be parked, and that mailbox then waits up to the
    retry wait. Parked mails are reported again when due, and every report fills the window.
  - The window is filled, the oldest waiting mails first, whenever mails are queued (`send`,
    `sendRendered`: waiting mails first, then the new ones; `send` returns `inWindow`), when the
    drone reports one, when a campaign is cancelled or resumed, and when the mailbox's `sendWindow` is
    written (hook `fillWindow`). A place
    freed by deleting a mail of the window is filled by the next of these in that mailbox: any
    sending in the mailbox repairs the window.
  - "Oldest" is by `queuedAt`. The kernel's queries are ordered by id, so the module narrows: one
    page (100) of waiting mails gives a cut-off, the `n`-th oldest `queuedAt` in it, and the mails
    queued before it are read again until they fit in one page (at most 4 rounds; past that the
    oldest of the last page are taken). Mails passed over (see below) are left out by a further
    query. One fill reads at most 10 mailings; when they are used up, new mails enter anyway, so
    stopped campaigns at the head of the queue never stall the mailbox (waiting mails behind more
    than 10 stopped campaigns wait until those are approved again or cancelled). The counts of the
    window and of its parked mails read at most as many mails as the window holds (plus the mails
    leaving in the same call). So the reads of one fill stay bounded however many mails wait.
  - Waiting mails of a campaign move in only while its `mail:Campaign` is neither paused nor
    cancelled (`pauseCampaign`, `cancelCampaign`) and its mailing (read as the module's carrier)
    is `approved`: they stay out (and are passed over) until it is resumed or the mails are
    cancelled. A mailing the carrier cannot read (no read right, or gone) holds nothing back; the
    module's carrier holds no right on the mailing module's types, so in practice the mailing
    module pauses and resumes a campaign through `pauseCampaign` and `resumeCampaign`.
  - Every object an operation reads or writes costs time, and an operation must end within its
    time limit. So one fill moves at most 10 waiting mails into the window; a window enlarged by
    much fills over the following events in the mailbox, and mails queued meanwhile wait behind
    the ones still waiting (also when more waiting mails may move in than one fill reads).
  - It is a soft limit: the count is not locked, so orders at the same moment may put a few more
    mails into the window than it holds.
  - So one large mailing cannot fill the drone's work list, and the mails of other mailboxes go on.
    The drone needs no change: it still follows `needsSend` and `readyToSend`, and a mail moved
    into the window raises the same event as a newly queued one.
  - `inWindow` and `queueMailbox` (the mailbox, so the window can be counted by a query) are
    written only by the module (`mail.module_only`). Mails queued before 0.12 have no `inWindow`:
    they count as in the window for the filters (they are sent as before) but occupy no place, and
    once the drone reports on one it is handled like any other; nothing needs to be migrated.
- The drone learns of queued mails through events of the filter `needsSend` (`sendStatus =
  'queued'` and in the window) and takes them from the filter `readyToSend` (queued and not waiting after a `retry`;
  it uses `now()`, so it serves no events and is polled), taking them
  by lock (`POST /v1/locks` with the filter), reads each with `sendJob` (or `_content` and the
  attributes directly), sends the message unchanged (envelope from the sender address, recipients
  from `recipients` as `send` fixed them, so later edits of `to`, `cc` and `bcc` do not change
  who gets the message) and calls `sent`. `sendJob` gives `rcpt` without repeated addresses
  (from `to`, `cc` and `bcc` for a mail queued without `recipients`); `messageId` is `null` when the mail has none.
- `sent` takes a mail that is `queued` (else `mail.not_queued`; a mail cancelled while the drone
  held it takes only `sent`/`done`, because it went out, and stays `cancelled` on `failed` or
  `retry`): status `sent` (or `done`) makes it `sent` and
  sets `sentAt` (`at`, the time of sending, default now), `failed` ends the sending (a new `send` builds a new message
  with a new `Message-ID` and queues it again), `retry` keeps it queued and sets `retryAfter` (1, 5, 15, then 60 minutes after the report as the
  module receives it, not after `at`, by the number of reports), so it leaves `readyToSend` until then. Every report adds one to
  `sendAttempts` (except a `retry` with `errorId: "mail.campaign_paused"` (or an `error` starting with it) while the campaign is paused,
  which is no try: one minute, nothing counted, no `sendError`) and may set `sendError` and `smtpResponse` (one line, at most 2000 bytes); values
  of earlier reports stay until a report gives new ones, except that `sent` and `failed` clear `retryAfter` and `sent`
  clears a `sendError` and `smtpResponse` it does not give. The report is written by the carrier
  `system` after checking, in this order, that the mail is readable (else `mail.not_dispatcher`), is a mail, is `queued` (else `mail.not_queued`), lies in the work room
  `mail-work/smtp` (else `mail.not_waiting`) and that the caller may create the marker `mail:Report` in its work room (else `mail.not_dispatcher`),
  which only the sending drone's profile `mail-smtp:dispatcher` gives, in its work room; a sender does not hold it. The write expects the version of the
  mail that was checked: when two drones report the same mail (for example after a lock expired),
  the later report fails with `version.changed` and counts nothing. A drone that gets
  `version.changed` repeats its report, which is then checked against the new state: it gives
  `mail.not_queued` (nothing left to report) only when the earlier report ended the sending;
  after an earlier `retry` it is taken and counted like any report.
- A module that only sends from a mailbox (for example with `compose`) needs to read it: the
  profile `mailboxUser` gives exactly that (letterheads, series of `tpl`, are read with
  `tpl:user` at their room, by default `letterheads` below `tpl`).
- `sendRate` of the mailbox (mails per minute, default 30) comes with every `sendJob`; the drone
  keeps it. A value outside 1 to 600 or not a whole number is refused when the mailbox is written
  (`mail.bad_send_rate`).
- Addresses are ASCII (`name@example.org`); internationalized addresses are not supported yet.
- Limits: at most 100 addresses in `to`, `cc` and `bcc` together, at most 50 attachments given to
  `draft` or `compose` (`mail.too_many_parts`), and a message of at most 16 MiB
  (`mail.too_large`).

**Forwarding:** `forward` makes a new draft from a mail the caller reads, in the mailbox of that
mail unless `mailbox` is given (the caller needs the rights `draft` needs). The subject is the
mail's subject with `subjectPrefix` (at most 20 characters) in front, once: a subject that
already starts with it (case ignored, followed by `:`, a space or nothing) stays. The text (`md`)
is `additionalText` (Markdown as given; plain text escaped so that it reads as written once
rendered; HTML converted to Markdown), then a header block
(`---------- Forwarded message ----------`, `From`, `Date`, `Subject`, `To`, `Cc` of the mail, as
written), then the mail's text quoted with `> ` (its `md`, else its `txt` escaped). The draft names
the attachments of the mail in `forwarded`, the same objects, not copies, and the mails attached to
it (its nested mails); inline images of the HTML body (with a Content-ID) stay out. At most 50
(`mail.too_many_parts`); an attachment the caller cannot read gives `mail.forward_unreadable`, one
without a file `mail.no_content`. With `asAttachment` the text is only `additionalText`, and
`forwarded` names the mail itself (it needs its original, `mail.no_content` otherwise; the original
goes unchanged, with a `Bcc` header if it had one). Images in the quoted text become their
alternative text, so a quote never names an image the message cannot carry. A forward starts no thread (no
`In-Reply-To`). At least one of `to`, `cc` and `bcc` is needed, as for `draft`.
- When the draft is sent or deposited, each object in `forwarded` is read in the identity of the
  account that calls `send` or `depositPreview` (`mail.forward_unreadable` when it cannot be read or
  holds no file): a mail goes along unchanged as a file named after its subject with `.eml`, of
  type `message/rfc822`; any other document goes with its file. The builder writes a
  `message/rfc822` file (or one named `.eml`) as a message part in 7bit when it is ASCII with
  short lines, as RFC 2046 wants it, else as `application/octet-stream` in base64, so that no relay
  has to re-encode it.
- The objects are read when the message is built, not copied at `forward`: an object changed or
  deleted meanwhile goes as it is then, or gives `mail.forward_unreadable`.
- `forwarded` can be edited like other attributes of a draft, but every write of it is checked in
  the writer's identity (hook `checkForwarded` before every create and update of a mail): the
  writer must read every object named (`mail.forward_unreadable`), each must hold a file
  (`mail.no_content`), at most 50 (`mail.too_many_parts`). So nobody can hand a draft objects that
  only a later sender may read.

**Building:** every message the module writes (`send`, `depositPreview`, `compose`, `reply`, and the
items of `sendRendered`) is built in one place with the `compose` feature of `i3cm-text`. The text
is Markdown, taken literally (no placeholders): raw HTML in it is escaped, a single line break is a
line break. The result is `multipart/alternative` with a text part and an HTML part (text first),
`multipart/related` inside when the HTML has images, and `multipart/mixed` around it with
attachments. Without a letterhead images stay links: an image needs an absolute `http(s)` URL,
else the build fails (`mail.compose_failed`). With a letterhead images are embedded as `cid:` parts
from the letterhead's files (also local images in CSS `url()`), with content ids unique per mail
(`img1.<seed>@<domain>`), and a remote reference is `mail.remote_image`. Any other refusal of the
builder (for example an image of an unsupported type) is `mail.compose_failed` with the builder's
text as `description` and its kind (`Missing`, `Template`, `Content`, `Asset`, `Limit`, `Field`)
in `params.kind`. What the builder removed from the HTML or would warn an author about comes
back from `depositPreview` as `warnings` (strings). The module still makes `Message-ID` and `Date`,
and cleans addresses and header values before building; `Bcc` is written only into a deposited
draft, and `X-I3cm-Deposit-Id` is a header of its own.

**Letterheads:** a letterhead is a template series of the module `tpl` (`tpl:Template`, `kind`
`letterhead`; or of kind `other` carrying the mark `mail:LetterheadSeries`, as series made before
`tpl` 0.5.0-alpha.3 do); it lies in the room `tpl` or a room below it (series brought over from
earlier versions lie in `letterheads` below `tpl`). Whoever builds a mail in it reads it with
`tpl:user` at its room.
Each published edition (`tpl:Edition`) holds the frame of the HTML part as its content (the file,
`text/html`), which must contain `{{ content }}`, where the text goes. Its asset named
`letterhead.txt`, when there is one, is the frame of the text part and must contain it too (without
it the text part is the text alone). A frame takes no other values. Images, stylesheets and fonts
the frame (or the text) names are the other assets of the edition (`tpl:Asset`, `role` `asset`;
assets with `role` `attachment` are not used), found by their `name` (`logo.png`, `css/site.css`;
`./a.png` and `a.png` are the same); stylesheets are inlined. SVG images are not supported (use PNG
or JPEG): a frame that uses one, an inline `data:image/svg+xml` URL in it (escaped or not) or an
SVG asset makes the build fail with `mail.bad_letterhead`, and a draft whose text names one fails
with `mail.compose_failed`. At most 100 files. The edition's technique (`engine`, `output`) is what
`tpl` requires of every edition (`typst` and `pdf` for series brought over); no drone renders a
letterhead, the module builds the message itself.

Authors keep a letterhead with the rights and operations of `tpl` (`tpl:author`: `draft`,
`publish`, `retire`, …); a series of kind `letterhead` needs nothing else. The mark
(`mail:letterheadEditor`, kept for series of kind `other`) has no attributes, so an author
attaches it as it is; the hooks of `tpl` do not look at it. Nobody but the module takes it off (a
letterhead ends with `tpl:retire`), and deleting a series that carries it needs
`delete@tpl:Template` on it; a series in use by a draft or a mail not frozen yet is not deleted
(`object.referenced`): retire it. The mark goes only onto a series of kind `other` or `letterhead`, and the one who attaches it must see the series
(`letterheadEditor` together with `tpl:user` or `tpl:author` at its room).
A draft points to its letterhead through `letterheadSeries`. The hook `checkLetterheadSeries` lets
it point only to a letterhead series (kind `letterhead`, or kind `other` with the mark), has an edition in force (`current`), is not
retired, and that the writer may read (`read@tpl:Template`, asked first; a series the writer
cannot read gets only "cannot be read", whatever it is); only a draft can get one
(`mail.not_a_draft`, at the end of the order). `send` and `depositPreview` build the message in the
edition in force: the caller must read the series (`read@tpl:Template`); whether it is a series
and which edition is in force the module reads as its carrier (a sender need not see the mark; a
series whose kind was changed to another is no letterhead any more), the edition, its content and assets in the caller's identity;
`send` records that edition in
`letterheadEdition` (written only by the module), and a mail built again after a failure is built
in the same edition while it points to that series (a published edition is frozen and never
changes; one the caller cannot read is an error, not a reason to take another). So a failed mail
sent again keeps the edition it was first built in; to send in a newer edition, make a new
draft. Retiring a series (`tpl:retire`) stops new drafts from pointing to it; drafts already
linked are still built in it. They give `mail.bad_letterhead` when the series or one of its parts
cannot be read (naming the right that is missing, `tpl:user`, but not the series; also when the
caller's view leaves the reference
out: the module looks as its carrier, and never builds such a draft without its frame), when it is no letterhead or has no edition in force, when the
frame cannot be used (no slot, values other than `content`, a remote reference: an image,
stylesheet or CSS `url(…)` on the web), or when two of its files have the same name. The link to
the series ends when the mail is reported sent or freezes; `letterheadEdition` stays. Whoever may
publish a letterhead's editions decides what every mail framed by it shows.

Letterheads of earlier versions (`mail:Letterhead` with its `mail:LetterheadFile`s) are kept for
the stock: `prepareStock` makes a series of each (phase `letterheads`), records it at the
letterhead (`convertedTo`, written only by the module) and moves the drafts to it (phase
`letterheadDrafts`; a draft whose series was retired, lost its mark or its edition in force
meanwhile keeps its letterhead and counts in `failed`); a mail that still points to one (sent, or placed for sending) is built
in it as before. Nobody but the module writes them any more; `checkLetterhead` still checks every
write.

**Mailings:** `sendRendered` is deprecated for campaigns, where `compose` with `original` replaces
it; for short mails of a module without a mailing it stays supported until an equivalent that
reports errors per item exists. `sendRendered` queues mails whose parts were rendered elsewhere
(for example by a mailing module), one per item, from the mailbox's sender address with `fromName` and `replyTo`. The
caller must read the mailbox and may create mails in its room (asked at the room,
`may(room, "create@mail:Mail")`, which answers as an order creating there would, so the room object
itself need not be readable; asked beside the mailbox it would mean every room the mailbox lies in,
its work room too; else `mail.not_sender`); without `campaign` it must also hold the marker of
sending at that room (`create@mail:SendRight`, profile `sender`, else `mail.not_sender`; unlike
`send`, `mail-private` does not count for a connection mailbox): with a campaign the approved
mailing names who sends it. The mails are then
written by the carrier `system`.
Each item has recipients (as for `draft`, at least one, at most 100; Bcc goes into the envelope,
not into the message), a `subject` and `parts`: `text` (required), `html`? and `images`? (at most
100; `cid` as the HTML names it, `filename`, `mediaType`, `data` as base64; images need `html`).
`headers` (at most 20, for example `List-Unsubscribe`; names of letters, digits and `-`, not the
ones the builder writes, not `Content-…`, not `X-I3cm-Deposit-Id`, values of one line (a line break or other control character is refused, never folded), else
`mail.bad_params` naming the header) and the documents in `attachments` (read in the caller's
identity, as for `compose`) go with every item. An item may bring up to 5 headers of its own
(`items[].headers`, for example its own `List-Unsubscribe`; the same rules), written after those of
the call; an item header replaces a call header of the same name (case-insensitive), so one
message takes at most 25. A wrong header of an item is an error of that item. Each
result names the `messageId` of the mail, also for a key queued before. At most 50 items per call, and limits of size checked
before anything is built. The size of an item is the sum of the base64 lengths `4 × ceil(n / 3)`
of its `html` and its `text` (`n` their UTF-8 bytes), of each of its images (`n` the decoded
bytes) and of each attachment of the call (`n` its bytes); headers do not count. An item larger
than 2 097 152 is an error of that item only (`mail.item_too_large`); when the items not larger
than that are together larger than 2 097 152, the whole call fails with `mail.too_many_items`.
Attachments count once per item: 50 items with one attachment of 100 KB come to 50 × 136 536 =
6.8 MB, too much for one call; send such mailings in batches of about 10 items, or link the file. Callers send
batches of at most 50 items and 2 MB; on a timeout or a kernel error they repeat the same batch
with the same keys (keys already queued come back as `existing`), and halve the batch after two
failures.
- One call is one transaction. First every item is checked and built; an item that fails (bad
  address, missing subject, bad parts, a refusal of the builder, a key twice) gives `{"error"}` with
  the error object at its place and is left out. Then all other mails are created in one order;
  a refusal of the kernel there fails the whole call and nothing is queued.
- Each mail lies in the room of the mailbox: stored as its content with its header data and texts,
  `sendStatus` `queued`, folder `Sent`, `recipients` fixed, `prerendered`. `sendJob` hands that
  stored message to the drone, without a copy for the IMAP sent folder; such mails carry
  `archive: false` and get no archive PDF. After a failure `send` queues the stored message again.
- `key` (printable ASCII without quotes, at most 200 characters; required with `campaign`) makes a
  repeated call safe: a mail of the same campaign (or of none) with the same key from the same
  mailbox is not queued again; its id comes back with `"existing": true` and its `sendStatus`,
  whatever that is. A key whose mail `failed` stays taken: call `send` on that id to send it again
  as it is, or give a new key to send changed data. A key whose mail was `cancelled` also comes
  back as `existing` (with `sendStatus` `cancelled`) and cannot be queued again: give a new key. `campaignSlot` (`<campaign>|<key>`) is
  looked up per mailbox. Calls into one mailbox are serialised: the order expects the mailbox's
  version and counts up its `queueSeq` (written only by the module), so of two calls at the same
  moment the later one fails with `version.changed`; called again, it finds the keys the first one
  queued as `existing`.
  Each message is uploaded as soon as it is built, so a call holds handles, not 50 messages. When
  the call then fails, those uploads are not used and stay until the kernel cleans up unused
  uploads.
- With `campaign` (the id of a mailing) the mailing is read in the caller's identity. The contract
  with the mailing module: an object of type `massmail:Mailing` with the string attribute `status`
  and the string attribute `dispatcher` holding the account id of the account that sends it, and a
  reference `mailbox` to the mailbox it is sent from. It must be `approved` (a mailing without `status`, of
  mailing modules from 0.4, is asked no approval: the mailing module checks it itself), name the caller's
  account and point to the mailbox of the call, else nothing is sent and the call fails with
  `mail.campaign_not_released`, also when the caller cannot read it or no mailing module is
  installed. Each mail then records the id in `campaign` and the item's key in `campaignKey`, and
  points to the campaign of the mailing from the mailbox (`campaignRef`, a `mail:Campaign`), which
  the first mails create. Into a cancelled campaign nothing is queued
  (`mail.campaign_cancelled`); the mails of a paused one are queued and wait outside the window.
- `pauseCampaign {mailbox, campaign}` and `resumeCampaign {mailbox, campaign}` set and end `paused`
  of the campaign and change nothing else. The caller may create mails in the room of the mailbox
  (else `mail.not_sender`) and is the mailing's `dispatcher` (read in the caller's identity) or may
  send from the mailbox (`create@mail:SendRight`, profile `sender`), else
  `mail.not_campaign_dispatcher`. `pauseCampaign` creates the campaign when there is none (mails
  queued before 0.16): when a mail of the mailing was queued from the mailbox, or for the
  dispatcher at the mailbox the mailing points to (another mailbox: `mail.campaign_not_released`);
  else it answers `changed: false`. While paused, its waiting mails stay out of
  the send window, the drone's `readyToSend` offers none of its mails, and `sendJob` refuses them
  (`mail.campaign_paused`, 409; the drone releases its lock and reports the mail `sent {status: "retry", errorId: "mail.campaign_paused"}` (or an `error` that starts with that id), which takes it out of the send window without counting an attempt (`sendAttempts` stays, `retryAfter` one minute ahead without escalating, as `params.retryAfter` names); it waits outside the window until the campaign is resumed; this also holds for mails queued before 0.16, which `readyToSend` still offers). A queued mail of a cancelled campaign is not offered either; `sendJob` refuses it with `mail.campaign_cancelled` and the drone drops the mail without a report; it stays for `cancelCampaign` to take out. Mails already in the window take no place while it is paused (they are not offered), so other mails still enter; after `resumeCampaign` they count again, and the window may hold more than `sendWindow` mails until enough of them are sent. `resumeCampaign`
  fills the window at once. A campaign created at the same moment by another call fails the call
  with `mail.campaign_busy` (409): call again.
- `deleteCampaign {mailbox, campaign}` first releases the cancelled mails of the campaign that
  were in the send window when cancelled (they stay protected while the drone may hold them, and
  nothing else ends that): as the carrier it writes them `inWindow: false`, 50 per call, and
  answers `{deleted: false, released, more: true}` while more are left; a mail the drone still
  holds fails the call (`lock.held`), call again later. Then it deletes the campaign once no open
  (neither frozen nor cancelled) mail of it is left, sent ones included: until then
  `mail.campaign_in_use` (409) names how many (`open`, read up to 100, `more`; `sent` of them sent; `failed` of them failed;
  `until`, the end of their last waiting period, still always `null`: sent mails now wait for
  bounces before they freeze, see Freezing). After a
  cancel: `cancelCampaign` and then `deleteCampaign` while `more`; the cancelled mails, released,
  can then be deleted by the mailing module (their links end with the campaign or with them). A
  sent mail leaves its campaign when it freezes. Only the module links or unlinks `campaignRef`. Rights
  as for `pauseCampaign`. A cancelled campaign stays until it is deleted.
- `cancelCampaign {mailbox, campaign}` stops a campaign: its mails from the mailbox that are still
  `queued` become `cancelled`. The caller may create mails in the room of the mailbox (as for
  `sendRendered`, else `mail.not_sender`) and must be the mailing's `dispatcher` (read in the
  caller's identity; the mailing's status does not matter), or the mailing (read in the caller's
  identity, else as the module's carrier; a mailing neither can read does not count) must be
  `cancelled`, so an author who cancels a mailing after handing it over can stop its
  queued mails; else `mail.not_campaign_dispatcher`. Who is not the dispatcher also needs the
  right to send from the mailbox (`create@mail:SendRight` at its room, profile `sender`, else
  `mail.not_sender`). Once the campaign is cancelled (the first call marks its `mail:Campaign`
  `cancelled`), a sender of the mailbox may go on as for a cancelled mailing. Mails of a mailing that is not `approved`
  no longer move into the send window anyway, also before anyone calls `cancelCampaign`. One call writes at most 50 mails (the
  cancelled ones and the waiting mails moving into freed places, so that the call ends well within the
  time limit of an operation), the ones in the send window (and mails queued before the window) first, and answers `{"cancelled", "more"}`: the caller repeats until
  `more` is `false`. The write expects the versions the query read: a mail changed
  meanwhile (reported, retried) fails the call with `version.changed`; repeat it. Cancelled mails leave the send window (waiting mails of other
  campaigns, or of none, take their places; none of the cancelled campaign), are not sent again
  (`send` gives `mail.not_a_draft`, `sendJob` `mail.not_queued`) and get no archive PDF. Up to
  `sendWindow` mails the drone had already taken (those cancelled while in the window, or queued
  before it) may still
  go out: their `sent` report is recorded; any other report on them, and any report on a mail
  cancelled while it waited, is `mail.not_queued`. Only the module sets or ends
  `cancelled` (`mail.module_only`).

**Import:** give either `mailbox` or `room`, and either `upload` or `base64`, not both. With
`mailbox` the mail goes to the room of the mailbox and points to it; with `room` it has no mailbox.
Into a mailbox that is a channel of `dms` (see Inbound channels) the caller must be allowed to
deliver into it: the module asks `dms:mayIngest` in the caller's identity, which checks that the
caller may create mails and attachments in every room of the channel's `ingestRooms`; no read right
is needed, so an importer may be blind. Into a mailbox not yet adopted the caller must read the
mailbox and be allowed to create mails and attachments in its room (`may(room, "create@mail:Mail")`
and `create@mail:MailAttachment`, at the room the mailbox points to, else the room it lies in apart
from the work rooms; profile `importer` or `fetcher`); for a mailbox of a mailbox connection, whose
room lies below the connection's room outside `mail`, the right at its room or at `mail-private`
(the rooms its mails go to) suffices. `addSource` and `send` ask the same way. Asked beside the mailbox, the kernel would
answer for every room the mailbox lies in, also the work room of the depositing drone, where an
importer holds no right. A refused caller who reads the
mailbox gets `mail.not_importer`, any other `mail.not_a_mailbox`, as for an unknown id. Rights come
before the state: a `paused` channel answers `dms.channel_paused`, a `retired` one
`dms.channel_retired` (both 409, the error ids of the `import` of `dms`, so a client reads the same
classes: `wait` and `stop`). The module then searches duplicates and writes the mail as
its carrier `system`, so a fetching drone stores mails without reading any. The attachments and
nested mails are then taken out of the room they were created in: they are parts of their mail,
lie only where it lies and follow it when it moves. The mails of a mailbox of a mailbox connection
are created in `mail-private` and placed in the mailbox's room. Imports into one mailbox are not
serialised: two imports of the same mail at the same moment can both be stored. With `room`
the import runs in the caller's identity and needs `create` on `mail:Mail`, `mail:MailAttachment`
and `dms:Document` there.
`filename` names the original (default `mail.eml`); `folder` and `flags` (a list of strings) come
from the importer and are cleaned: each value on one line and at most 2000 characters, empty
entries dropped, at most 500 flags. A message with neither a `Received` nor a `Date` field and no
`receivedAt` is taken with the time of its import (warning `mail.no_date`). The mail, its attachments and nested mails are written in one
order: all or nothing. In the result, `mail` is the id of the imported mail, `attachments` the ids
of its own attachments, `embedded` the ids of all nested mails over all levels, `duplicateOf` the id
of the original in another room or `null`, and `warnings` a list of
`{"error_id", "params": {"detail"}}`.

**Rooms:** rights act at rooms, and an object may lie in several rooms. The module declares, directly
below the root room (the `/` is part of the name): `mail` (the mailbox rooms below it, and every
mail, attachment, deposit and archive PDF of the mailboxes below it), `mail-private` (the mailboxes of mailbox connections and
their mails; no profile of a person names it, so a `reader`, `drafter` or `sender` at `mail` does not read
them), and the work rooms `mail-work/smtp`, `mail-work/imap-proposal`, `mail-work/tnef` and
`mail-work/archive` (the last two are no longer used: the orders of the inbox and the archive need
no work room, and objects earlier versions put there leave with `upgradeStock`). While the sending
or depositing drone has work on an object, the object lies in its work room as well:
- `placeWork` (filter hooks on entering and leaving): a mail in `reportable` or `sendWork` lies in
  `mail-work/smtp`, a queued deposit in the work room of its
  `way`, and a mailbox the depositing drone reaches (`reachedOverImap`) in
  `mail-work/imap-proposal`; leaving the filter takes it out again.
- `followMailbox` (hook after linking `mailbox` of a mail): the mail lies in the room of
  its mailbox. Linked to a mailbox of a mailbox connection, it is placed in the mailbox's room and
  in `mail-private` and taken out of `mail`; linked to a mailbox below `mail`, it is placed in the
  mailbox's room and taken out of `mail` and `mail-private`; a `link` naming an existing mail by
  its id also takes it out of the room of its former mailbox. An unlink moves nothing: a mail without a mailbox stays where
  it lies. To move a draft to another mailbox, send one `link` with `"replace": true`, or an
  `unlink` at `mailbox` followed by the `link` in one order (the end holds one target, and a second
  `link` alone is refused with `cardinality.violated`). Attachments follow
  their mail as its parts. Known limitation: attachments stored by earlier versions keep their own
  placement in the room they were created in as well, since the kernel's view does not show which
  placements of an object are its own and a wrong remove would abort the order; whoever reads that
  room still reads these attachments after their mail has moved. The loose objects of `dms` (page images, unpacked parts) of a
  moved mail's attachments follow it: the module calls `dms:alignRooms` for them afterwards.
- `setup` (lifecycle hooks `activate` and `upgrade`) does no work over the stock but the phase
  `roomKinds` (the rooms of mailboxes made before 0.22 get the room kind, at most 50 per section;
  from 0.23.1 a room protected against writing is passed over and counted, from 0.24.0 reported
  in the hook's `report` and given its kind by `prepareStock` once the protection is lifted) and the tenant's key
  of the sealed cursors (the kernel runs each section as one order within 10 s and holds the
  module back until it succeeds); it answers `{"linked": 0, "created": 0, "skipped": [], "more",
  "state"?, "roomKinds", "protectedRooms", "pendingMailboxRooms", "pendingChannels",
  "cursorKey"?}`, with `more: true` and `state` only after progress while mailboxes are left; `pendingMailboxRooms` true when a mailbox without a
  `room` and without a connection is left for the phase `mailboxRooms` of `prepareStock`,
  `pendingChannels` true when a mailbox with a room is no channel of `dms` yet (phase `channel`).
- `prepareStock {limit?, after?}` brings what earlier versions stored into these rooms, as the
  hooks would have, in the phases `mailboxRooms` (mailboxes without a room: linked to the room
  `createMailbox` made with it, or a new room below `mail`, the mailbox moved out of the room it
  lay in, never out of a work room; mailboxes of connections are skipped; a mailbox outside `mail`
  is reported as failed (`mail.mailbox_outside_module`, `reason` `outside_module_room`); one
  that cannot be read, or that `dms:adoptChannel` would refuse, is reported in `failed` and
  `firstFailure` and the phase goes on),
  `mailboxes`, `rooms` (mails into the room of their mailbox, those of connection mailboxes into
  `mail-private` as well; at most 50 mails per call; the loose `dms` objects of their attachments follow
  them), `smtp`, `ways` (sets `way` at deposits), `deposits` and `recheck` (for each mail of
  `recheckStock` without a re-check: an open mail gets `mail:RecheckOrder`, a frozen one a
  `mail:Recheck`, see Large mails): at most
  `limit` objects (default 50, at most 200) per call; it answers `{"phase", "done", "skipped",
  "next"}`; call it again with `after` set to `next` until `next` is `null`. It touches only objects
  of mailboxes the caller may write (`write@mail:Mailbox`; the tenant administrator may write all;
  others count in `skipped`) and never readers. Running it again changes nothing.
- Reports on an order (`beginAttempt`, `recordAttempt`, `storeArchivePdf`, `addTnefParts`,
  `cutMail`, `failCut`, `recheckMail`) are taken from a caller who may write the order's type at
  the object (the right its profile gives it to lock the order); failed attempts go to the kernel.
  Reports of the depositing drone (`deposited`, `draftsFolderFound`) and on mails queued by earlier
  versions (`sent`) are taken only for an object that lies in the work
  room (`mail.not_waiting` otherwise) and from a caller who may create the marker type `mail:Report`
  at the object, which a drone or worker holds in its work room only. `may` is asked at the object,
  not at the work room: the room object lies in the root room, which a drone assigned without a
  room does not read. A drafter who may write the object does not hold the marker.

**Mailboxes:** `createMailbox` creates the mailbox in the caller's identity (the caller needs
`create` on `mail:Mailbox`, profile `mailboxAdmin`) and, as the carrier `system`, a room with the
name of the mailbox below `parent` (`mail` or a room below it, else `mail.bad_parent`); the mailbox
is moved into that room and points to it (`room`). The room is of the room kind `mail:mailbox`
(from 0.22): who holds one of its seats `informed`, `handler`, `responsible` or `owner` reads what lies
in it, and the mailbox's `readers` are derived from the seats. `readers` given to `createMailbox`
are seated on `informed` in the caller's name where the caller may; the answer's `readers` names the
others (`notSeated`). The room of a deleted mailbox goes with it (the kernel ends its seats) in
the same order, but only when nothing can refuse its delete, since a refusal would abort the
delete of the mailbox: it stays, with its seats, when another group, assignment or membership lies
there, it lies outside `mail` and `mail-private`, or the kernel finds something in the way, and `prepareStock` lists it (phase
`leftRooms`). A mailbox the caller can
read with the same `server` and `account` is refused with `mail.mailbox_exists` (`params.existing`
names it). `readers` are ids of accounts or groups; an id named twice counts once.
A mailbox created before 0.7 does not point to its room yet; the
phase `mailboxRooms` of `prepareStock` links it or gives it a room after the upgrade, and
`linkMailboxRoom` (caller with write on the mailbox, profile `mailboxAdmin`) does so for a single
mailbox. `linkMailboxRoom` links only the room `createMailbox` made with
the mailbox. It refuses with `mail.no_room_of_its_own` when the mailbox lies in the module room
`mail`, when the room was made before the mailbox or more than 10 seconds after it (unless the
carrier `system` made it after the mailbox: the module gives existing mailboxes their rooms this
way), or when the room points to another mailbox; with `mail.room_shared` when another mailbox lies in the room; and with `mail.room_kind` when the room is not of the kind `mail:mailbox`.
These checks read as the carrier `system`, which reads every mailbox in the room tree, also those
the caller cannot read. Once linked, the readers read
what lies in the room and nothing else: mails of the mailbox kept in other rooms (imported with
`room`, or moved) are not read through the mailbox. A mail relinked to another mailbox moves into
that mailbox's room (`followMailbox`). When a mailbox is linked to another room (`linkMailboxRoom`), its mails follow it out of the rooms it lay in before (rooms the module made that no mailbox points to now), with their attachments and the parts and images of `dms`; the phase `rooms` of `prepareStock` does the same for mails earlier versions left behind. A mailbox moved out of its room still
points to its old room, and its readers keep reading that room. Of the module's profiles only the
carrier may move a mailbox; tenant profiles should not grant `place` or `remove` on `mail:Mailbox`,
because whoever can move mailboxes can get one past the room checks: the rule that the room was made
with the mailbox compares creation times only, so an old mailbox moved into a room made within 10
seconds after it (and kept empty until then) passes them. For the same reason no type of another
module should bring `mail:Mailbox` along: the kernel runs no hook for types that come implied, so
attaching such a type to an existing, older object is not refused and the object may pass as made
with a room. These rules hold however the link is made; the module's check does not depend on
the kernel's own checks of room links. So at the end of every
order that creates a mailbox or links or unlinks one at `room`, the module checks the end state as
`system`, together with every room the order linked the mailbox to (the kernel's view shows only
ends its reader can read). Linking a mailbox to another room is refused even if the same order
unlinks it again. The mailbox must lie in the room it points to (besides, perhaps, a work room) and
point to one room only, and that room must pass the checks
of `linkMailboxRoom`; a room the order linked whose room object `system` cannot read (it lies
outside the room tree) fails as well. Otherwise the whole order is refused, mostly with
`mail.no_room_of_its_own` or `mail.room_shared`. A mailbox in a room outside the room tree (a room
without `parent`, or below a room without `parent`) cannot be checked, so an order that links it at
`room` is refused, and so is `createMailbox` below such a room. Hanging a room into the tree runs no
check: before doing so, unlink any mailbox in it that points to another room. The check looks
through all mailboxes of the room tree; in a tenant with more than 5000 mailboxes it cannot finish,
and such orders, `createMailbox` included, fail with `mail.too_many_mailboxes`. The checks hold
for whoever starts such an order; one who cannot read the mailbox (a person whose own mailbox, or
the owner of a connection whose mailbox, the carrier makes before the operation hands on the
rights) gets the same error ids, without the rooms or mailboxes involved.
Attaching `mail:Mailbox` to an existing object is refused with `mail.no_attach`, since that object's
age says nothing about its room. The check runs only as a hook (`checkMailboxRoom` is declared
`hookOnly`; a request for it is refused with `module.hook_only`). Links
made while mail was not active in the tenant were never checked; for a mailbox that lies in a room
of its own, `linkMailboxRoom` ends them and links that room, otherwise unlink them by hand. If
another module's type with an end named `room` is attached to a mailbox, the check refuses when the
kernel cannot list all of that end.

**Reply:** `to` is `replyTo` of the mail, else `from`; addresses that do not fit a header line are
left out and reported in `warnings` as `{"error_id": "mail.address_dropped", "params":
{"address"}}`. `subject` gets `Re: ` in front unless it starts with `Re:` already. `inReplyTo` is the
`messageId` of the mail, or `null` when it has none; `references` are its `references`, followed by
its `messageId` unless that is already among them. Ids that do not fit a header line are left out.
`markdown` is
the start of the body: two empty lines and the line `On <date>, <sender> wrote:` (date and sender
escaped as Markdown); the text of the mail is not quoted. `eml` is the draft as a message built
like every other (see Building) with `To`, `Subject`, `In-Reply-To`, `References` and this body;
`From` is the sender address of the mail's mailbox; without one (no mailbox, an unreadable one,
one without sender address) it is `unknown@i3cm.invalid` and `warnings` say why; it is never taken
from the recipients. `Date` and `Message-ID` are those of the call.

**Header data** are kept as written in the message (encoded words decoded), on one line each:
`title` (the subject, or "(no subject)"), `subject`, `sender` (display name, else address), `from`
(the address in `From`, else in `Sender`), `to`, `cc`, `bcc`, `replyTo` (bare addresses only:
display names are dropped, the members of a group are listed one by one), `recipients` (`to`, `cc`
and `bcc` without duplicates), `sentAt`,
`dateAsWritten` (when `Date` cannot be read), `receivedAt` (from the importer, else the topmost
`Received`, else `Date`), `messageId`, `inReplyTo` (only the first id of `In-Reply-To`) and
`references` (all ids; ids are kept without angle brackets), `contentType`, `folder`, `flags` (a mail written here has the folder `Drafts`, then `Sent`). `documentDate` is the day the mail was sent, else the day it was
received (UTC). A line is cut at 2000 characters, a list at 500 entries. A nested mail gets the
`receivedAt` and the mailbox of the imported mail, and no `folder` or `flags`.

**Texts:** `md` is made from the HTML body (scripts, styles, frames, forms and embedded objects
dropped; links only with `http`, `https`, `mailto` or a resolved `cid:`, images only with `http`,
`https` or a resolved `cid:`), else it is the plain text. Images of the mail link to
`attachments/<file>/<file>`, the file of the attachment in the views. HTML larger than 2 MiB or
nested deeper than 256 elements is not converted; `md` is then the plain text. The module writes
no `mdplain`: `dms` cuts it from `md` whenever `md` is written. In the views, `mail.md` shows `md`, else the plain text; writing `mail.md` always writes
`md`.

**Duplicates:** `contentHash` is `mailv2:` and a SHA-256 over the parsed, normalised content
(Message-ID, subject, the address in `from`, the sorted `To` addresses, the date in UTC, the plain
text, the HTML without tags, and name, type, size and hash of every other part; header values and
bodies in lower case, whitespace collapsed in Message-ID, subject and bodies), so the same mail delivered on different routes gets the same key. A mail already stored in the
same room is refused with `mail.duplicate` (`params.existing` names only its id); one stored in
another room is imported and linked as `duplicateOf` to the original, the oldest mail with this key
that is not a duplicate itself. Into a mailbox the mail in the target room is looked for as the
carrier (only its id is named), so a fetching drone that reads no mails finds it too; originals in
other rooms are looked for only among the mails (`mail:Mail`) the caller can read, so no id of
another mail leaks (a fetcher gets no `duplicateOf`). Into a room given as `room`, both are looked
for among the mails the caller can read. The key is not declared unique per room, because a mail
also lies in work rooms, where mails of several mailboxes meet, and imports are not serialised: two
imports of the same mail running at the same moment are not caught, into the same mailbox or into
different ones (which may both miss the `duplicateOf` link). Nested mails have no `contentHash`; that of an attachment is `sha256:` and the
hash of its file, and does not count as a duplicate of a mail.

**Upload handles** (kernel world `i3cm:module@0.6.2` or later): the original given as `upload`
becomes the mail's content as it is; attachments are stored through new handles instead of base64.
Kernels from 0.12 call an upload's pickup ticket `ticket`: wherever an operation takes `upload` (the
original of `import`, the PDF of `storeArchivePdf`, the parts of `addTnefParts`, the attachments of
`draft`), it takes `ticket` as well; when an object gives both, `upload` counts.
**Large mails:** an importer hands in the original as an upload and the mailbox, nothing else,
whatever the size: the upload takes any size the kernel takes. An original the module cannot read
or cut itself (larger than 16 MiB, or more parts or deeper nesting than the limits below) is stored
**uncut**: the upload becomes its content as it is, its header data stay empty, it carries the
part `mail:CutRecord` (the work for the drone, on the mail itself: no work room, no queue), and
the answer has `"cut": "pending"` and
`"waiting": "cut"`. The cutting drone (profile `mail:cutter`) reads it outside the module and
reports header data, texts, attachments and nested mails (`cutJob`, `cutMail`, `failCut` for a
restart; [interfaces.md](docs/developer/interfaces.md)); failed attempts it reports to the kernel
(`fail` on `mail:CutRecord`, a processing type). With its last report the mail gets its key and is
settled like an imported one (it stays open and freezes later). Without `receivedAt` from the importer the uncut mail
holds the time of its import until the drone's report gives the topmost `Received`, else `Date`.
Until then views show it as being cut, `reply` and
`forward` refuse it (`mail.not_cut`) and it is not ready to freeze. A mail with the same original
in the same room is `mail.duplicate`; in another room the new mail points to it (`duplicateOf`).
An original given as `base64` larger than 16 MiB is refused (`mail.too_large`): only an upload can
be stored uncut.

*Transition:* importers of earlier versions cut mails over 16 MiB themselves and hand in `stripped`
(a copy with the bodies of the large parts left empty) and `parts`
(`[{"part": "2.1", "upload", "size", "sha256"}]`, the decoded large parts by MIME path). The module
still takes them, but they are not part of the contract for importers and will be removed.

**Re-check:** a mail read from a stripped copy is checked once against its real original by the
cutting drone. For an open mail the work is a `mail:RecheckOrder` at the mail: `import` attaches
it with such a mail (the answer names the mail in `recheck`). For a frozen mail it is a
`mail:Recheck` beside the mail (a frozen mail takes no new part): `prepareStock` (phase
`recheck`) makes the work for every mail earlier versions may have stored that way, an order for
an open mail and a re-check for a frozen one, and `recheckJob` on a frozen mail without one makes
it. Nothing on a mail
says it came from a stripped copy; an importer used one only for an original over 16 MiB, so the
phase takes the top mails with an original over 16 MiB that are cut, not sent and no replacement
(filter `recheckStock`), and leaves out those with a re-check. Mails of that size the drone cut
itself are re-checked as well, and match. The drone takes the work from `readyToRecheck` (orders)
and `needsRecheckStock` (re-checks of frozen mails), reports with `recheckJob` and `recheckMail`,
and reports failed attempts to the kernel ([interfaces.md](docs/developer/interfaces.md)): a match
closes the re-check (or detaches the order); a difference stores
the same original again as a new uncut mail that `replaces` the old one (which stays as it is)
and is cut like any other; `recheckDiffers` lists those re-checks.

**Limits** of the module's own reading: at most 100 objects (attachments, inline parts and nested
mails) and 20 nested mails per import, nesting depth 3 (deeper mails stay `.eml` attachments, with
the warning `mail.depth_exceeded`), fewer than 400 MIME parts. A message beyond these limits, or one
the module cannot read at all, is not refused: it is stored uncut for the cutting drone, whose
limits are higher (a cut whose failure hangs stays visible in the filter `waitingForCut` and in the administrators' failure list); an
original given as `base64` first gets an upload of its own. File names are reduced to
their last path part, cleaned and at most 200 bytes; a part without a usable name is called
`attachment-<n>.<extension>`, and a name that occurs twice in one mail gets `_2`, `_3`, … before
the extension.

**Freezing:** a received or sent mail is a record. The module freezes it, so that its original,
header data, texts `txt` and `html`, attachments and nested mails can no longer be changed or
deleted, by anyone (the kernel refuses with `object.frozen`). Derived texts (`md`, `mdplain`) stay
writable: the workers of `dms` write them at frozen attachments with their own profiles. Mails
freeze last, once their work is done:
- `import` stores a mail open (`frozen: false`) and gives it its work in the same order:
  `mail:Imported` (where it came from), `mail:TnefOrder` at each TNEF attachment
  (`waiting: "tnef"`), `mail:RecheckOrder` for a stripped copy (`waiting: "recheck"`), and, when
  nothing else is pending, `mail:ArchiveOrder` (`waiting: "archive"`) unless `archive` is `false`
  or an archive PDF came along (`waiting: null`). Every folder freezes, `Trash`, `Drafts` and
  `Junk` included: the folder exempts nothing. A mailbox room in which the module's carrier may not freeze refuses the import
  as a whole (`mail.cannot_freeze`). Any error, the kernel's 10 s limit included, aborts the whole
  import: nothing partial remains.
- A sent mail (`recordAttempt` or `sent` with `sent`) keeps its send log open while it waits for
  bounces: `bounceUntil` is now plus `bounceWait` of its mailbox (1 to 365 days, default 30). The
  same report ends the letterhead link and attaches the archive order (not for a mail of a
  mailing, which carries `archive: false`). When the module's carrier may not freeze the mail, the
  report is recorded all the same, with the warning `mail.cannot_freeze`. `send` deletes deposits
  of the draft that are in `preview` or `confirmed` (a mail that freezes could not end them later);
  a `queued` deposit still refuses the send (`mail.deposit_queued`).
- The schedule `freezeReady` (every 10 minutes, as the carrier) freezes up to 50 mails of the
  filter `readyToFreeze`, each in an order of its own: top mails with their original, not frozen,
  nothing holding them open (no order, no failure, also of other modules), in any folder, and
  either received or sent with a closed send log (`bounceUntil` passed or missing, or every
  envelope recipient bounced). It pages on past mails the kernel refuses until 50 are frozen, the
  filter ends or its time budget is spent, and answers `{frozen, archiveOrders, failed,
  firstFailure, more}`; rely on these fields (lines the module writes to its standard error need
  not be collected). A mail whose archive PDF is
  wanted and not made is not frozen: it gets its archive order (`archiveOrders`). The letterhead
  and campaign links end in the same order.
- Until it freezes, a received or sent mail, and every unsent mail of a campaign, is protected:
  only the module changes its header data, content, message texts, attachments, nested mails,
  links and `archive`, and only the module deletes a received or sent mail (hooks `checkMail`,
  `checkAttachment`, `mail.module_only`). Its `folder`, its `flags` and attachable types of other
  modules stay free, at its attachments too (there only `mail:MailAttachment` and `dms:Document`
  are the module's). The mailing module's carrier (`create@mail:CampaignWrite` at the mail) still
  changes an unsent campaign mail, and such a mail may be deleted. A mail placed for sending or
  uncut is fixed as a whole. Only `contentHash`, which `dms` derives from the content in its own
  hook, and the derived texts pass.
- Drafts and mails whose sending failed or was withdrawn never freeze; received mails freeze in
  every folder (`Trash` and `Drafts` too). Mails frozen by earlier versions stay frozen.
- When an administrator discards a failure of the inbox or archive work in the failure list, the
  mail freezes as it is: discarded inbox work marks it `incomplete` in `mail:Imported`, a discarded
  archive order sets `archive` to `false` (hook `onOrderDetached`).
- Bounces and complaints are recorded with `recordDeliveryEvent {mail, kind, recipient?, at?,
  source?, report?}` (the caller reads the mail and holds the marker right
  `create@mail:DeliveryReport` there, profile `deliveryReporter`, which a reporting drone or module
  includes): while the mail is open in its send log, expecting its version (`events`, the newest
  200, each with `reportedBy`; `bounces` and `complaints` count all; `bouncedRecipients`,
  `lastBounceAt`, `bouncedAll`), after the freeze as a `mail:DeliveryEvent` pointing to it, frozen
  when it is made (`mail.room_unknown` when the room of the frozen mail cannot be told). The
  filter `bounced` lists bounced mails.
- Page images and unpacked archive parts of frozen attachments are loose objects of `dms`, objects
  of their own beside the attachment that do not freeze with it.
- `freezeStock {limit?, after?, dryRun?}` freezes the mails of `readyToFreeze` (paging through
  `freezeCandidate` and checking the rest per mail, so that a page stays cheap on a large tenant)
  in pages for a
  mailbox administrator (`limit`, default 50, at most 100; a larger one counts as 100; `0` or not
  a number gives `mail.bad_params`; `after` the `next` of the previous answer; another parameter
  gives `mail.bad_params`). Per mail: deposits in `preview` or `confirmed` are deleted, `queued`
  ones become `failed` (`unclear` when an append was begun, `begun`); a mail with work left counts in `waiting`; a mail whose archive PDF is
  wanted and not made gets its archive order (`archiveOrders`); a link to a letterhead or a
  campaign is ended; the mail freezes. Every folder freezes (`open` is always 0); mails of
  mailboxes the caller may not write (a mail without a mailbox: one it may not read and write),
  and mails in rooms where the module's carrier may not freeze, in `skipped` (by reason in
  `skippedFor`). Reading the mails is not needed (`mailboxAdmin` reads none): the module freezes
  as its carrier, also clears up their deposits, and names only mails the caller reads. The caller must be allowed to
  write a mailbox (`mailboxAdmin`; `rights.denied` otherwise). One call writes one order. It
  answers `{"frozen", "waiting", "archiveOrders", "open", "skipped", "skippedFor", "deposits": {"deleted",
  "failed"}, "next", "dryRun"}`; with `dryRun: true` it counts and writes nothing. When a call runs
  into the kernel's time limit, call it again with the same `after` and a smaller `limit`; call it
  until `next` is `null`. With `count: true` (a dry run; not with `dryRun: false`) it only counts,
  from the query page alone, with the mails' references (`limit` default 200, at most
  500): mails are grouped by the set of rooms they lie in (work rooms and `mail-private` aside; in
  none: `skipped`); per set and mailbox whether the caller may write the mailbox (as in a run)
  and the carrier's freezing are asked once, per mail whether the caller reads it (else it counts
  under `others`); deposits are not counted. It answers `{frozen, open, skipped, skippedFor, byRoom:
  {<rooms>: {frozen, open, skipped}}, next, dryRun: true, count: true}`.
- Freezing cannot be undone: a frozen mail is never unfrozen. Mails in `Junk` freeze too and can
  then no longer be deleted (spam handling is planned). From kernel 0.13.0-beta.1 a frozen mail's
  references (`concerns`, `duplicateOf`) no longer keep their targets from being deleted (the
  frozen mail shows them as they were).
- **Links.** A frozen mail keeps the references it holds itself: `mailbox`, `carrier`,
  `duplicateOf` and `concerns` (of `dms:Document`), with those of its attachments. Linking or
  unlinking them gives `object.frozen`; deleting an object a frozen mail points to (the mailbox and
  its room, the original of a duplicate, what `concerns` names) is not refused for the frozen mail,
  which keeps showing the reference as it was. The
  module never writes `concerns` and offers no operation for it. A module that relates its objects
  to a mail (a task, a project) holds the reference on its own side, an attribute of its type that
  points to the mail: such a link needs write on its own object only, stays free at a frozen mail
  and gives the mail no new version. The module's own later references lie at the new object as
  well (`source` of archive PDFs, `mail` of delivery events and re-checks, `mail:Source`); `forwarded` and `campaign` are
  ids. The hooks `checkMail` and `checkAttachment` let links and deletes at a frozen mail pass, so
  the caller sees the kernel's `object.frozen`. A binder of the `dms` the module is built against
  collects documents through their `concerns` and so cannot take a frozen mail; with `dms` 0.5 a
  binder holds its documents in `items` and can (planned: the module requires `dms` 0.5 later).

**Archive PDF:** a separate archiving worker makes a faithful PDF/A copy of each mail (header,
body with its inline images, list of attachments) from the original before the mail freezes; the
module hands out the job and stores the result, it renders nothing itself.
- The work is a `mail:ArchiveOrder` at the open mail, a processing type the kernel counts
  (`@retries(3)`, failure context `archive`): attached when a received mail is complete (imported,
  cut, unpacked, re-checked) and when a mail is reported sent, for a top mail with its original
  whose `archive` is not `false`. Only the module attaches and detaches it (`checkModuleOnly`).
  For a mail frozen before its PDF was made (earlier versions), the work is an open
  `mail:ArchivePdf` (`state` `open`, no content yet).
- The worker (profile `archiver`) learns of orders through events of `needsArchivePdf` and takes
  them by lock from `readyToArchive` (the kernel leaves out orders whose failure hangs or that wait
  after a failed attempt), and the open archive PDFs of frozen mails from `needsArchiveStock`. It
  holds `write` on `mail:ArchiveOrder` and `mail:ArchivePdf` only to lock them.
- `archiveJob {id}` (the mail, the open archive PDF, or a frozen mail without any archive PDF)
  names the original (`object` is the mail, whose `_content` is the input `eml`) with its SHA-256,
  and the order in `archiveOrder` or the open PDF in `archivePdf`; `task` is empty. For a frozen
  mail without any archive PDF it first makes the open one as the carrier (lock and report on
  that one). `mail.not_waiting` when there is nothing to archive, `mail.no_content` for a mail
  without original, `mail.not_archiver` for a caller without the right to lock.
- `storeArchivePdf` takes only `status` `done` (failed attempts go to the kernel: `fail` on
  `mail:ArchiveOrder` or `mail:ArchivePdf`). With `sha256` it refuses the PDF when it was not made
  from the mail's original (`mail.content_changed`). It reads the upload in the caller's identity
  (it must start with `%PDF-`, else `mail.not_a_pdf`; a PDF larger than module code may read is
  taken unread, as the module sets no size limit of its own), then, as carrier `system`, in one
  order expecting the version it checked, creates a new `mail:ArchivePdf` in the room of the mail
  pointing to it (`source`), with the caller's upload as its content (which uses the upload up),
  freezes it and detaches the archive order; for a frozen mail it fills the open archive PDF
  (`state` `done`) and freezes it. `tool`, `toolVersion` and `pdfA` are kept on one line of at
  most 2000 bytes, `pages` as a whole number (dropped when it is none or above a million),
  `warnings` as a list of at most 100 such lines; `fromSha256` is the hash of the mail's original.
  The result is `{"mail", "archivePdf"}`. When the call fails, the upload stays the caller's to use
  again or to delete. A repeated call after a lost answer gives `mail.not_waiting`. When the kernel
  refuses the carrier the worker's upload (older kernels did), the store fails with
  `mail.kernel_too_old`; that is the operator's to fix: the worker releases the lock without a
  report and stops archiving until the kernel is updated.
- `attachArchivePdf {mail, ticket, sha256}` stores an archive PDF made elsewhere (an importer of a
  mail archive) for a mail already stored, also a frozen one: into its open archive PDF, else a new
  one; an open mail's archive order is detached; a mail that has its archive PDF keeps it
  (`existing: true`). The caller must read the mail and may create mails at it (`importer`, else
  `mail.not_importer`). `import` takes the same as `archivePdf {ticket, sha256}`.
- After three failed attempts the kernel attaches the failure; an administrator who discards it in
  the failure list ends the work: the mail's `archive` becomes `false` and it freezes without an
  archive PDF.
- A `mail:ArchivePdf` points to exactly one mail, through `source` (new) or `mail` (archive PDFs
  stored by earlier versions, which stay parts of their mail and froze with it); the hook
  `checkArchivePdf` refuses anything else (`mail.bad_archive_ref`). A mail lists its new archive
  PDFs at `archiveCopies`; the newest counts. Rights do not pass through `source`: the PDF lies in
  the room of the mail, and who reads the mail only through another room does not read it.
- `mail:ArchiveTask` and the mail attributes `archivePdfAt`, `archiveTries`, `archiveError` and
  `archiveRetryAfter` belong to earlier versions: `upgradeStock` turns the tasks into open archive
  PDFs (or archive orders) and deletes them; the attributes are dropped.
- In the views the archive PDF is a sub node `archive` of the mail with its file.

**Sources:** a second import of a mail already stored in the mailbox's room is refused as
`mail.duplicate` (`params.existing` names the stored mail). The importer records the further
origin with `addSource {mail, origin, account, path?}` (`origin` one of `imap`, `import`, `send`,
`deposit`; `account` the mailbox account or import profile; `path` the folder or file): a
`mail:Source` (`origin`, `account`, `path`, `at`) pointing to the mail (`mail`, listed at the mail's
`sources`), in the room of the mail, also for a frozen mail. The caller must be allowed to store
mails in the room of the mail's mailbox (for a mailbox of a mailbox connection, there or in
`mail-private`; for a mail without a mailbox, in the room the source goes to; `mail.not_importer`
otherwise). The same origin, account and path a
second time writes nothing (`created: false`). It answers `{"mail", "source", "created"}`. Only
the module writes sources (hook `checkModuleOnly`). `import` itself records no source yet.

**TNEF:** Outlook may pack attachments and an RTF body into one attachment (`winmail.dat`). A
separate TNEF worker unpacks it; the module hands out the job and stores the files as attachments
of the same mail, it parses no TNEF itself.

- The work is a `mail:TnefOrder` at the TNEF attachment of a received mail, a processing type the
  kernel counts (`@retries(3)`, failure context `inbox`). `import` and the cutting drone's last
  report attach it to attachments of media type `application/ms-tnef`, `application/vnd.ms-tnef`
  or `application/x-tnef`, or `application/octet-stream` titled `winmail.dat`, `Winmail.dat` or
  `WINMAIL.DAT` (the media type stays as the sender gave it), with `tnefDepth` below 2. The
  attachments of a mail written here are the sender's and are not unpacked. The worker (profile
  `tnefReader`) learns of orders through events of `needsTnef` and takes them by lock from
  `readyToTnef` (the kernel leaves out orders whose failure hangs or that wait after a failed
  attempt); it holds `write` on `mail:TnefOrder` only to lock it, and reports failed attempts to
  the kernel (`fail` on `mail:TnefOrder`).
- `tnefJob` names the TNEF attachment and the SHA-256 of its content; it reads only, and gives
  `mail.not_waiting` for an attachment without its order and `mail.no_content` for one without
  content.
- `addTnefParts` checks that the attachment is TNEF (else `mail.not_tnef`), carries its order (else
  `mail.not_waiting`) and that the caller may write the order (else `mail.not_tnef_worker`; only
  the profile `tnefReader` holds that right), and that `sha256` is still its
  content (else `mail.content_changed`). Each part needs its upload handle, unchanged, and the
  SHA-256 of the file (the key against repeats; the stored hash is the kernel's own); `size` is
  not used. The file name is cleaned as on import (a part without one is called `part-` and the
  first 8 digits of its hash); controls that turn the direction of text are removed, and a name
  another part of the TNEF attachment has already gets `_2`, `_3` (as at import). The media type
  is stored in lower case without parameters, as the kernel compares it, and defaults to
  `application/octet-stream`; more than 100 parts in one call give `mail.too_many_parts`. As
  carrier `system`, in one order expecting the version of the
  TNEF attachment it checked, it creates each part as a `mail:MailAttachment` of the TNEF
  attachment's mail, in the mail's room, with `inline` false, `fromTnef` and `tnefDepth` (one
  more than the TNEF attachment's), assigning the caller's upload (which uses it up). A part with
  the same file name and SHA-256 as one the TNEF attachment has already (or one earlier in the
  call) is skipped, so a repeated or continued call stores nothing twice; the upload of a skipped
  part is not used and stays with the caller, who should delete it. `body.md` becomes the
  text `md` of the TNEF attachment, and of the mail too when the mail has none of
  `txt`, `html` and `md`. When it writes to the mail (a body, new parts linked to it, or the
  archive reset) the order also expects the mail's version, so that of two TNEF attachments of one
  mail only the first body is written and a concurrent archive is not lost: the other call gets
  `version.changed`. The new parts' links lock the mail, so while another worker holds it (the
  archiving worker, for example) the call gets the kernel's `lock.held`. Neither is a try, nor is
  the kernel's `order.retry`: the worker releases the attachment and takes it again after a
  while (a minute, say), without a report to the kernel.
  A mail gets TNEF parts only up to 100 attachments in all (nested TNEF included; this is also
  the most the kernel lists per reference, so the parts of one TNEF attachment can always be
  compared): parts beyond are not stored, the result counts them in `dropped`, the outcome becomes
  `ok` and `tnefNote` says how many were left out. `outcome` goes to `tnefStatus`; `partial` keeps the
  order for a further call, `ok` and `skipped` detach it; a `partial` call that adds nothing is no
  progress, and the worker reports such an attempt to the kernel. An upload handle given twice is
  refused (`mail.bad_params`). New parts that are TNEF themselves (below depth 2) get an order of
  their own in the same order. When the report ends the mail's last inbox work, the same order
  attaches the mail's archive order (`inboxDone: true`); the mail stays open (`frozen: false`) and
  freezes later. The mail's body,
  once set from a TNEF attachment, stays as it is: a later body goes only to the TNEF attachment.
  `note` (at most 2000 bytes)
  goes to `tnefNote`; `tnefTries`, `tnefError` and `tnefRetryAfter` of earlier versions are cleared.
- A TNEF stream nested in a TNEF attachment is stored as a part like any other; with its TNEF
  media type it is unpacked in turn, its parts going to the same mail with `tnefDepth` 2, which is
  not unpacked further.
- After three failed attempts the kernel attaches the failure; an administrator who discards it
  ends the work: the mail is marked `incomplete` in `mail:Imported` and freezes without the
  unpacked parts.
- The hook `checkAttachment` guards the TNEF attributes: an update that sets any of the
  `tnef…` attributes needs the right to write the attachment's mail (`mail.tnef_fields`; the
  module's carrier and drafters have it), linking a part to a TNEF attachment (`fromTnef`) is
  accepted only for a part with `tnefDepth` of the same mail, unlinking one only when the order
  deletes it (`mail.tnef_fields`); whoever may create attachments (the importer, a drafter) can
  still create one with `tnefDepth` and link it so, and unlinking an attachment from its mail is refused unless the order deletes it
  (`mail.attachment_fixed`). An attachment the module's carrier cannot read any more (outside the
  module room's tree) counts as deleted here; called directly the hook says nothing about objects
  the caller cannot read.

**Deposit:** a draft can be put into the drafts folder of its mailbox on the mail server, for a
person to send it later from their mail program. The module never connects to the server; a
depositing drone appends the message over IMAP (`APPEND` with `\Draft`). A deposited draft sends
nothing.
- `depositPreview` takes a draft (`sendStatus` `draft`) the caller may write. It builds the message
  as `send` does, with a new `Message-ID` and `Date`, but keeps `Bcc` (so the person sending it sees
  it) and adds `X-I3cm-Deposit-Id` (a value without meaning; the drone finds the draft again by it
  after a crash; it goes to the recipients when the draft is sent). It stores the message with its
  target as the mail's `mail:Deposit` (`preview`), replacing one that is not queued or deposited
  (`mail.deposit_busy` otherwise: make a new draft). The target is the draft (`mail`), the mailbox, its `server`,
  `account`, `access`, `credentialRef`, the drafts folder and its UIDVALIDITY as the drone recorded
  them, and the flags (`["\\Draft"]`), as JSON with sorted keys. The `fingerprint` is
  `sha256:` and the hex SHA-256 over the length of the message in bytes, a colon, the message and
  the target JSON. The preview needs the drafts folder recorded at the mailbox
  (`mail.no_drafts_folder` otherwise, also when it differs from `draftsFolder`). It records the way
  module that deposits it in `way` (`mail-imap-proposal` for `access` empty, `imap-password` or
  `davmail`; none for `graph`; from 0.23.0 none for `imap-oauth`); `way` is not part of the
  fingerprint. With an IMAP password (`access` `imap-password` or empty) the mailbox needs
  `depositWithPassword: true` (off when missing), else `mail.no_deposit_way`; `imap-oauth` is
  refused the same.
- A mailbox with a `connection` is reached through a mailbox connection (`postzugang:Connection`,
  a sign-in held by the drone): `access` must be `davmail` and `credentialRef` empty
  (`mail.mailbox_access`). The preview reads the connection in the caller's identity: readable
  (`mail.connection_unavailable`), `status` `verbunden` (`mail.connection_not_ready`), and its
  `address` (case ignored) equal to the mailbox's `account` (`mail.connection_mismatch`). The target
  then names `connection`, the connection's `generation` and `address` instead of `credentialRef`;
  the preview returns them for the caller to see.
  The module reads the connection as a plain object by id (attributes `status`, `address`,
  `generation`) and needs no module of it.
- `confirmDeposit` records which account confirmed this preview: any account that may write the
  draft (`mail.not_a_mail` otherwise), a person's or an agent's, and `fingerprint` must be the
  preview's (`mail.preview_stale`). A deposited draft sends nothing: whoever sends it from the mail
  program is the control, so agents may confirm deposits. Over a connection the caller must read
  it, and it must still be connected with the previewed `generation` (`mail.preview_stale` after a
  new sign-in). It stores `confirmedBy` (the account) and `confirmedAt`. Until 0.10 only persons'
  accounts could confirm (`mail.human_required`, now gone).
- `deposit` queues the confirmed deposit (`mail.not_confirmed` before), unchanged; an agent that may
  write the draft may call it, without reading the connection. A deposit without a way module that
  takes it (a mailbox reached over `graph`) is refused (`mail.no_deposit_way`). A queued deposit lies
  in the work room of its way (`mail-work/imap-proposal`) as well; while it is queued, the draft is
  not sent (`send` gives `mail.deposit_queued`). A confirmation older than 7 days is
  stale (`mail.preview_stale`). A queued deposit keeps its confirmation while the drone retries:
  the drone checks `confirmedAt` (at most 7 days) and the connection's `generation` again before
  each append. The mailbox's target fields must still be as previewed
  (`mail.preview_stale`: preview and confirm again); the drone recording the same folder again does
  not count as a change. Edits of the draft after the preview do not change the deposit.
- The drone learns of queued deposits through events of `needsDeposit` and takes them by lock from
  `readyToDeposit` (or from a list of its way module), reads each with `depositJob` (the message
  from the deposit's own content, the target, `depositId`, `messageId`, the flags, `confirmedBy`
  and `confirmedAt`; the drone reads no mails), appends the message unchanged to the target folder and reports with `deposited`:
  `deposited` (with `uid` and `uidValidity` from `APPENDUID`), `retry` (queued again after 1, 5, 15,
  then 60 minutes, or after the drone's `retryAfter` in seconds when that is longer, at most a
  day; from the 8th report it fails), `failed` (certainly nothing was written) or `unclear`.
  Right before its `APPEND` the drone notes with `beginDeposit` that it begins (`begun` at the
  deposit; the call runs with the locks the drone presents and expects the version read, so a
  deposit locked by a lock the call does not present is refused with `lock.held`, and one changed
  since it was read with `version.changed`). A holder that finds `begun` in `depositJob`
  searches the folder by `X-I3cm-Deposit-Id` and never appends: found, it reports `deposited`;
  not found, `unclear`. `unclear` ends the deposit (it leaves the work lists): the draft may or
  may not lie in the folder, and a person decides with a new `depositPreview`; a late `deposited`
  for it is still taken, and the same `unclear` or `deposited` report again answers `repeated`.
  `failed` and a `retry` with `written: false` clear `begun` only when they echo its time
  (`begun`, from the reporter's own `beginDeposit`); without the echo a `retry` counts as a plain
  `retry` and `failed` ends `unclear`. A `retry` without `written` keeps `begun`, and a deposit
  whose attempts run out with `begun` set ends `unclear` instead of `failed`; so does a folder
  mismatch while `begun` is set, and on a late `deposited`. mail does not enforce `beginDeposit`: a drone that never calls it
  is served as before (see [interfaces.md](docs/developer/interfaces.md)). A `retry` with error class `pending` (the drone
  is not ready yet, for example right after a sign-in) uses up no attempt for 30 minutes from the
  first such report (`pendingSince`); later ones count again. A `folder` or `uidValidity` other than the
  target's makes it `failed` with `{class: "target", code: "mail.folder_mismatch"}`, and clears the
  folder recorded at the mailbox (if it is still the frozen one), so the drone resolves it again
  before new previews. `retry` and `failed` may come without
  `folder` (a job the drone could not read). A drone that finds the folder changed reports `failed`
  with the `folder` and `uidValidity` it saw: the module compares data, not the error code. Of `error` only
  `class` and `code` are kept (letters, digits, `.`, `_` and `-`, at most 100 characters each);
  server texts are never stored. A report of `deposited` needs `uidValidity` (`uid` when the server
  gave one). A report is taken only for a deposit that lies in the work room
  `mail-work/imap-proposal` (`mail.not_waiting` otherwise) from a caller who may create the marker
  `mail:Report` in its work room (the profile `mail-imap-proposal:depositor` of the way module;
  `mail.not_depositor` otherwise). `depositJob` and `deposit` check that the stored message and
  target still give the fingerprint (`mail.preview_stale` otherwise), since the drone's write right
  reaches a queued deposit.
- The drone finds the drafts folder of a mailbox (`draftsFolder`, else the folder marked
  `\Drafts`) when it first connects (the list of mailboxes without one belongs to its way module)
  and records it with `draftsFolderFound`: the caller must read the mailbox, the mailbox must lie in
  the work room `mail-work/imap-proposal` (every mailbox reached over IMAP or DavMail does, filter
  `reachedOverImap`; `mail.not_waiting` otherwise), and the caller must be allowed to create the
  marker `mail:Report` in its work room (`mail.not_depositor` otherwise); reporting the same folder again
  changes nothing. To let it look again (the folder was renamed or recreated), clear
  `draftsFolderName`; open previews then need a new one.
- `createConnectionMailbox {connection}` makes the mailbox of a mailbox connection, after its first
  sign-in. The caller must read the connection and may create a `mail:Mailbox` with its
  `dms:Channel` part in the connection's room (asked at the connection: `may(connection, "read")`
  and `may(connection, "create@mail:Mailbox+dms:Channel")`; the connection's module must grant its
  caller create on both types, `mail:Mailbox` and `dms:Channel`; from `postzugang` 0.14.1 the
  account that module acts as calls it), else
  `rights.denied` (404). The connection must be `verbunden` and have an address
  (`mail.connection_unavailable`, `mail.connection_not_ready`). As the carrier `system`, in one
  order, the module creates the mailbox in `mail-private` (`name` and `account` the address in
  lower case, `server` `postzugang`, `access` `davmail`, `connection` the id), creates its room
  below the room of the connection, places the mailbox there (it stays in `mail-private`) and
  points it to that room. Nobody is made a reader: who reaches the mailbox follows from the rights
  at the connection's room, which its room lies below; the tenant administrator may seat readers
  at the mailbox's room. There is at most one mailbox per connection: an existing one
  comes back as `{mailbox, room, created: false}`, only if it still fits (`server` `postzugang`,
  `access` `davmail`, `account` the address; `mail.connection_mismatch` otherwise); one without a
  room (made by an earlier version, or stopped half-way) gets its room now. A mailbox of the same
  address (`server` `postzugang`) whose connection the caller no longer reads (the connection was
  removed) is taken over: in one order its `connection` is set to the new one, it gets a new room
  below the new connection's room and leaves its old room (`{mailbox, room, created: false,
  adopted: true, stockPending: true, hint}`), so the mails stay with one mailbox. The order moves
  no mails: they stay in the old room until `prepareStock` moves them, so after `stockPending`
  someone who may write the mailbox (the tenant administrator) calls `prepareStock` with `after`
  `"rooms:"` until `next` no longer starts with `rooms:`. An existing mailbox without a room is
  repaired in an order that expects its version, so of two calls at the same moment one fails
  with `version.changed` and finds the room when called again. Otherwise it returns `{mailbox, room,
  created: true}`. `connection` is unique among mailboxes, so two calls at the same time cannot
  make two mailboxes (the second fails with the kernel's `integrity.not_unique` and finds the
  mailbox when called again). Only the carrier sets `connection` at a mailbox: the
  hook `checkMailboxRoom` refuses it in any other create or update (`mail.connection_fixed`), so no
  one can hang a mailbox on someone else's connection. The drone imports into it with `import`
  (profile `fetcher`, which reaches `mail-private`); the mails are created in `mail-private` and
  placed in the mailbox's room.
- All writes to deposits go through these operations as the carrier `system`. The hook
  `checkDeposit` refuses any other create or update of a `mail:Deposit` (`mail.deposit_fixed`): the
  drone's write right on a queued deposit only authorises `beginDeposit` and `deposited`. A deposit is linked only to
  the draft its target names, and unlinked only when the deposit or the draft is deleted, so a
  confirmation cannot be written by hand or carried over to another draft. Every write expects
  the version the module read (`mail.kernel_too_old` from a kernel that reports none). Clerks may delete a deposit, which cancels it. Whoever may write a mailbox
  (`mailboxAdmin`) can change its target fields; a change makes open previews stale, and the drone
  checks the folder it appends to against the target.

**Errors:** `mail.bad_params`, `mail.bad_base64`, `mail.too_large`, `mail.too_many_parts`,
`mail.unparsable` (a message the module built itself cannot be read back; `import` stores such a mail uncut), `mail.duplicate`, `mail.not_a_mailbox`, `mail.mailbox_exists`,
`mail.not_mailbox_admin` (the caller of `linkMailboxRoom` or `retryCut` may not write the mailbox; `room.protected` instead where a protection against writing is why, to a caller who reads the mailbox, for `retryCut` the mail as well), `mail.room_unreadable` (the caller of `linkMailboxRoom` cannot read the room the mailbox lies in), `mail.no_room_of_its_own`, `mail.room_shared`, `mail.too_many_mailboxes` (more than 5000 mailboxes: the room checks cannot finish), `mail.no_attach` (`mail:Mailbox` attached to an existing object),
`mail.not_a_mail`, `mail.no_recipient` (no usable address in `to`, `cc` and `bcc`),
`mail.no_sender` (the mail has no mailbox, or the mailbox has no address in `sendFrom`,
`smtpAccount` or `account`), `mail.not_a_draft`, `mail.not_queued` (also for `cancelSend` of a mail that is not queued), `mail.not_dispatcher` (the caller of `sent`
cannot read the mail or may not create `mail:Report` in its work room), `mail.not_readable` and `mail.no_content` (an
attachment of `compose`, or a mail without original for `archiveJob`), `mail.not_archiver` (the
caller of `archiveJob` or `storeArchivePdf` may not lock the archive order or the open archive PDF), `mail.not_waiting`
(a report at an object that no longer waits or does not lie in the work room), `mail.content_changed` (the original changed after
the job), `mail.not_a_pdf`, `mail.not_tnef` (not a TNEF attachment of a mail), `mail.not_tnef_worker` (the
caller of `addTnefParts` may not lock the attachment's `mail:TnefOrder`), `mail.tnef_fields` (an
update of the unpacking state by a caller who may not write the mail), `mail.attachment_fixed`
(an attachment unlinked from its mail), `mail.no_drafts_folder`, `mail.deposit_busy`,
`mail.preview_stale`, `mail.not_confirmed`, `mail.not_deposit_queued`,
`mail.not_depositor` (the caller of `depositJob`, `beginDeposit`, `deposited` or `draftsFolderFound` is not the depositing drone),
`mail.not_importer` (the caller of `import` may not create mails and attachments at the mailbox; the caller of `attachArchivePdf` or `addSource` may not create mails at the mail),
`mail.not_sent` (`recordDeliveryEvent` for a mail that was not sent), `mail.room_unknown`
(`recordDeliveryEvent` for a frozen mail whose room cannot be told), `mail.no_progress`
(`addTnefParts` with `partial` and no new part or body: report the attempt to the kernel), `mail.imported` (an order to send at a received mail),
`mail.report_to_kernel` (`failCut` with `failed` or `retry`: report the attempt to the kernel), `mail.too_many_restarts` (`failCut` with `restart` after three restarts), `mail.cut_blocked` (`failCut` with `restart` while another module points at a part it would delete),
`rights.denied` (the caller of `createConnectionMailbox` may not read the connection or create a mailbox in its room; the caller of `createOwnMailbox` lacks `mailboxUser`),
`mail.own_mailbox_unseated` (`createOwnMailbox` for an address whose own mailbox of an earlier version, below `mail-private`, has nobody on its seat `owner` yet),
`mail.deposit_queued` (`send` of a draft queued for the drafts folder), `mail.no_smtp` (`send` or `sendRendered` from a mailbox without `smtpServer`; `sendJob` for a mailbox that lost it, final for the mail),
`mail.no_deposit_way` (`deposit` of a deposit no way module takes), `mail.bad_parent` (`createMailbox` with a `parent` outside `mail`),
`mail.no_room` (a room of the module is not known: the module was not synced),
`mail.connection_unavailable`, `mail.connection_not_ready`, `mail.connection_mismatch`, `mail.mailbox_access`, `mail.connection_fixed`,
`mail.forward_unreadable` (an object in `forwarded` or an attachment to forward that the caller cannot read),
`mail.deposit_fixed` (a deposit written or relinked outside the module's operations), `mail.folder_mismatch` (`draftsFolderFound` with another folder than `draftsFolder`), `mail.kernel_too_old` (the kernel cannot do what the operation needs),
`mail.compose_failed` (the builder refused the message; its text is the `description`),
`mail.remote_image` (a remote image in a mail with a letterhead), `mail.bad_letterhead`,
`mail.bad_send_rate`, `mail.bad_send_window`, `mail.bad_bounce_wait`, `mail.too_many_items` (more than 50 items, or more than 2 097 152 bytes, for `sendRendered`), `mail.item_too_large` (one item of `sendRendered` larger than 2 097 152 bytes),
`mail.campaign_not_released` (the mailing has a `status` other than approved, does not name the caller as its
dispatcher, is a mailing of another mailbox, or cannot be read), `mail.campaign_cancelled` (`sendRendered`
into a cancelled campaign, `send` of a failed mail of one, or `sendJob` for a queued mail of one), `mail.campaign_paused` (`sendJob` for a mail of a paused campaign; report it `retry` with this error id), `mail.campaign_busy` (a campaign created at the same moment by another call; call again), `mail.campaign_in_use` (`deleteCampaign`
while open mails of the campaign are left), `mail.not_sender` (the caller of `send`, `cancelSend`, `sendRendered` without a campaign, or
`cancelCampaign` of another's cancelled mailing may not send from the mailbox,
`create@mail:SendRight` at its room; the mail of `send` or `cancelSend` has no mailbox; the caller of `sendRendered` or
`cancelCampaign` may not create mails in the mailbox's room), `mail.not_campaign_dispatcher` (the caller of `cancelCampaign` is not the mailing's dispatcher, and neither the mailing, as far as the module's carrier can read it, nor its campaign is `cancelled`; the caller of `pauseCampaign`, `resumeCampaign` or `deleteCampaign` is neither the dispatcher nor a sender of the mailbox), `mail.module_only` (an attribute only the module writes, a change of a protected mail: placed for sending or uncut, received or sent and not yet frozen, or an unsent campaign mail; or relinking its `mailbox`),
`mail.not_cut` (`reply` or `forward` on a mail waiting for the cutting drone), `mail.not_cutter` (the caller of `cutMail` or `failCut` may not write the mail's `mail:CutRecord`, or the caller of `recheckJob` or `recheckMail` the `mail:RecheckOrder` or `mail:Recheck`), `mail.cut_failed` (a report for a mail whose cut failed under an earlier version), `mail.cut_out_of_order`, `mail.cut_stale_round`, `mail.recheck_failed` (a job or report for a re-check that failed under an earlier version), `mail.mailbox_retired` (sending from a mailbox whose channel is `retired`), `mail.cut_incomplete`, `mail.cut_too_large`, `mail.part_mismatch` (reports of the cutting drone; see [interfaces.md](docs/developer/interfaces.md)),
`mail.upload` (only from a host without upload handles; the shipped component always has them),
`mail.unknown_operation`, `mail.order_result` (the kernel did not report a created object); each
with `hint` and an HTTP `status`: 409 for `mail.duplicate`, `mail.mailbox_exists`,
`mail.not_a_draft`, `mail.not_clonable`, `mail.not_queued`, `mail.not_waiting`, `mail.content_changed`, `mail.attachment_changed`, `mail.header_mismatch`, `mail.room_shared`, `mail.deposit_busy`, `mail.preview_stale`, `mail.not_confirmed`, `mail.not_deposit_queued`, `mail.connection_not_ready`, `mail.deposit_queued`, `mail.campaign_not_released`, `mail.not_cut`, `mail.cut_failed`, `mail.cut_out_of_order`, `mail.cut_stale_round`, `mail.recheck_failed`, `mail.mailbox_retired`, `mail.report_to_kernel`, `mail.too_many_restarts`, `mail.not_sent` and `mail.imported`, 404 for `mail.not_a_mailbox`, `mail.not_a_mail`,
`mail.not_dispatcher`, `mail.not_readable`, `mail.not_archiver`, `mail.not_mailbox_admin`, `mail.room_unreadable`, `mail.not_tnef_worker`, `mail.not_depositor`, `mail.not_importer`, `rights.denied`, `mail.connection_unavailable`, `mail.forward_unreadable` and `mail.not_sender`, `mail.not_campaign_dispatcher`, `mail.not_cutter`, 422 for `mail.too_large`,
`mail.no_content`, `mail.not_a_pdf`, `mail.no_room_of_its_own`, `mail.too_many_mailboxes`, `mail.no_attach`, `mail.not_tnef`, `mail.tnef_fields`, `mail.attachment_fixed`, `mail.no_drafts_folder`, `mail.folder_mismatch`, `mail.deposit_fixed`, `mail.connection_mismatch`, `mail.mailbox_access`, `mail.connection_fixed`, `mail.no_smtp`, `mail.no_deposit_way`, `mail.bad_parent`, `mail.module_only`, `mail.cut_incomplete`, `mail.cut_too_large` and `mail.part_mismatch`, 400 otherwise (also for the limits
`mail.too_many_parts`, `mail.too_many_items`, `mail.item_too_large`, `mail.bad_send_rate`, `mail.bad_send_window` and `mail.bad_bounce_wait`, and for
`mail.kernel_too_old`: go by `error_id`). Errors of the kernel (about rights, upload handles such as
`upload.not_found` or `upload.consumed`, or `integrity.not_unique`) come back unchanged, except that
`storeArchivePdf` reports `upload.not_found` of its carrier order as `mail.kernel_too_old` while the
caller can still read the upload (the kernel's error is in `params.cause`).

**Warnings** of `import`: `mail.cid_unresolved` (an image names a `cid:` that no part has),
`mail.html_not_rendered` (the HTML was not converted and there is no plain text),
`mail.depth_exceeded`, `mail.no_date` (no `Received`, no `Date`, no `receivedAt`: the time of the
import counts). Of `reply`: `mail.address_dropped`, `mail.no_sender` (the mail's mailbox has
no sender address, or the mail has no mailbox) and `mail.not_a_mailbox` (its mailbox cannot be
read); `From` is then `unknown@i3cm.invalid`.

**Profiles:** profiles carry no conditions; every right names a fixed room. An assignment without a
room lies in the root room and each right acts at the room it names; an assignment at a room makes
every right of the profile act at that room. The profiles of people name the module room `mail`:
create mailbox rooms below it, and do not assign these profiles with `room` set to the root room's id,
where their rights would reach everything, `mail-private` included.
`reader` (reads mailboxes, mails, attachments with their loose `dms` documents and images,
deposits and archive PDFs; assigned at the room of a mailbox, it reads that mailbox and what lies in
its room, it reads that mailbox; from 0.22 the seats of a mailbox's room give the flat profiles
`seatReader`, `seatDrafter`, `seatSender` and `seatOwner`, the same rights at that room); `importer` (`reader`, and creates mails
and attachments; changes nothing); `drafter` (also changes, moves and deletes mails and
attachments, drafts among them; deletes and moves archive PDFs; deletes deposits; reads
letterheads; does not send); `sender` (`drafter`, and sends: the marker `mail:SendRight` at the
room of a mailbox); `clerk` (deprecated, kept for existing assignments: the same as `sender`);
`mailboxAdmin`;
`mailboxUser` (reads mailboxes (letterheads, series of `tpl`, with `tpl:user`), for modules that build messages with `compose`; a person holding it may make own mailboxes with `createOwnMailbox`, and is seated on `owner` of their rooms);
`letterheadEditor` (kept for series of kind `other`: attaches the mark `mail:LetterheadSeries` to template series of
`tpl`, in `tpl` and below; a series of kind `letterhead` needs none; the series and editions are written with `tpl:author`; `drafter` and
`mailboxUser` hold no right in `tpl`: `tpl:user` at the series' room reads the series);
`deliveryReporter` (reads mails and reports their bounces and complaints with
`recordDeliveryEvent`, by the marker `mail:DeliveryReport`; included by a reporting drone or module).
No profile of a person names `mail-private`.
For drones and workers, each assigned without a room so that each right acts at the room it names:
`fetcher` (for the fetching drone: reads mailboxes and creates mails, attachments and documents in
`mail` and `mail-private`; reads no mails, see Import);
`archiver` (for the archiving worker: reads mailboxes, mails, attachments, archive PDFs and `dms`
documents and images in `mail` and `mail-private`, and reads and writes `mail:ArchiveOrder` and
`mail:ArchivePdf` there, the write only for the write lock it takes them by);
`tnefReader` (for the TNEF worker: reads mailboxes, mails, attachments and `dms` documents and
images in `mail` and `mail-private`, and reads and writes `mail:TnefOrder` there, the write only
for the write lock);
`cutter` (for the cutting drone: reads mailboxes, mails, attachments and `dms` documents and images
in `mail` and `mail-private`, and reads and writes `mail:CutRecord`, `mail:RecheckOrder` and
`mail:Recheck` there, the write only for the write lock).
The way module `mail-smtp` brings `mail-smtp:dispatcher` (for the sending drone: reads mailboxes and
campaigns in `mail` and `mail-private`, the campaigns so that `readyToSend` sees whether they are
paused or cancelled; in `mail-work/smtp` reads and writes mails, the write only for the write
lock it takes them by, reads their document part and attachments, and creates `mail:Report`). The depositing drone's profile
`mail-imap-proposal:depositor` comes from the way module `mail-imap-proposal`, which is not part of
this repository (reads mailboxes in `mail` and `mail-private`; reads and writes deposits and creates
`mail:Report` in `mail-work/imap-proposal`; reads no mails or attachments). The way module
`mail-imap` of the fetching drone brings no profile yet.
The carrier `system` (profile `keeper`) creates mailbox rooms and points mailboxes to them, creates
the mailboxes of connections and their rooms below the connections' rooms, imports into
mailboxes, records the drones' and workers' reports, attaches and detaches the orders of the inbox
and the archive and `mail:Imported`, freezes received and sent mails once their work is done (its
right to freeze names every type, so that part types of other modules at a mail freeze with it),
records delivery events (frozen when they are made) and sources, stores archive PDFs and the parts of TNEF attachments, and writes deposits. Its rights are kept small: it reads and creates rooms
(`base:Room`) at the root room (and reads them in `mail` and `mail-private`, named there as well,
since a carrier's view lists only the rooms it may read and the room checks of `dms:adoptChannel`
rely on it) but writes none, since the rooms of connection mailboxes lie below
the connections' rooms, outside the module's rooms; and it places and removes, per room, only the
types placed there: mailboxes, mails and attachments in `mail` and `mail-private`, mails in
`mail-work/smtp`, archive tasks in `mail-work/archive` and attachments in `mail-work/tnef` (to take
out what earlier versions put there), mailboxes and deposits in `mail-work/imap-proposal`, and mailboxes, mails and what follows a
mail (attachments, archive PDFs, deposits, sources, delivery events, re-checks) at the root room
(for the rooms of connection mailboxes and the rooms a mailbox lay in before). A mailbox carries its `dms:Channel` part, and kernels before 0.13.0-beta.3 checked placing
and removing on every type of the object (from 0.13.0-beta.3 one original type suffices): wherever it places or removes mailboxes in the module's rooms
(`mail`, `mail-private`, `mail-work/imap-proposal`), and at the root room (for the rooms of connection mailboxes, which lie in a module `mail` does not
require, so no narrower room covers them), it holds the same on `dms:Channel`. It places, removes
and moves only objects that carry `mail:Mailbox` (`mail.not_a_mailbox` otherwise), never a channel
of `dms` alone, and only `dms:adoptChannel` changes a channel's own room (`channelRoom`). Every move it makes names the room the object
leaves (`from`). It reads no accounts or groups: `createMailbox` judges its readers in the
caller's view, in whose name they are seated, and `readers` is derived by the kernel. The carrier `owner` (profile `ownerGrant`) grants
memberships and holds the rights of `seatOwner` at `mail-private`, and also reads accounts and
groups (`base:Carrier`) at the root room: the kernel seats no holder the seating identity cannot
read, and the calling person's account may lie in any room. It creates and reads rooms and folders
(`base:Room`, `base:Folder`) at the root room: rooms of the kind `mail:mailbox` are created with
their folder part. It deletes the room of a deleted mailbox (`dropMailboxRoom`; `delete` on
`base:Room` and `base:Folder` at `mail` and `mail-private`), after reading the groups,
assignments and memberships placed there (`read` on `base:Group`, `base:Assignment` and
`base:GroupMembership` at `mail` and `mail-private`, filter key `room` of `query`): a room with
another group, assignment or membership, one it cannot see into or may not delete, and one the
kernel's trial (`blockers`) finds something in the way of, stays and is listed by the phase
`leftRooms` of `prepareStock`.

## Pages

From 0.25.0 the module declares pages, from 0.26.0 also the work page Mail (`pages` in `i3cm/module.ts`, templates in
`i3cm/ui/mail.html`, browser code in `i3cm/ui/*.ts`, tests in `test/`):

| Page | Level (place in the frame) | Who sees it | What it does |
|---|---|---|---|
| Mail (`#p=mail`, the page `main`) | work (a button in the header with the icon `mail.svg`; later a row of the sidebar the kernel plans) | whoever holds `mail:reader`, `mail:seatReader` (a seat of a mailbox room) or a profile that includes one of them (`drafter`, `sender`, `importer`, `seatDrafter`, `seatSender`, `seatOwner`, …), or `mail:mailboxUser`; tenant administrators and guardians as well | the mailboxes the caller reads with the number of mails linked to each that it reads (`mails.count()`; a limit of the kernel: up to 1000 are counted, from kernel 0.13.0-beta.9 the full count; shown as "1000+"); the mails of the mailbox chosen from its end `mails`: the 2,000 most recently linked (the ids listed to the end, from the count less 2,000 where the count is exact, else from the start; read in batches four at a time), sorted newest first in the page (a larger mailbox says "the 2000 most recent of N", or without "of N" at "1000+"; "Load more" reads older ones), with a search (the kernel's search slot); columns date, from or to, subject, attachments, state (draft, being sent, sending failed and waiting, unclear, sent, failed, received, frozen); a mail with its header, its text (the Markdown text through the frame's sanitizer, images as their alternative text, else the plain text; the HTML of a mail is never shown), its attachments as links to their documents, where it was found (`mail:Source`) and the line of a protecting room; Reply, Reply to all, Forward, New mail and Edit draft (a form of the page: `reply` then `draft`, `forward`, and for an edit one order against the draft's version that writes the text only when it changed), Send (`send`) and Take the sending back (`withdrawSending`) as the frame's actions. Without a mailbox it leads to My mailbox |
| Mailboxes (`#p=mail/mailboxes`) | module administration (Administration › Mail) | whoever may write `mail:Mailbox` in the room `mail` (`mailboxAdmin`, the tenant administrator) | lists and searches the mailboxes the caller reads (name, access, server and account, the switches `fetch` and `depositWithPassword`, a mailbox connection, write protection); "New mailbox" calls `createMailbox` with all its parameters (readers chosen from people, groups and drones); at a mailbox: the two switches (one update against the version read), the line of the room that protects it, "Link to its room" (`linkMailboxRoom`, called on while the move needs more) and the seats of its room |
| Mail stock (`#p=mail/stock`) | module administration | as Mailboxes | `prepareStock`, `upgradeStock` and `freezeStock` (with a dry run), each called again with the cursors of its answer ("Continue", or by itself with "Stop") until none is left; an answer `busy: true`, or a cursor named again without work done in between, makes the automatic run wait with its cursor kept ("Continue" goes on); a dry run is marked as one; shows each answer and the totals (`done`, `skipped`, `protected`, `refused`, `failed`, …; `passed` and `protected` of `upgradeStock` count per call) and the first failure; starting a run again stops the one under way |
| Letterheads (`#p=mail/letterheads`) | module administration | as Mailboxes | lists the letterheads of earlier versions (`mail:Letterhead`) and whether `prepareStock` brought each over to a series of `tpl`; letterheads themselves are kept in `tpl` |
| My mailbox (`#p=mail/my-mailbox`) | own settings (the person menu) | whoever may make an own mailbox (`mailboxUser`) | tells whether the person has an own mailbox (name, address, access) and makes one (`createOwnMailbox`, people only) |

`<mail-operation-form>` and `<mail-principal-picker>` follow the interface of the operation form
and principal picker the frame is to bring; the pages give them the module's texts as `mt` and read
the values of the fields as the frame's form gives them (raw text), so that exchanging the tags is
meant to be the only change. That has not yet been tried against the frame's components.

## Views

All four list the mails that are not nested in another mail. A group also shows its mails in a tab
`mails`.

| View | Groups | Tab `mails` of a group |
|---|---|---|
| `mailbox` | day of receipt | table: sender address, subject, received, attachments (count); the columns are attributes of the mail itself and sort in the database, except the count; the subject or sender address is empty for a mail that has none (the mail node still shows `title`, for example "(no subject)") |
| `recipients` | recipient; a mail appears under each of its recipients | table: sender address, subject, received (only columns that sort in the database, since a recipient may have very many mails) |
| `withAttachments` | day of receipt; only mails with attachments | table as in `mailbox` |
| `folders` | folder, then day of receipt | folder: list of its mails; day: table as in `mailbox` |

A mail shows the attributes `sender`, `from`, `subject`, `received`, `folder`,
`attachmentCount`, `waitsFor` (set only at mails of earlier versions not yet upgraded), the files `mail.eml` (the original), `mail.md`, `body.html` and `body.txt`, and
the folders `attachments` and `embedded` (nested mails); its tab `attachments` lists file name and
date added. Once the archive PDF is stored, the mail also has the sub node `archive`, which shows
the PDF under its file name and the attributes `tool`, `toolVersion`, `pages` and `pdfA`. A file copied into `attachments` becomes an attachment of the mail, as long as the mail is not
frozen (a frozen mail refuses it with `object.frozen`, so this works for drafts). Drafts and sent
mails appear like received ones, a draft under the day it was written, a sent mail under the day it was queued, and in the folders `Drafts` and
`Sent`; a draft has no `mail.eml` until `send`. An attachment shows
its file under its own name, `text.md` (its Markdown) and a tab `concerns` (at a frozen mail: what
was set before it froze). Planned: showing whether a mail is frozen (needs the kernel to resolve
`_frozen` in view paths) and a tab "Linked with" listing the objects of other modules that point
to a mail (needs a general form in the user interface).

## Layout

```
i3cm/
  module.ts            module "mail", requires base, dms and tpl, mandatory; rooms, profiles, carrier,
                       filters, operations, hooks
  index.ts             re-exports the types (import from "@i3cm/mail")
  types/mail.ts        Mailbox, Mail, MailAttachment (the last two are dms Documents), ArchivePdf,
                       Deposit, LetterheadSeries, Letterhead and LetterheadFile (kept for the
                       stock), Report
  aspects/mail.ts      views: mailbox (by day), recipients, withAttachments, folders
  i18n/{de,en}.ftl     display texts
  ui/mail.html         templates for the UI frame
ops/
  logic/               reading messages and building orders (plain Rust, tested on the host);
                       uses the kernel's crate i3cm-text (pinned git revision) to build messages
  component/           WebAssembly component (world i3cm:module@0.13.0)
  wit/module.wit       the kernel's WIT world (a copy; its first line names the kernel revision)
ways/
  mail-smtp/i3cm/      way module "mail-smtp" of the sending drone: profile dispatcher
  mail-imap/i3cm/      way module "mail-imap" of the fetching drone: empty for now
```

The way modules are modules of their own, with `module.ts` and display texts only (no WebAssembly
component); they require `base`, `dms` and `mail`. From 0.22.1 the release workflow packs and
signs `mail-smtp` with every tag and attaches it to the release beside `mail`
(`mail-smtp-<version>.tar.gz`, `.json`, `.sig`); it is not uploaded to the module registry.
`mail-imap` is not packaged. To install `mail-smtp` from source, check and pack its
directory like any module without code, giving `dms` and `mail` as required modules (`pack.mjs`
packs a module without code when `--wasm` is left out):

```sh
node $KERNEL/tools/typecat/typecat.mjs check $KERNEL/types --module $KERNEL/deploy/modules/src/dms \
     --module . --module ways/mail-smtp
node $KERNEL/tools/typecat/pack.mjs $KERNEL/types ways/mail-smtp --module $KERNEL/deploy/modules/src/dms \
     --module . --version <version> --out dist
```

Install the package as described in the [operator guide](docs/operator/README.md#installing)
(unsigned packages only on a development instance, or sign it with your own key and add that key
as trusted, see the kernel's module documentation).

Check against the kernel with its type compiler (`$KERNEL` is a checkout of the kernel at the
revision the CI names: kernel 0.12 is not tagged yet). The kernel ships the type sources of `dms` in `deploy/modules/src/dms`; mail needs no checkout
of the dms repository to check or pack:

```sh
node $KERNEL/tools/typecat/typecat.mjs check $KERNEL/types --module $KERNEL/deploy/modules/src/dms --module .
```

The code is a workspace of three crates in `ops`: `mail-read` (reading messages: header data,
texts, parts, nested mails, cleaning and the key; free of host bindings, shared with readers
outside the module such as the cutting drone, which pins it by the module's tag), `mail-logic`
(the operations, on top of `mail-read`) and `mail-ops` (the component). Build and test the code,
then pack (without signature for development instances):

```sh
cd ops && cargo test --workspace && cargo build --release --target wasm32-wasip2 && cd ..
node $KERNEL/tools/typecat/pack.mjs $KERNEL/types . --module $KERNEL/deploy/modules/src/dms \
     --wasm ops/target/wasm32-wasip2/release/mail_ops.wasm --version <version> --out dist
```

The release profile builds for size (`opt-level = "z"`, one codegen unit, LTO, stripped): the
kernel compiles the component at every start, and the time grows with the code. The message
builder is used without SVG rasterizing (`i3cm-text` with `compose` only), which takes away more
than a third of the code. Compiling the component with the kernel's engine settings:

| Build | Size | 24 threads | 4 threads | 1 thread |
|---|---|---|---|---|
| `opt-level = "s"`, with SVG | 6.98 MB | 0.31 s | 0.97 s | 3.58 s |
| `opt-level = "z"`, one codegen unit, with SVG | 6.06 MB | 0.25 s | 0.78 s | 2.91 s |
| `opt-level = "z"`, one codegen unit, without SVG (now) | 3.89 MB | 0.16 s | 0.46 s | 1.66 s |

`wasm-opt` is not used: it does not take components.

License: Apache-2.0, see [LICENSE](LICENSE).
