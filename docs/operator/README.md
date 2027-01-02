# Operator guide

The mail module is installed per instance by the operator. It is mandatory: the kernel activates
it in every tenant ([../tenant-admin/README.md](../tenant-admin/README.md)). It holds no secrets and
opens no network connections; the drones and workers that fetch, send and deposit mail, make
archive PDFs and unpack TNEF attachments are separate programs the operator runs.

## Requirements

| Item | Requirement |
|---|---|
| Kernel | 0.13.0-beta.7 or later (`minKernel`; from mail 0.24.0, with `room-kind-later`, `object-protected-by` and `hook-report`; from mail 0.23.0 0.13.0-beta.6, the first kernel release with rooms protected against writing and `room-protection` for module code; from mail 0.22 0.13.0-beta.5, the first kernel release with room kinds and seats, the hook parameters `new` and `deletedWith` the module's hooks go by, and seat groups that end with their room) with the kernel features `module-transactions`, `failures`, `weak-references`, `room-kinds`, `seats`, `query-room` and `host-room-protection` (`kernelFeatures`): from mail 0.23.0 the component imports `room-protection`, so that a write refused under a protected room answers the kernel's `room.protected` rather than a refusal of the module; from mail 0.22 the rooms of mailboxes are of the room kind `mail:mailbox` with seats, `readers` is derived from the seats (`@seat`), the component imports `seat-holders` and `seats-of`, and the room of a deleted mailbox is checked with `query` by room (`query-room`) before it goes, so mail 0.22 needs a kernel that has room kinds, seats and that query; from mail 0.19 `readers` of a mailbox is a weak reference, which an earlier kernel would ignore (the reference would protect its target there); from mail 0.18 the component imports `blockers` (what would stand in the way of a delete), which earlier kernels do not offer, and relies on references protecting their target. A kernel from 0.12.2 to 0.13.0-alpha.1 refuses the package (`module.bad_part`); a kernel of 0.13.0-alpha.2 or later checks the component at installation (`module.code_mismatch` for code that does not fit), and a kernel before 0.13.0-beta.6 refuses this version by its `minKernel`. Check a kept package before upgrading the kernel with `i3cm-server module check`. |
| Modules | `base`, `tpl` 0.5.0-alpha.3 or later (from mail 0.17: letterheads are template series of `tpl`; from mail 0.18 of kind `letterhead`, which `tpl` has from 0.5.0-alpha.3; it needs kernel 0.13.0-alpha.3 and `tasks`), and `dms` 0.7.0-alpha.22 or later (from mail 0.20: `dms:alignRooms` with `from` for the module that owns a document's type, with which the mails follow their mailbox into another room; from mail 0.19.1 0.7.0-alpha.20 or later: its records of a document, its `concerns` and its channel readers are weak references, which protect no target, so the module no longer counts them as released by `dms`; from mail 0.18 0.7.0-alpha.15 or later: its delete guard asks for `dms:Document` or a type of the document's own module, so a right on a type another module attached to a mail does not delete it; from mail 0.16.2 0.7.0-alpha.9 or later: the filter `withoutChannel` reads `formerRooms` of a channel, and the documents of a channel move along when its mailbox changes room; on kernel 0.13.0-alpha.2 and later `dms:adoptChannel` fails on earlier versions with `object.not_found`). Upgrade `dms` right after the kernel and before `mail` |
| Module world | the component is built against `i3cm:module@0.13.0` of kernel 0.13.0-beta.6 and imports the seats of the kernel (`seat-holders`, `seats-of`) and `room-protection` (besides explicit transactions, `fail` and `blockers` for module code; `minKernel` and `kernelFeatures` in `module.ts`). Since WIT 0.10 `may(<room>, "create@…")` answers as an order creating in the room would, also when the caller cannot read the room |
| Mandatory | yes: the module is active in every tenant |
| Way modules | `mail-smtp` (sending drone) and `mail-imap` (fetching drone) are modules of their own in this repository (`ways/`), with no WebAssembly component, only `module.ts` and display texts; they require `base`, `dms` and `mail`. From 0.22.1 each release carries `mail-smtp` as a signed package (see [Way modules](#way-modules)); `mail-imap` is not packaged (see [Way modules from source](#way-modules-from-source)). The way module of the depositing drone, `mail-imap-proposal`, is not part of this repository. |

## Installing

Install the signed package like any module (see the kernel's operator documentation):

```sh
i3cm-server module install mail-<version>.tar.gz          # signature read from mail-<version>.tar.gz.sig
i3cm-server module install mail@<version> --registry <url or file>
```

**Mailings without a `status`.** mail trusts a mailing (`massmail:Mailing`) without a `status`
attribute (mailing modules from 0.4) as approved: `sendRendered`, `send` of a mail of a mailing
and the send window ask no approval of it. The mailing module must check the approval itself, in
its own hook, when `mail:SendOrder` is attached to a mail of its mailing; install only a mailing
module that does. Dispatcher, mailbox, cancelled campaign and retired mailbox are still checked
by mail.

The module is in force after the next start of the main containers; as a mandatory module it is
active in every tenant. Activation creates the module rooms, the module's profiles and its carrier
`system` (profile `keeper`), and runs the lifecycle hook `setup`, which does no work over the stock (mailboxes without a room
get one from `prepareStock`). The module rooms lie directly below the root room; the `/` is part of the name:

| Room | Holds |
|---|---|
| `mail` | the mailbox rooms (one per mailbox below it), and every mail, attachment, deposit and archive PDF of the mailboxes below it (those of connection mailboxes lie in `mail-private` and their own room) |
| `mail-private` | the mailboxes of mailbox connections and their mails; no profile of a person names it |
| `mail-work/smtp` | mails with an order to send, and mails queued by earlier versions the sending drone may report on (in addition to their mailbox room) |
| `mail-work/imap-proposal` | queued deposits, and mailboxes the depositing drone reaches |
| `mail-work/tnef` | no longer used (earlier versions: TNEF attachments waiting for the TNEF worker; they leave with `upgradeStock`) |
| `mail-work/archive` | no longer used (earlier versions: open archive tasks; `upgradeStock` turns them into archive work) |

An object lies in several rooms: a mail in its mailbox room, and, while the sending or depositing
drone has work on it, in that program's work room as well; attachments lie where their mail lies.
The archiving worker, the TNEF worker and the cutting drone need no work room: their work is an
order on the object (`mail:ArchiveOrder`, `mail:TnefOrder`, `mail:CutRecord`, `mail:RecheckOrder`,
or an open `mail:ArchivePdf` or `mail:Recheck` of a mail frozen before). The carrier's
rights reach the root room, so activation reports them `red`: it reads rooms and mailboxes
there, creates (but never writes) rooms, places and removes
`mail:Mailbox`, `dms:Channel` and `mail:Mail`, and places `mail:Recheck` there, because the rooms
of connection mailboxes lie below the connections' rooms, outside the module's rooms. In
the module's rooms it places and removes only the types placed there. The carrier `owner`
(profile `ownerGrant`) also reaches the root room, with one right: it reads accounts and groups
(`base:Carrier`, which has no attributes) there, because the kernel seats no holder the seating
identity cannot read, and `createOwnMailbox` seats the calling person, whose account may lie in
any room. Its other rights stay at `mail-private`.

Updates reach existing tenants at the next start; profiles of the module are set to the module's
definition by the kernel's module sync, and the lifecycle hook `setup` runs again when the module's
version rises.

### Building from source

The code is a WebAssembly component in `ops/` (Rust, `wasm32-wasip2`), built for size (it is
compiled at every start of the kernel). Check the types and pack as described in the repository
README with the kernel's `typecat` (check) and `pack.mjs` (package). The release workflow packs,
signs and publishes the package on every tag `v<x.y.z>`, and from 0.22.1 packs and signs the way
module `mail-smtp` as a release asset as well.

### Way modules

From 0.22.1 each release carries the way module `mail-smtp` as a signed package of its own,
beside `mail`: `mail-smtp-<version>.tar.gz` with `mail-smtp-<version>.tar.gz.sig` (the same key
as `mail`) and `mail-smtp-<version>.json`. It is attached to the release only, not uploaded to the
module registry: install it from the file. `mail-imap` is not packaged.

### Way modules from source

`mail-imap`, and `mail-smtp` before 0.22.1, are not packaged. Pack one from its directory with the kernel's `pack.mjs`, without `--wasm` (it has no code),
giving `dms` and `mail` as required modules; the repository README shows the commands. Then
install the package as above: unsigned only on a development instance, else signed with your own
key, which you add as trusted (see the kernel's operator documentation).

## Pages in the browser (module 0.25, 0.26)

The module brings five pages (the work page Mail from 0.26.0) for the frame of the kernel (browser code in `i3cm/ui/`, packed
into `ui/mail/` of the package). The server lists each page only for whom its `requires` holds;
every call a page makes is checked by the server as any request.

| Page | Level (place in the frame) | Who sees it | What it does |
|---|---|---|---|
| Mail (`#p=mail`, the page `main`) | work (a button in the header with the icon `mail.svg`; later a row of the sidebar the kernel plans) | whoever holds `mail:reader`, `mail:seatReader` (a seat of a mailbox room) or a profile that includes one of them (`drafter`, `sender`, `importer`, `seatDrafter`, `seatSender`, `seatOwner`, …), or `mail:mailboxUser`; tenant administrators and guardians as well | the mailboxes the caller reads with the number of mails linked to each that it reads (`mails.count()`; a limit of the kernel: up to 1000 are counted, from kernel 0.13.0-beta.9 the full count; shown as "1000+"); the mails of the mailbox chosen from its end `mails`: the 2,000 most recently linked (the ids listed to the end, from the count less 2,000 where the count is exact, else from the start; read in batches four at a time), sorted newest first in the page (a larger mailbox says "the 2000 most recent of N", or without "of N" at "1000+"; "Load more" reads older ones), with a search (the kernel's search slot); columns date, from or to, subject, attachments, state (draft, being sent, sending failed and waiting, unclear, sent, failed, received, frozen); a mail with its header, its text (the Markdown text through the frame's sanitizer, images as their alternative text, else the plain text; the HTML of a mail is never shown), its attachments as links to their documents, where it was found (`mail:Source`) and the line of a protecting room; Reply, Reply to all, Forward, New mail and Edit draft (a form of the page: `reply` then `draft`, `forward`, and for an edit one order against the draft's version that writes the text only when it changed), Send (`send`) and Take the sending back (`withdrawSending`) as the frame's actions. Without a mailbox it leads to My mailbox |
| Mailboxes (`#p=mail/mailboxes`) | module administration (Administration › Mail) | whoever may write `mail:Mailbox` in the room `mail` (`mailboxAdmin`, the tenant administrator) | lists and searches the mailboxes the caller reads (name, access, server and account, the switches `fetch` and `depositWithPassword`, a mailbox connection, write protection); "New mailbox" calls `createMailbox` with all its parameters (readers chosen from people, groups and drones); at a mailbox: the two switches (one update against the version read), the line of the room that protects it, "Link to its room" (`linkMailboxRoom`, called on while the move needs more) and the seats of its room |
| Mail stock (`#p=mail/stock`) | module administration | as Mailboxes | `prepareStock`, `upgradeStock` and `freezeStock` (with a dry run), each called again with the cursors of its answer ("Continue", or by itself with "Stop") until none is left; an answer `busy: true`, or a cursor named again without work done in between, makes the automatic run wait with its cursor kept ("Continue" goes on); a dry run is marked as one; shows each answer and the totals (`done`, `skipped`, `protected`, `refused`, `failed`, …; `passed` and `protected` of `upgradeStock` count per call) and the first failure; starting a run again stops the one under way |
| Letterheads (`#p=mail/letterheads`) | module administration | as Mailboxes | lists the letterheads of earlier versions (`mail:Letterhead`) and whether `prepareStock` brought each over to a series of `tpl`; letterheads themselves are kept in `tpl` |
| My mailbox (`#p=mail/my-mailbox`) | own settings (the person menu) | whoever may make an own mailbox (`mailboxUser`) | tells whether the person has an own mailbox (name, address, access) and makes one (`createOwnMailbox`, people only) |

The pages call only the module's operations and the kernel's routes. What the frame does not offer
yet (a list with columns over the objects of a type, a form of an operation of its own) the module
brings as its own elements, meant to be replaced once the frame has them.

## Drones and workers

Create one drone account per program (`POST /v1/drones`), with the profile it needs, and attach its
configuration (`base:DroneConfig`) naming the filters it works on. Credentials stay in the
environment of the drone, never in the tenant.

Profiles carry no conditions: every right names a fixed room. **Assign the drone and worker
profiles without a room**, so that each right acts at the room it names (reading in `mail` and
`mail-private`, writing the program's order types there or, for the sending and depositing drones,
in the program's work room).

| Program | Profile (module) | Filters |
|---|---|---|
| Fetching drone | `mail:fetcher` (`mail`; reads mailboxes only, stores mails with `mail:import`) | none (calls `mail:import`); its way module `mail-imap` brings no profile yet |
| Sending drone | `mail-smtp:dispatcher` (`mail-smtp`, a signed release asset from 0.22.1, see [Way modules](#way-modules)) | `mail:needsSend`, `mail:readyToSend` |
| Depositing drone | `mail-imap-proposal:depositor` (`mail-imap-proposal`, not in this repository) | `mail:needsDeposit`, `mail:readyToDeposit`, and the filters of its way module |
| Archiving worker (`archive-pdf`) | `mail:archiver` (`mail`; reads and writes `mail:ArchiveOrder` and `mail:ArchivePdf`, reads `mail:ArchiveOrderFailure` and `mail:ArchivePdfFailure`) | `mail:needsArchivePdf`, `mail:readyToArchive` (on `mail:ArchiveOrder`), `mail:needsArchiveStock` (open archive PDFs of mails frozen before) |
| TNEF worker (`tnef`) | `mail:tnefReader` (`mail`; reads and writes `mail:TnefOrder`, reads `mail:TnefOrderFailure`) | `mail:needsTnef`, `mail:readyToTnef` (on `mail:TnefOrder`) |
| Cutting drone (`mail-cut`, `mail-recheck`) | `mail:cutter` (`mail`; reads and writes `mail:CutRecord`, `mail:RecheckOrder` and `mail:Recheck`, reads `mail:CutRecordFailure`, `mail:RecheckOrderFailure` and `mail:RecheckFailure`) | `mail:needsCut`, `mail:readyToCut`, `mail:needsRecheck`, `mail:readyToRecheck`, `mail:needsRecheckStock` |

The sending drone (job mode, executor `smtp`) also needs these free settings, the text
`base:settings` of its account: `{"retryIds": ["mail.campaign_paused"], "closedIds": ["mail.campaign_cancelled"]}`. With them it reports a mail of a paused campaign as
`retry` (it waits outside the send window, no attempt counted) and drops a mail of a cancelled
campaign without a report; without them it reports both as `failed`.

If the sending drone stops in the middle of an attempt on a mail of a campaign that is cancelled
meanwhile, that mail stays: `cancelCampaign` counts it as `started` and `deleteCampaign` refuses
the campaign while it is there. Report the begun attempt with the drone's account: read
`started.attempt` of the mail's `mail:SendOrder` and call `mail:recordAttempt` with that number
and what the drone's journal says (`sent`; `not_sent` with an `errorId` `setup.*` when the mail
was never handed over; `failed` with `final: true` when the server refused it; `unclear` when it
cannot tell, after which a person with `mail:sender` decides with `mail:resolveUnclear`). An unclear mail of the campaign (`unclear` in the answer of `cancelCampaign`) waits for a person
with `mail:sender`, who decides with `mail:resolveUnclear`. Then call `cancelCampaign` and
`deleteCampaign` again. See the sending contract in the developer
documentation (`docs/developer/interfaces.md`).

An importer that should also read the mails it stores gets `mail:importer` at the room it works in
instead of `mail:fetcher`.

A drone or worker reports on an order only while it may write the order's type at the object,
which its profile allows (`mail.not_archiver`, `mail.not_tnef_worker`, `mail.not_cutter`,
`mail.not_dispatcher` otherwise). The depositing drone, and a sending drone of an earlier version
reporting on mails queued before 0.16, report only on an object that lies in their work room and
while they may create the marker type `mail:Report` there. A drafter or sender who may write the
same object holds neither right, so it cannot report in a program's place. Give the drone and worker
profiles only to their programs all the same.

The write right serves the write lock the programs take their work by; the module records their
reports as its carrier. Failed attempts the programs report to the kernel (`POST
/v1/objects/{id}/fail` on the order's type), not to the module: the kernel counts them, lets the
order wait between them and, after the last, attaches a failure, which the tenant administrators
resolve in the kernel's failure list (see the
[tenant administration guide](../tenant-admin/README.md#failures)).

If `storeArchivePdf` answers `mail.kernel_too_old`, the kernel does not let the carrier assign the
worker's upload (kernel 0.12 does): run the module on kernel 0.12; the worker stops archiving until
then.

## Mailbox fields

A mailbox (`mail:Mailbox`) names everything a drone needs to reach the account, but never a
secret: `credentialRef` and `smtpCredentialRef` are names the drone resolves in its own
environment.

| Purpose | Fields |
|---|---|
| Identity | `name`, `server` (host, optional `:port`), `account` (login), `description?` |
| Fetching | `credentialRef?` |
| Sending | `smtpServer?` (`host:port`), `smtpSecurity?` (`tls`, `starttls`), `smtpAccount?` (default `account`), `smtpCredentialRef?` (default `credentialRef`), `sendFrom?` (sender address when the login is not one), `appendSent?` (store sent mails in the IMAP sent folder) |
| Pace | `sendRate?` (mails per minute, 1 to 600, default 30), `sendWindow?` (queued mails the drone sees at once, 1 to 1000, default 10) |
| Freezing | `bounceWait?` (days a sent mail waits for bounces before it freezes, 1 to 365, default 30) |
| Depositing drafts | `access?` (`imap-password` default, `imap-oauth`, `graph`, `davmail`), `depositWithPassword?` (from 0.23.0, off when missing: drafts are deposited with the IMAP password only when it is `true`; `imap-oauth` is not deposited in, `davmail` needs no switch), `draftsFolder?` (instead of the server's `\Drafts`); `draftsFolderName`, `draftsUidValidity`, `draftsResolvedAt` are recorded by the drone (clear `draftsFolderName` to let it look again) |
| Connection | `connection` (set only by `createConnectionMailbox`) |
| Readers | `readers` (derived by the kernel from the seats `informed`, `handler`, `responsible` and `owner` of the mailbox's room; nobody writes it; empty at a mailbox of a mailbox connection, whose readers come from the connection's room) |
| Queue | `queueSeq` (counted up by `sendRendered`, written only by the module) |

The sender address is `sendFrom`, else `smtpAccount`, else `account`, and must be an address.
`smtpServer` is the only way out: there is no default server. A mailbox without it sends nothing
(`send` and `sendRendered` refuse it; a mail already queued when it was removed fails for good at
the drone's next attempt; one begun and never reported is set unclear for a person instead). To
pause a mailing's mails rather than fail them, pause the campaign before removing the server. To
keep a test instance from sending, point every mailbox at a catcher.
Addresses are ASCII; internationalized addresses are not supported yet.

## Limits

| Limit | Value |
|---|---|
| One read of an original, upload or content | 16 MiB (a larger mail is stored uncut from its upload and cut by the cutting drone) |
| Objects per import | 100, of them at most 20 nested mails; fewer than 400 MIME parts (beyond: stored uncut for the cutting drone); nesting depth 3 (a deeper nested mail stays an `.eml` attachment, warning `mail.depth_exceeded`; the mail is still cut) |
| Recipients per message | 100 |
| Attachments per draft, `compose` or send | 50 |
| `sendRendered` | 50 items and 2 097 152 bytes per call |
| Mailboxes per tenant for the room check | 5000 |
| Attempts of the archive, TNEF, cut and re-check work (counted by the kernel) | 3 |
| Attempts of an order to send (counted by the kernel) | 5 |
| Mails frozen per run of `freezeReady` (every 10 minutes) | 50 |
| Deposit reports | 8; confirmation valid 7 days |

## Large tenants (module 0.22.1)

On a tenant with a hundred thousand mails and more, call the stock runs after an upgrade as
described, page by page with the `next` of each answer (`after`, for `upgradeStock` also
`inboxAfter` and `flagsAfter`); a parameter a run does not know is refused with `mail.bad_params`,
so a misspelt cursor no longer starts every call from the beginning. From 0.22.1 `freezeReady`,
`freezeStock`, `upgradeStock` and the phase `recheck` of `prepareStock` page through filters over
the mail's own data and check the rest per mail, so each call ends within its budget also when few
mails match; such a call may answer with `next` set and nothing done, and the next call goes on
from there. The schedule `freezeReady` has no caller to hand a cursor to: it keeps where it stopped
in the tenant's `mail:CursorKey` (`freezeAfter`) and its next run goes on from there, back at the
start once it reaches the end, so mails not due yet (for example many sent mails in their wait for
bounces) do not hold back the due ones behind them. Module 0.22.0 and earlier used filters over attached types for these runs: on a large
tenant their first call could run in the database for many minutes, and the kernel does not
cancel such a query when the call times out. Do not run module 0.22.0 stock runs on such a
tenant; upgrade to 0.22.1 first.

The lists `imported`, `created`, `sent`, `sendFailed`, `bounced`, `readyToFreeze`,
`importedStock` and `recheckStock` keep their meaning and test attributes of attached types per
mail; on a large tenant they are slow when they match few mails. Page them with a small `limit`.

A tenant without any mailbox and without any mail: `freezeStock` and `upgradeStock` answer a
caller who may create mailboxes at once with nothing done and `next` null. Mails without a mailbox
(imported into a room) are a stock of their own: with any mail in the tenant the runs refuse a
caller who manages no mailbox, as before.

## Upgrading to module 0.27: the direction of the stock

Module 0.27.0 gives every mail a direction (received or sent) and keeps where it came from. New
mails get it when they are stored. For the stock, run `upgradeStock` (page Mail stock) once after
the upgrade, until its cursors are through: its part `direction` gives every open mail without a
direction one (mails written here `sent`, the others by the module's heuristic over folder and
sender). Frozen mails keep none and are counted in `direction.frozen`; the work page shows them as
"direction unknown". The kernel takes the changed type of `mail:Source.origin` (from a list of
words to free text; the column is text either way). Importers may now send `origin` as their name
and version, `folderUse` and `direction` (see the developer documentation, interfaces).

## Upgrading to module 0.24: kernel 0.13.0-beta.7 first

Upgrade the kernel to 0.13.0-beta.7 or later first (with the features `room-kind-later`,
`object-protected-by` and `hook-report` beside those of 0.23); an earlier kernel refuses the module
by its `minKernel`. The kernel protects more strictly now: only an object's own placements lift a
protection, and a write-protected object is not placed elsewhere. `room.protected` is 403 on every
path.

- The lifecycle hook `setup` reports the mailbox rooms it passed over for a protection
  (`report.protectedRooms`). After `module install` and a restart that report is only in the
  server log (`lifecycle hook report`, level info); it is in the sync report as well when the sync
  runs as a job (`POST /v1/operator/modules/sync`, then `GET /v1/operator/modules/sync/{job}`,
  field `modules`). `prepareStock` catches up once the protection is lifted: its new
  phase `roomKinds` (after `channel`, before `seats`) gives those rooms their kind, for the rooms the
  module's carrier made; a room still protected is counted in `protected`, one someone else made in
  `notOwn` (it gets its kind in a later upgrade). Run `prepareStock` after lifting the protection.
- The runs over the stock (`prepareStock`, `freezeReady`, `freezeStock`, `convertStock`,
  `upgradeStock`, the passes of `linkMailboxRoom`) pass over write-protected mails and protected
  rooms, count them (`protected`; moves of mails in `left` with the reason `protected`) and take
  them up again once the protection is lifted. The phase `seats` leaves a protected room as it is
  (`refused.protected`).
- A mailbox administrator holds a mailbox back from fetching with the new switch `fetch: false`;
  missing means fetching, as before. It takes effect once the fetching drone reads the filter
  `fetching` (a drone of an earlier version does not know it), and it has no effect on mailboxes
  of a mailbox connection or with `access` `client`.
- The stock runs refuse a caller who may write none of the mailboxes, also when a protection is
  the reason (`may` says no for a write-protected mailbox): lift the protection first, or run
  them as the tenant administrator.
- **Known limit:** the runs pass over what they can check beforehand (a write-protected object, a
  protected room; write-protected documents are not handed to `dms:alignRooms`). The work of `dms`
  on the loose objects of documents (page images, unpacked parts) when it aligns rooms or moves a
  channel's documents cannot be checked: should `dms` refuse one for a protection, `prepareStock`
  or `linkMailboxRoom` fails and answers the same cursor again. Lift the protection, then run
  again.
- The phase `recheck` of `prepareStock` pages through all top mails and judges them by size
  (filter `recheckScan`), so it moves on over a large stock instead of running out of time.

## Upgrading to module 0.23: kernel 0.13.0-beta.6 first

From 0.23.1 an upgrade does not hang under a room protected against writing: the lifecycle hook
`setup` passes over a mailbox room that is protected (it would refuse the room kind) and counts it
in `protectedRooms`; until the room has its kind the phase `seats` of `prepareStock` refuses it
with the reason `room`, and nobody can be seated there. **Lift the protection of mailbox rooms
before the upgrade**, and protect them again afterwards. A room skipped because it was protected
gets its kind from `prepareStock` once the protection is lifted (phase `roomKinds`, from 0.24.0
with kernel 0.13.0-beta.7).

Upgrade the kernel to 0.13.0-beta.6 or later first (with the feature `host-room-protection`
beside those of 0.22); an earlier kernel refuses the module by its `minKernel`. Under a room protected against writing, imports, sends and the reports of drones and
workers now answer the kernel's `room.protected` (HTTP 400 through module operations on kernel 0.13.0-beta.6, 403 from kernel 0.13.0-beta.7 and mail 0.24.0; tell it by the id) instead of a refusal of the module
(`mail.not_importer`, `mail.not_a_mail`, …); the drones report again once the protection is
lifted. Deactivated accounts are no longer seated: `createMailbox` returns them in
`readers.notSeated`, and the phase `seats` of `prepareStock` keeps their old assignments and counts
them in `refused` (`holder`) until they are switched on again or moved by hand.

Depositing drafts with a mailbox's IMAP password now needs `depositWithPassword: true` at the
mailbox (off when missing), and mailboxes with `access` `imap-oauth` are no longer deposited in.
DavMail and mailbox connections need nothing. The switch exists only from 0.23.0 on, so it can be
set only after the upgrade, and from then on the module refuses a deposit of a password mailbox
without it (`depositJob` and `beginDeposit` answer `mail.no_deposit_way`; the drone reports such a
deposit `failed`). In this order:

1. Stop the depositing drone (the deposits it holds locked are released when their locks end).
2. Upgrade the kernel, then mail.
3. A mailbox administrator sets `depositWithPassword: true` on each mailbox reached with a
   password where drafts are still to be deposited.
4. The tenant administrator calls `prepareStock` (from `after` `"deniedMailboxes:"` is enough)
   until `next` is null: the phase `deniedMailboxes` takes the other mailboxes out of
   `mail-work/imap-proposal`, and the phase `depositRights` ends their queued deposits (`failed`
   with `mail.no_deposit_way`, or `unclear` when an append was begun).
5. Start the depositing drone again.

A drone left running across the upgrade, or a switch set late, makes the queued deposits of
password mailboxes end `failed` (people preview and deposit them again); nothing is appended
without the switch. Turning the switch off later, or changing `access`, ends the mailbox's queued
deposits in the same update (at most 20; the rest `prepareStock` ends); a deposit the drone holds
locked then refuses the update with `lock.held`: stop the drone first, or update again later.

## Upgrading to module 0.22: kernel 0.13.0-beta.5 first

Upgrade the kernel to 0.13.0-beta.5 or later first (with the features `room-kinds`, `seats` and
`query-room`);
an earlier kernel refuses the module by its `minKernel`, a kernel without the features by its
`kernelFeatures`. The lifecycle hook `setup` then gives the room of every existing mailbox the room kind
`mail:mailbox` (in sections of 50 mailboxes; the tenant waits with `module.upgrade_pending` until
it is through). The room keeps its id, placements, assignments and mails and becomes a folder that
shows the mails.

**Back up `readers` of every mailbox BEFORE the upgrade** (for example `GET` each mailbox and keep
the `readers` list): when `setup` gives a room its kind, the kernel derives `readers` from the
room's seats at once, and a room without seats leaves `readers` empty. The stored names are gone
after the upgrade.

The upgrade itself seats nobody and ends no assignment: assignments of `mail:reader`,
`mail:importer`, `mail:drafter` and `mail:sender` at mailbox rooms keep working until
`prepareStock` moves them onto seats. Once per tenant:

1. Take the `readers` you backed up before the upgrade as the list of names to seat.
2. From module 0.22.2 the tenant administrator runs `mail:prepareStock` until it answers
   `next: null` (or from `{"after": "seats:"}` for this phase alone). Its phase `seats` goes over
   every mailbox room, in pages within its time budget:
   - each assignment of `mail:reader`, `mail:drafter` or `mail:sender` at the room: its holder is
     seated on the seat with the same rights (`informed`, `handler`, `responsible`) and the
     assignment ends, both in one order, so the holder never loses the mailbox in between;
   - each own mailbox (`server` `client`, below `mail-private`) whose seat `owner` nobody holds:
     its person, the one account holding the assignments `createOwnMailbox` of an earlier
     version made there (`mail:reader`, `mail:importer`), is seated on `owner`, and those
     assignments end. Until then `createOwnMailbox` refuses that person's address with
     `mail.own_mailbox_unseated`; a former owner who no longer reads their old own mailbox is not
     refused and gets a new own mailbox, so run the phase before the users call it.

   Run it as the tenant administrator: the phase runs in the caller's name and needs `grant` on
   group memberships and on assignments at each mailbox room and the seats' rights there. The
   writes of one call succeed or fail together (one transaction); a call handles at most 25 rooms and 90 operations and
   stops within its time budget, and the next call goes on where it stopped (also inside a room).
   Holders already seated are not seated again; a second run changes nothing. The answer counts
   rooms, not assignments: `done` (rooms changed), `passed` (nothing to do), `skipped` (refused,
   nothing changed), `unchecked` (the caller may not grant at the room and sees nothing to move
   there: not examined), and `seated`, `ended` (holders and assignments) and `refused` by reason:
   `grant` (the caller may not grant at the room), `rights` (the
   caller lacks the seat's rights there), `holder` (no account or group the caller reads, or an
   agent a person invited), `mask` or `profileRooms` (an assignment with a mask or fixed rooms),
   `owner_unknown` (an own mailbox whose person is not clear: no such assignment, or several
   people; their assignments from `createOwnMailbox` stay as they are, as when the owner's seat
   is refused), `room` (a room the module cannot read, without the room kind, or whose seats it
   cannot read), `more` (more assignments at a room than a call could look at, none moved: run
   it again); `firstRefusal`
   names the first one (`mailbox` null when the caller cannot read it). Move what is refused by
   hand: `POST /v1/rooms/{room}/seats/{seat}/holders` with `{"holder": "<id>"}`, then end the
   assignment. Assignments of `mail:importer` (other than the owner's) and `mail:clerk` stay.
   The phase is done only when a run to `next: null` counts `unchecked` 0 in every call: rooms
   counted there were not looked at, and the tenant administrator must run it.
3. Names in the saved `readers` without a seat or an assignment: decide per name whether to seat
   them.
4. Mailboxes from before module 0.7 that never pointed to a room: their room did not get the kind
   (only rooms that mailboxes point to do), so `prepareStock` (phase `mailboxRooms`) gives each a
   new room of the kind below `mail` and moves its mails there. Assignments at the old room no
   longer reach these mails: seat their holders at the new room (the mailbox's `room`).

**The room of a deleted mailbox.** The hook `dropMailboxRoom` deletes it as the module's carrier
in the order that deletes the mailbox, and the kernel ends the room's seat groups, their
memberships and assignments with it. The delete of the mailbox goes through in every case: a
refused room delete would abort it, so the hook deletes the room only when nothing can refuse it,
and otherwise leaves the room as it is. The room stays, with its seats and their holders, when

- another group, assignment or membership lies in it (a direct assignment of `mail:reader` not
  yet moved onto a seat, a membership in a group of another room), because ending those needs
  the right to grant them, which the carrier does not hold (`grants`);
- it lies outside `mail` and `mail-private` (a connection's mailbox), where the carrier cannot see
  them (`grants_unknown`), or the carrier may not delete it (`rights`);
- something else still lies in it or points to it, or a lock or frozen object is in the way
  (`not_empty`, `referenced`, or the kernel's error id), also when an agent a person invited
  deleted the mailbox (`grant.reserved`: such an order ends no seat);
- another live mailbox points to it (`in_use`).

The last phase `leftRooms` of `prepareStock` lists the rooms left standing (`rooms`; `reasons`
gives the code above for each of them as the module finds it at that call, `clear` when nothing
stands in the way any more; `roomsOthers` counts those the caller cannot read). Whoever may grant there ends
what is in the way, unseats the holders if wanted, and deletes the room. Finish step 3 above
before deleting mailboxes, so that their rooms can go with them.

## Upgrading to module 0.21: kernel 0.13.0-beta.3 first

Upgrade the kernel to 0.13.0-beta.3 or later first; this version does not install on earlier
kernels. Code and types are those of 0.20.0-alpha.1; the profile `drafter` gains a block. From
that kernel, moving an object needs `place` and `remove` on one original type of it, and every
other type goes along. The module's carrier holds those rights on its own types, so the move of
a mailbox's mails keeps working. A drafter, however, would now move a mail placed for sending,
sent or received by its right on `mail:Mail`; the profile therefore blocks `place` and `remove`
on `mail:SendOrder`, `mail:SendOrderFailure`, `mail:SendLog` and `mail:Imported` in the module
room. Upgrade kernel and module together: 0.20.0-alpha.1 on kernel 0.13.0-beta.3 lacks the block.
Nothing is to be run after the upgrade.

## Upgrading to module 0.20: `dms` 0.7.0-alpha.22 first, then `prepareStock`

Upgrade `dms` to 0.7.0-alpha.22 or later before this version: the module calls
`dms:alignRooms` with `from` as the owner of the mail types, which earlier versions of `dms`
refuse (`rights.denied` or `dms.foreign_type`), and a refused call aborts the whole request.
Earlier versions moved a mailbox and its channel to another room with `linkMailboxRoom`, but
left its mails, attachments, parts and images in the old room. After the upgrade a tenant
administrator runs `prepareStock` (from the start, or from `{"after": "rooms:"}`) until `next` is
null: its phase `rooms` moves such mails into the room of their mailbox and takes their parts and
images along. Those mailboxes carry no `movedFrom` (the new attribute in which `linkMailboxRoom`
notes the rooms a mailbox lay in), so here a room counts as one the mailbox lay in when the module's
carrier made it and no mailbox points to it now; a mail placed in such a room on purpose is moved
too. A mail the carrier may not move (it carries a type of another module outside the module
room) is named in `mails.left` and stays, as does a follower's placement there. What `dms` passes
over is counted in `mails.skippedCount`. The update adds `mail:Mailbox.movedFrom` to the schema;
the carrier's right to place and remove at the root room now also covers attachments, TNEF
orders, archive PDFs, deposits, sources, delivery events and re-checks (with their failure types). If a run's cursor is lost while a chain of alignments is half
done, align the rest by hand: as an administrator of `dms`, `dms:alignRooms {id, from: [<old
room>], room: <mailbox room>}` for the mail and for each of its attachments, following `next`
until no `more`.

## Upgrading to module 0.19.1: `dms` 0.7.0-alpha.20 first

Upgrade the kernel to 0.13.0-beta.2 or later and then `dms` to 0.7.0-alpha.20 or later
(`dms` needs that kernel) before this version. The module no longer counts the records `dms`
keeps of a document as held by their own module: from that `dms` version they are weak
references, which the kernel never names as blockers and ends itself when a document is deleted.
With an earlier `dms` those records still count as references: every restart of a cut whose
stored parts were rendered is refused for good with `mail.cut_blocked`, `hidden: true` and an
empty `blocked`. That answer, for every such restart, means `dms` is too old: upgrade it.
`freezeStock` and `upgradeStock` likewise keep a deposit preview or archive task held only by a
record of such a `dms`, until `dms` is upgraded. Nothing
is to be run after the upgrade.

## Upgrading to module 0.19: readers of a mailbox are weak

Upgrade the kernel to 0.13.0-beta.2 or later first; this version does not install on earlier
kernels. Nothing is to be run after the upgrade. `readers` of a mailbox no longer keeps an account
or group from being deleted: the kernel ends the link and gives the mailbox a new version. While a
run holds the mailbox (a lock or an open transaction), deleting such an account fails for the
moment with `lock.held` or `order.retry`; repeat it. A mailbox left without readers stays with its
room and mails (see the tenant administration guide, Deleting and references).

## Upgrading to module 0.18: references protect their target

Upgrade the kernel to 0.13.0-beta.1 or later, `dms` to 0.7.0-alpha.15 or later (its delete
guard) and `tpl` to 0.5.0-alpha.3 or later first; this
version does not install on earlier kernels. Nothing is to be run after the upgrade. From that kernel on a delete keeps the object's
links and is refused while a live object of another module points at it (`object.referenced`):
the module releases its own references when a mail, attachment, campaign or letterhead of an
earlier version is deleted (hook `releaseReferences`); references of other modules (tasks,
binders) are released first by whoever deletes (see the tenant administration guide, Deleting and
references).

## Upgrading to module 0.17: letterheads move to `tpl`

Breaking. Letterheads are no longer kept by this module but as template series of the module
`tpl` (a series marked `mail:LetterheadSeries`, see the README, Letterheads).

1. Install `tpl` 0.5.0-alpha.3 or later (and `tasks`) on kernel 0.13.0-beta.1 or later before
   this version (mail 0.17 itself needed `tpl` 0.5.0-alpha.2 on kernel 0.13.0-alpha.3); the module requires it, and the kernel activates `tpl` and `tasks` in
   every tenant where mail is.
2. After the upgrade, let the tenant administrator (someone who manages mailboxes) call
   `mail:prepareStock` with `after: "letterheads:"` until it answers `next: null` (the first call
   only makes the room `letterheads` and answers `madeRoom`). The phase
   `letterheads` makes a series with a published edition 1 in the room `letterheads` below `tpl`
   (made when missing) of every letterhead (one per call, each in a transaction of its own,
   through `tpl:publish`: count on about one call per letterhead), and
   records it at the letterhead, so a second run never makes a second series; `letterheadDrafts`
   moves the drafts that point to one to its series. A letterhead that cannot be published counts
   in `failed` and is named in `firstFailure`; it stays a letterhead of the earlier version. Should
   `tpl:publish` refuse one all the same, the call stops with `mail.letterhead_not_published`
   naming it; its series stays with the draft edition, and the next call publishes it. Should that
   keep failing, let an author mend that edition and publish it with `tpl:publish`.
   Passing over a letterhead with `after: "letterheads:<its id>"` is for emergencies only.
3. Give the authors of letterheads `tpl:author` at the room of their series (with
   `mail:letterheadEditor`, which now only attaches the mark and needs `tpl:user` or `tpl:author`
   at the series' room to see the series; nobody takes the mark off, a letterhead ends with
   `tpl:retire`; from kernel 0.13.0-alpha.4 on, also on 0.13.0-beta.1, a marked series cannot be deleted; from mail 0.18 a new letterhead is a series of kind `letterhead`, which any `tpl:author` makes without this module's right). `mail:Letterhead` and
   `mail:LetterheadFile` stay in the database for the stock; nobody but the module writes them, and
   a later version drops them.
4. Assign `tpl:user` at the room `letterheads` below `tpl` to whoever drafts or sends with a
   letterhead, and to modules holding `mail:mailboxUser`: mail's profiles hold no right in `tpl`
   (so they open no other templates). Without it `send` fails with
   `mail.bad_letterhead` naming the missing right.

## Upgrading to module 0.16: mails freeze last

Received and sent mails are no longer frozen at import or when the drone reports them sent: the
schedule `freezeReady` (every 10 minutes, as the carrier) freezes them once their work is done. The
inbox and archive work are orders the kernel counts, like sending.

- Stop the archiving worker, the TNEF worker and the cutting drone before the upgrade, and update
  them together with the module: they take their work from the filters in the table above, lock
  the orders by their right to write them, and report failed attempts to the kernel. The module
  operations `failTnef`, `failArchivePdf`, `failRecheck` and `retryArchive` are removed; `failCut`
  takes only `restart`.
- The upgrade itself writes nothing over the stock. The schedule `convertStock` turns the work of
  earlier versions into orders every 10 minutes: archive tasks become open archive PDFs of their
  frozen mails (or archive orders of open ones) and are deleted; mails waiting for TNEF get a
  `mail:TnefOrder` at each TNEF attachment and leave `mail-work/tnef`. The tenant administrator
  runs `mail:upgradeStock` once after the upgrade, passing `after: next` and
  `inboxAfter: inbox.next` of each answer, until both are `null`, and while `busy` is true, calls
  again later: only it gives open received
  mails `mail:Imported`, and it reports uncut mails an earlier version gave up to the kernel's
  failure list (`inbox.cutFailures`; retry them there; `inbox.failedCuts` counts those whose
  report was refused, which `retryCut` opens again). Each item is written in a transaction of
  its own: items the kernel refuses count in `inbox.failed` (the first in
  `inbox.firstFailure`) and the others go on; rely on these fields, as the lines the module
  writes to its standard error need not be collected. `upgradeStock` is a one-time migration of
  the whole tenant, written as the module's carrier: a caller who manages any one mailbox may run
  it, but it works on the mails of all mailboxes, and its counts cover all of them; run it as the
  tenant administrator. `inbox.firstFailure` names only an item the caller can read, and never
  the account that holds a lock. Where it is collected, the operator's log (the kernel's standard
  error) names each item passed over with its id and the kernel's full error, the account holding
  a lock included.
- After the upgrade the kernel's sync report may list `requiresUnmet` for `mail:Mailbox`:
  mailboxes of earlier versions carry no `dms:Channel` until `prepareStock` has run its phase
  `channel`. Run `prepareStock` until it answers `next: null`. Mailboxes of mailbox connections
  adopted by earlier versions name the connection's room as an ingest room as well, where the
  fetching drone holds no right: the drone imports into them only after that phase has set
  `mail-private` alone, so run `prepareStock` before starting the fetching drone again.
- Mails now freeze in every folder (`Trash` and `Drafts` too), and never without the archive PDF
  they want.
- A drone or module that reports bounces and complaints (`recordDeliveryEvent`) needs the profile
  `mail:deliveryReporter`. The sending drone may report `not_sent` for an attempt that ended before
  the mail was handed over (`errorId` `setup.*`), which the kernel does not count.
- Sent mails now wait for bounces before they freeze (`bounceWait` of their mailbox, default 30
  days).
- The mail attributes `archivePdfAt`, `archiveTries`, `archiveError` and `archiveRetryAfter` are
  dropped.
- A mailing module whose carrier changes or deletes unsent campaign mails needs `create` on the
  marker `mail:CampaignWrite` at the rooms of those mails.

## Upgrading from module 0.12 (kernel 0.11.x)

Earlier versions; parts of it are changed again by module 0.16 (see above).

The move to kernel 0.12 is one cut: module 0.12 was built for kernel 0.11.x, module 0.13 for
kernel 0.12. Note the profile assignments of drones, workers and mailbox readers before the cut.
After it:

- the upgrade runs the lifecycle hook `setup`, which does no work over the stock; mailboxes without
  a room get one in the first phase of `prepareStock` (mailboxes of connections and mailboxes
  outside `mail` are left as they are);
- install the way module `mail-smtp` (the signed package of the release, see
  [Way modules](#way-modules); before 0.22.1 from source, see
  [Way modules from source](#way-modules-from-source)) and the depositing drone's way module, let
  the tenants activate them, and give each drone
  and worker its profile from the table above, without a room. The profiles `mail:dispatcher`,
  `mail:depositor` and `mail:mailboxReader` no longer exist;
- give the readers of each mailbox `mail:reader` at the mailbox's room (see the
  [tenant administration guide](../tenant-admin/README.md));
- let the tenant administrator call `mail:prepareStock` until it answers `next: null`: it gives the
  remaining mailboxes their rooms and brings the mails, attachments, mailboxes and deposits stored
  before into their rooms and work rooms, queued mails and deposits included. Attachments stored
  before keep their own placement in the room they were created in as well (a known limitation:
  whoever reads that room still reads these attachments after their mail has moved);
- workers of `dms` that make texts of mails and attachments reach them as far as their profile
  reaches the rooms the mails lie in (`mail`, and `mail-private` for mailboxes of connections);
  they write the derived texts of frozen attachments with their own profiles;
- the archiving worker took archive tasks (`mail:ArchiveTask`) from `needsArchivePdf` and
  `readyToArchive` (module 0.13 to 0.15; replaced by archive orders in 0.16);
- after `prepareStock`, let the tenant administrator call `mail:freezeStock` until it answers
  `next: null` (with `dryRun: true` first to count): it freezes the mails stored before that are
  ready to freeze.

`send` now refuses a mailbox without `smtpServer` (`mail.no_smtp`), and `createMailbox` a parent
outside `mail` (`mail.bad_parent`).

### Breaking: archiving worker (module 0.13, earlier versions)

The archiving worker's contract changed with module 0.13 (and again with 0.16, see above):
- `needsArchivePdf` and `readyToArchive` list `mail:ArchiveTask` objects, not `mail:Mail`. The
  worker locks the task and reports with `expectVersions` on the task.
- `archiveJob` answers `archiveTask` as well; `inputs[].object` is still the mail.
- `storeArchivePdf` no longer answers `replaced`; it stores a new frozen archive PDF beside the
  mail and deletes the task. On a mail that is not frozen it gives `mail.not_frozen`.
- The profile `archiver` writes archive tasks in `mail-work/archive`, no longer mails.

Steps then: stop the worker before the upgrade; update it; start it again after `prepareStock`
and `freezeStock` have run.

### Freezing

`freezeStock` cannot be undone: a frozen mail is never unfrozen. Note before running it: mails in
`Junk` freeze too and can then no longer be deleted (spam handling is planned); objects that mails
point to through `concerns` or `duplicateOf` can no longer be deleted while a frozen mail points to
them, and `concerns` of a frozen mail can no longer be changed (tasks, projects and binders that
should relate to a mail later must hold the reference on their side; binders of `dms` 0.5 hold
their documents at the binder and take frozen mails); a sent mail still linked to its
letterhead loses that link, so the letterhead stays deletable; `skipped` counts mails of mailboxes you may not write (another administrator who may write
them must run it as well) and mails in rooms where the module may not freeze
(`skippedFor` says which).

Mails with work left are not frozen: `freezeStock` counts them in `waiting`. A mail whose work
fails for good stays open until the tenant administrators resolve the failure in the kernel's
failure list; discarding it lets the mail freeze as it is (without the unpacked TNEF parts or the
archive PDF). Under earlier versions a mail waiting for TNEF could only be released with
`failTnef` by the TNEF worker's account; that operation is removed.

## Planned

Not built yet: spam handling; showing in the views whether a mail is frozen. See [architecture.md](../architecture.md#planned).
