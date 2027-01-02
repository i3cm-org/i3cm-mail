# Interfaces

How other modules, drones and workers work with mail. Every contract below is a set of operations,
named filters and attributes; nothing is shared beyond them.

## The `dms` module: mails and attachments are documents

`mail:Mail` and `mail:MailAttachment` extend `dms:Document`. Everything that works on documents
works on them: their files, the texts `txt`, `html`, `md` and `mdplain` (the module writes the first
three; `dms` cuts `mdplain` from `md`), `title`, `documentDate`,
`concerns`, `contentHash` and `duplicateOf`.

- A module that relates its objects to a mail or an attachment uses a reference of its own type
  (an attribute that points to the mail). `concerns` of `dms:Document` works only until the mail
  freezes; `mail` writes neither and offers no operation for it. Attachable types of other
  modules stay free at a received or sent mail until it freezes.
- Workers of `dms` that make texts of documents (Markdown, text recognition) also reach
  attachments, as far as their profile reaches the rooms the mails lie in (`mail` with the mailbox
  rooms below it, and `mail-private` for mailboxes of mailbox connections). Received and sent mails
  freeze last, once the module's own work on them is done (see "Freezing" below); the workers of
  `dms` write the derived texts (`md`, `mdplain`) of attachments, also frozen ones, with their own
  profiles (`derive`). The module waits for no renderer or unpacker of `dms`; a failure of another
  module hanging at a mail or its parts holds the freeze back until it is resolved.
- Page images and unpacked archive parts of a frozen attachment are loose objects of `dms` 0.5,
  objects of their own beside the attachment (`looseImages`, `looseParts`); they do not freeze with
  it.
- `contentHash` of the documents `mail` creates is set by `dms` in its own content hook; the guards
  of `mail` let an update that writes only `contentHash` pass.
- A mail relinked to another mailbox moves into that mailbox's room. Afterwards the module lets
  `dms` align the rooms of the loose objects of the mail's attachments, also those of embedded
  mails: it calls `dms:alignRooms` as its carrier, at most 50 ids per call, the call's `next` passed on
  while it answers `more`, at most ten calls per 50 ids (loose objects still left then stay in
  the old rooms until a later `dms:alignRooms` for the attachment). Without the operation (a
  kernel that does not offer it, or `dms.unknown_operation`) nothing is aligned.
- Rights: a right on `mail:Mail` does not cover the inherited document part. Every profile of the
  module that reads or writes mails names `dms:Document` as well; profiles of other modules must do
  the same.
- `mail:ArchivePdf` is deliberately not a document, so document workers leave it alone.
- A module that relates its objects to a frozen mail keeps the reference on its own side (an
  attribute of its type pointing to the mail): the mail itself can no longer be written. Linking
  and unlinking such a reference needs write on the module's own object only, gives the mail no
  new version and passes no hook of `mail`. At a frozen mail the kernel refuses `concerns`,
  `mailbox`, `carrier` and `duplicateOf` (`object.frozen`), and the deletion of the objects they
  point to; the hooks of `mail` let these pass so that the caller sees the kernel's error.
- Binders: `dms` 0.5 holds a binder's documents in `items` at the binder, so frozen mails can be
  filed into binders; the module takes no part in it.

- Inbound channels: a mailbox is a channel of `dms` (`mail:Mailbox` requires `dms:Channel`, kind
  `mailbox`). The module calls, only where the kernel offers them (a failed call aborts the order):
  `dms:adoptChannel` as its carrier, after creating a mailbox (in the same operation, once the
  mailbox lies in its room), whenever a mailbox's room changes, and for mailboxes of earlier
  versions (the phases `mailboxRooms` and `channel` of `prepareStock`; `setup` adopts nothing);
  and `dms:mayIngest` in the caller's identity in `import`, so
  that the channel lists of `dms` (`myChannels`) and the import answer alike. `import` answers a
  paused or retired channel with the ids of `dms` (`dms.channel_paused`, `dms.channel_retired`).
  The list of a mail channel's documents is the list of its mails (`mailbox = <id>`); the module
  does not set `channel` on mails. The channel's readers stay empty; readers of a mailbox hold
  a seat of its room (room kind `mail:mailbox`), and the mailbox's `readers` are derived from the
  seats.

Other modules import the types from `@i3cm/mail` (`i3cm/index.ts`).

## Importers

An importer (a fetching drone, a tool, an agent) fetches messages itself and calls `mail:import`
with the original as an upload handle (`upload`, or `ticket`), the mailbox, and `receivedAt`,
`folder` and `flags` as the server gave them. A fetching drone gets the profile `mail:fetcher`,
assigned without a room: it reads mailboxes (in `mail` and `mail-private`) and may create mails
there, but reads no mail; `import` checks its right at the mailbox's room and then searches duplicates
and writes as the module's carrier. An importer that should also read the mails gets `importer`
instead. The drone's way module `mail-imap` brings no profile yet. From 0.24.0 a fetching drone
that follows this interface reads the mailboxes it fetches from the filter `fetching`: `fetch` not
`false` (a mailbox administrator holds a mailbox back with `fetch: false`; missing counts as
fetching), no mailbox connection and no person's own mailbox (`access` `client`). The switch takes
effect only with a drone that reads that filter; a drone of an earlier version reads the
mailboxes through its profile and does not know the switch. It has no effect on mailboxes of a
mailbox connection or with `access` `client`, which the filter leaves out whatever `fetch` says:
what reaches those (below) is not held back by it. `import` does not refuse a mailbox
with `fetch: false`: the mails of a fetch under way when the switch went off still arrive. Every mail goes as the original
alone, whatever its size: a mail the module cannot read or cut itself (over 16 MiB, beyond its
limits of objects, nested mails or MIME parts, or unreadable) is stored uncut and cut by the cutting drone (see below; `cut: "pending"`,
`waiting: "cut"` in the answer). The importer does not cut mails; `stripped` and `parts` are taken
only as a transition from earlier importers ([ops.md](ops.md#import)). `mail.duplicate` means the mail is
already stored in the mailbox's room; `params.existing` names only its id. An original in another
mailbox (`duplicateOf`) may be found as the module's carrier, but it is named in the answer and
linked only when the caller reads it; otherwise the answer carries `null` and no link is written,
so a fetcher, which reads no mails, gets none. After `mail.duplicate` the importer records where
it found the mail as well with `addSource {mail, origin, account?, path?, folder?, folderUse?,
direction?}` (also at a frozen mail). A source is a place: the account (compared without case)
and the path tell it apart, not how the mail came. The same place twice writes nothing, whatever
`origin` says, nor does the provenance the mail's own import recorded: the same mail brought first
by the fetching drone and then by a mail program from the same folder of the same account makes no
new source, nor the other way round, nor a new version of the program. An importer that lost the
answer of an import and tries again gets `mail.duplicate` for its own mail, and `addSource`
answers `created: false`, `source: null`. For the repeat to be recognised the importer must give
the same account (or none: without `account` the account of the mail's mailbox counts, the one
`import` records) and as `path` the same folder it gave at the import, or, if it gave none, the
same filename; an absent `path` is not guessed. The origin a source records is the one of the
first call at that place.

A stored mail stays open (`frozen: false`) and is frozen later by the module's schedule, once its
work is done. `waiting` names what it waits for: `cut` (the cutting drone), `tnef` (the TNEF
worker), `recheck` (a re-check of a stripped copy), `archive` (its archive PDF) or `null`
(nothing: it freezes at the next run). Every folder freezes, `Trash` and `Drafts` too: the folder
is free and exempts nothing.

Further parameters for importers:

- `origin`: who brought the mail, as free text of 1 to 200 printable characters (else
  `mail.bad_origin`, 400): the importer's name and version, recommended as the program and its
  version, then ` / ` and the delivering tool and its version, for example
  `Thunderbird 153.9.0 / i3cm-thunderbird 0.1.96`; a tool that is the program itself gives one
  part only (`i3cm-imap-drone 0.4.0`). The words of earlier versions `import`, `imap` and `client`
  stay valid and keep their meaning; `import` when missing. It is kept in `mail:Imported`
  (`importedVia`) with the mailbox account, the folder or file name and the time of the import,
  and shown as it is written (the old words by their names). No right, filter or branch of the
  module depends on it: what a mail program delivers is told by the mailbox (`access` `client`),
  what a drone fetches by the caller's rights, and a source by its place.
- `folderUse`: the folder's special-use marker as the server (RFC 6154) or the mail program names
  it, one of `inbox`, `sent`, `drafts`, `trash`, `junk`, `archives`, `all`, `templates`,
  `outbox` (else `mail.bad_folder_use`, 400). A fact about the folder, not a direction. Give it
  whenever the server or program names it, together with the real folder path (`Papierkorb`,
  `INBOX.Entwürfe`): a mail with `folderUse` keeps that name (`prepareStock` renames localized
  drafts and trash folders only of mails without it). Kept at the mail beside `folder`, free like
  `folder`.
- `direction`: `in` (received) or `out` (sent by the owner of the mailbox), else
  `mail.bad_direction` (400). Give it only when you sent the mail yourself or know the direction
  otherwise than by the folder: a `\Sent` folder is no proof, mails can be moved there. Importers
  bring no heuristic of their own; the module's is the one.

### The direction of a mail

Every mail carries `direction` (`in` received, `out` sent or written here) and `directionBy`, where
it came from, both written only by the module:

- `importer`: the importer gave `direction` (`import`, `addSource`).
- `module`: a mail written here (`draft`, `reply`, `forward`, `send`, `compose` with `original`,
  `sendRendered`, the mails of a campaign): always `out`.
- `heuristic`: guessed by the module, in this order:
  1. `folderUse` given: `sent`, `drafts`, `outbox`, `templates` give `out`; `inbox`, `junk` give
     `in`; `trash`, `archives`, `all` say nothing of the direction: on with step 3, the folder's
     name is not looked at.
  2. `folder` given: a folder of sent mails or drafts gives `out`, any other folder (`INBOX`, its
     subfolders, archives) `in`. A sent or drafts folder is the one the mailbox knows
     (`draftsFolderName`, `draftsFolder`), else one of the common names, compared without case
     with the last level of the name (after a hierarchy prefix such as `INBOX.`, `INBOX/` or
     `[Gmail]/`): Sent, Sent Items, Sent Messages, Sent Mail, Gesendet, Gesendete Elemente,
     Gesendete Objekte, Drafts, Entwürfe.
  3. `From` is an address of the mailbox (`account`, `sendFrom`, `smtpAccount` where they are
     addresses, compared without case on the address part) and none of the mailbox's addresses is
     in `To`, `Cc` or `Delivered-To`: `out`. A mail the owner sent to themselves (also through a
     distribution list that delivered it back) is `in`.
  4. Otherwise `in`.

A mail stored uncut is guessed from its folder alone and guessed again with its header when the
cutting drone reports it; nested mails are guessed from their own header, without a folder. At a
stored mail (`addSource`, not frozen) an importer's `direction` replaces a guessed one, also at a
repeat that records no new source; a guessed one is guessed again when `folder` or `folderUse`
were just filled in; a missing `folder` and `folderUse` are filled in, present values are never
overwritten. Two importer values that contradict (or an importer's against the module's): the
first stays, and the new source records the finding (`mail:Source` with `direction` and
`directionConflict: true`); the importer gets no error, and the answer says
`directionConflict: true`. At a frozen mail nothing is filled in or changed. Mails stored before
0.27.0 get their direction from `upgradeStock` (by the same heuristic over the stored data, without
`Delivered-To`, which is not stored; mails written here `out` by `module`); frozen ones keep
none.
- `archive: false`: the mail gets no archive PDF (for example a mail program's own copy that is
  archived elsewhere).
- `archivePdf: {ticket, sha256}`: an archive PDF made elsewhere (an importer of a mail archive)
  goes along; it is stored beside the mail, frozen, in the same order, and the answer names it in
  `archivePdf`. For a mail already stored, `attachArchivePdf {mail, ticket, sha256}` does the same
  (also at a frozen mail; the caller needs the rights of `import` at its room).

A received mail is not sent: an order to send at a mail carrying `mail:Imported` is refused
(`mail.imported`); forward it, or make a new draft of it.

Imports into one mailbox are not serialised: two imports of the same mail at the same moment can
both be stored. A fetching drone must not import the same message twice in parallel (for example
from two workers on the same folder); it imports one message after the other per mailbox, or
divides the messages between its workers.

A fetcher assigned without a room reaches the mailboxes of mailbox connections through its right
in `mail-private`: the mails of such a mailbox are created in `mail-private` and placed in the
mailbox's room by the module, so the channel of a connection mailbox names only `mail-private` as
its ingest room (`dms:mayIngest` asks for the right to create mails and attachments in every
ingest room), and the fetcher needs no right in the connection's room. An `importer` acts at `mail`
when assigned without a room; to import into a connection mailbox it needs the right to create
mails and attachments in `mail-private` (as the fetcher has it). Channels adopted by earlier
versions with both rooms are set to `mail-private` alone by the phase `channel` of `prepareStock`.

### What an importer does with each answer of `import`

Every answer of `import` falls into one class, which tells an importer what to do next. A
**final** answer is the same however often the importer tries again; a **pending** one may change
(after a wait, or once the cause is gone).

| Answer | Status | Class | Final | The importer |
|---|---|---|---|---|
| success (`{mail, ...}`) | 200 | `done` | yes | goes on; with the kernel's `Idempotent-Replay: true` it is a replay of an earlier success (`replayed`) |
| `mail.duplicate` | 409 | `duplicate` | yes | records where it found the mail (`addSource`) and goes on |
| `integrity.not_unique` (kernel) | 409 | `duplicate` | yes | not an answer of `import` since module 0.13: the key is no longer declared unique per room, so two imports of the same mail at the same moment are both stored (see below). Should it come, it is taken as `mail.duplicate`, without `params.existing` |
| `mail.bad_params` | 400 | `skip` | yes | leaves this message and reports it; the call is wrong for it (see `params.param`) |
| `mail.too_large` | 422 | `skip` | yes | only for `base64` over 16 MiB: give the original as `upload` instead, which takes any size |
| `module.content_too_large` (kernel) | | `skip` | yes | as `mail.too_large` |
| `mail.not_a_mailbox` | 404 | `stop` | yes | stops for this mailbox: the id is not a mailbox, or the mailbox has no room |
| `mail.not_importer` | 404 | `stop` | yes | stops for this mailbox: no right to store mails there |
| `mail.cannot_freeze` | 422 | `stop` | yes | stops: the target room lies where the module cannot freeze mails (outside its rooms) |
| `rights.denied`, `object.not_found` (kernel) | 404 | `skip` | yes | leaves this message; many in a row mean a configuration error: stop |
| `room.unknown` (kernel, since 0.13.0-alpha.2 also for a room the caller cannot read) | | `skip` | yes | as `rights.denied` |
| `auth.invalid_token` (kernel) | 401 | `stop` | no | renews the token once, then stops |
| `module.timeout` (kernel) | | `retry` | no | tries again two or three times with a growing pause, then `skip` (the server never repeats it) |
| `mail.order_result` | 400 | `retry` | no | tries again later: the kernel answered the module unexpectedly |
| `order.aborted`, `order.retry`, `tenant.busy`, `version.changed`, `idempotency.in_progress` (kernel) | 400, 409 | `retry` | no | transient: tries again with a growing pause, the same `Idempotency-Key` where it gave one (the kernel frees a key after a failure). Never `skip` for good: the message stays open and is tried again later, however often it takes |
| `module.upgrade_pending`, `lock.held` (kernel) | 409 | `wait` | no | waits and tries again later: the module does not take part in the tenant until the operator synchronises it, or an object is locked (up to an hour); never `skip` for good, nothing is lost |
| `dms.channel_paused` (from 0.15) | | `wait` | no | waits and tries again later; nothing is lost |
| `dms.channel_retired` (from 0.15) | | `stop` | yes | stops for this mailbox for good |
| `room.protected` (kernel, from kernel 0.13.0-beta.6; passed on from mail 0.23.0) | 403 | `wait` | no | transient: the object, or the room it is written in, is protected against writing; reports again later, once the protection is lifted, and never redoes the work outside because of it (no second fetch, append or send). From mail 0.24.0 (kernel 0.13.0-beta.7) it is 403 on every path, through module operations and for a failed attempt reported without a lock (`fail`) as well; tell it by the id all the same. Met at an object a drone holds work on, it is a fault of operation (someone protected a room while work was open): log it, pause, report again |
| `mail.connection_unavailable` (`createConnectionMailbox`) | 404 | `stop` | yes | stops for this connection: the caller cannot read it |
| `mail.connection_unplaced` (`createConnectionMailbox`) | 422 | `stop` | yes | stops for this connection: it lies in no room of its own or in more than one; not worth a retry until it is placed in exactly one |
| any other `error_id` | | by status | | 5xx `retry`, anything else `skip`; an unknown id is never a reason to stop |

The class decides, not the status: where the status is left open, it is the kernel's or `dms`'s.

**Protected rooms.** From kernel 0.13.0-beta.6 a room can be protected against writing; every
write there is refused with `room.protected` (403, `params.room` the protecting room, `params.art`
the art), and `may` answers `false` there. From kernel 0.13.0-beta.7 (mail 0.24.0) only an
object's own placements (created, placed or moved there) lift a protection: an object none of
whose own placements lies outside a protected area, and that lies in one (also through its whole,
as an attachment through its mail), is write-protected. It is then not written, frozen, hidden,
given a type, or placed or moved anywhere else, and the kernel names the protecting room in
`protectedBy` of its view, the same for every caller. An object with an own placement outside
(a queued mail or deposit placed in the way's work room) stays writable through the rights there.

From 0.23.0 the module passes `room.protected` on wherever its own check of a right would have
refused instead (`import`, `send`, `cancelSend`, the reports of the drones and workers: `sent`,
`beginAttempt`, `recordAttempt`, `beginDeposit`, `deposited`, `storeArchivePdf`, `addTnefParts`,
`cutMail`, `failCut`, the re-check reports, `attachArchivePdf`; from 0.24.0 `linkMailboxRoom`;
from 0.25.1 `addSource`, with the rule of `import`, and `createMailbox` for a protected
`parent`). From 0.24.0 it answers with the
object's `protectedBy`; for an object that is not write-protected but refuses the caller because
the caller's rights lie only inside a protected area, it reads the protection of the object's
rooms (`room-protection`, in the caller's identity; of a work room, and of a room of the module's
own below `mail` or `mail-private` the caller cannot ask about, as the module's carrier; for a
mailbox of a mailbox connection also `mail-private`, where its mails are created). It answers
`room.protected` instead of `mail.not_importer`, `mail.not_a_mail`, `mail.not_dispatcher` and the
like. Only a caller who reads the object (the mailbox for `import`, `addSource` and
`linkMailboxRoom`, the parent room for `createMailbox`) learns of it; one who does not gets the
module's refusal as before. A mailbox that also lies in an unprotected room by a placement of its
own (one that deposits with the password lies in a work room) carries no `protectedBy`, yet a
caller whose rights lie only inside the protected mailbox room is refused: the kernel counts a
right under a protection only along a path outside protected rooms. From 0.25.1 `addSource` finds
that case through the rooms the mailbox's mails go to (as `import`), `linkMailboxRoom` through the
rooms the mailbox lies in (the module's work rooms left out) and the room it points to; both ask
only after `may` said no, so they never answer `room.protected` where the kernel would allow. The
mailboxes page notes it where `_may` says the caller may not write the mailbox and a room of the
mailbox is protected. `params.id` is always the id the caller gave (for `addSource` the mail):
under a protection of the mailbox's room a reader of the mailbox learns that the mailbox is
protected, and, at `addSource`, that the id it gave names an object of that mailbox; nothing about
other mails, and a caller who does not read the mailbox learns nothing. Its `params` are the module's `{room, art, id, hint}`, not the
kernel's (`type`, `op_index`). Unlike the kernel, which gives a caller who would lack the right
anyway its usual refusal, the module cannot tell that case apart: such a caller gets
`room.protected` too, so under a protection both answers may be transient. A write the module
makes as its carrier into a protected room fails with the kernel's own `room.protected`.

For every caller the class is `wait`: transient, report again later, never redo the work outside
(a fetch, an append, a send) because of it. At an object a drone holds work on it is a fault of
operation: someone protected a room while the work was open. The drone logs it, reports again with
a pause and does not hold up its other jobs meanwhile. The only exception is the sending drone
after the SMTP server accepted the mail: it keeps its journal of the accepted send until
`recordAttempt` goes through, however long the protection lasts. A protection of the mailbox's
room alone does not keep a job from a drone when the mail or deposit lies in the way's work room
by a placement of its own: it is not write-protected then, and the drone's reports go through the
rights of the work room. A mail that lies only in protected rooms answers `room.protected` to
`beginAttempt` as well, and the drone starts no attempt.

The runs over the stock (`prepareStock`, `freezeReady`, `freezeStock`, `convertStock`,
`upgradeStock`, the passes of `linkMailboxRoom`) pass over write-protected objects and protected
rooms, count them (`protected`, in `prepareStock` moves `left` with the reason `protected`), move
their cursor on and find them again once the protection is lifted; they neither fail nor write a
log line per run for them.

Since version 0.14 `import` refuses no message for its content: one the module cannot read or cut
(`mail.unparsable`, `mail.too_many_parts`, a MIME limit) is stored uncut and cut by the cutting
drone (`cut: "pending"`), and a message without a date gets the time of the import (warning
`mail.no_date`). These ids appear only as warnings, never as the answer of `import`. The nesting
depth is no such limit: a mail nested deeper than three levels is kept as an attachment
(`message/rfc822`) of the mail that contains it (warning `mail.depth_exceeded`), and the mail is
cut as usual ([ops.md](ops.md#import)).

**A stable name.** An importer that has a stable key of its own for a message (for example the id
a mail program keeps) gives it as `filename` (`<key>.eml`); the stored original carries that
name, so a later look finds the message by it.

**Reporting to the channel.** An importer reports what it could not take to its channel
(`dms:reportChannel`, a contract of `dms`). For a mail, `ref` is the Message-ID without angle
brackets, or `mail-id:` followed by a substitute id when the message has none; `code` is the
`error_id` of the answer or a code of the importer's own, under a prefix of its own (for example
`thunderbird.account_missing`, `thunderbird.folder_missing`, `thunderbird.read_failed`,
`thunderbird.locked`). After a `stop` nothing is reported as rejected.

## The sending drone

Since 0.16 sending is an order on the mail: `send` (and `sendRendered`) attach the processing type
`mail:SendOrder` to the mail, together with its `mail:SendLog`, which keeps every attempt and the
outcome and stays when the order ends. `mail:SendOrder` carries `@retries(5)`: the kernel counts
failed attempts, lets the order wait between them, and after the fifth attaches the failure
`mail:SendOrderFailure` (failure context `mail:send`), which stands in the administrators'
failure list until it is discarded. The module keeps no counters of its own.

A drone account with the profile `mail-smtp:dispatcher` of the way module `mail-smtp`, assigned
without a room (see the kernel's drone documentation). It reads mailboxes and campaigns in `mail`
and `mail-private`, and in the work room `mail-work/smtp`, where the module puts every mail that
carries an order (filter `sendWork`), it reads the mails, their attachments and send logs and
reads and writes their orders. Its write right on the order serves only the write lock it takes
the mail by and its report of a failed attempt to the kernel; the order and the mail are changed
only by the module's operations below, as the carrier:

1. Learn of orders through events of `@mail:needsSend` (orders neither failed nor unclear); take
   them by lock from `@mail:readyToSend` (`POST /v1/locks` with the filter; poll it as well). It is
   the send window: the first ten orders per mailbox (`lane`), single mails before the mails of a
   campaign (`bulk`), each by `since`, without those of a paused or cancelled campaign. The kernel
   leaves out orders whose failure is open and orders that wait after a failed attempt. A lock
   that expires counts as a failed attempt: release it when you do not send.
2. `mail:sendJob {id}` gives `{attempt, eml, messageId, rcpt, mailbox: {id, smtpServer,
   smtpSecurity, account, secretRef, sendFrom, rate}, sentCopy: {wanted, folder}, resendIfUnclear,
   sendRate, started?}`: the number of this attempt, the stored message (base64), the envelope
   recipients, the mailbox's SMTP settings and pace (mails per minute), whether to append the sent
   message to the IMAP sent folder (`folder` null: the server's sent folder). `started` is present
   when an earlier holder noted an attempt it never reported. A refusal that is final for the mail
   (`mail.no_recipient`, `mail.no_sender`, `mail.no_smtp`) carries `params.attempt` (the next attempt) and
   `params.final: true`: report `recordAttempt {id, attempt, result: "failed", final: true}` under
   that number, without `beginAttempt` and without a report to the kernel; the order ends. A
   refusal without `final` (for example `mail.campaign_paused`): release the lock, report nothing.
   An answer with `send: false` carries no message: release the lock, send nothing, report
   nothing. It comes with `state` `sent` (the mail was reported sent already) or `unclear` (the
   mailbox has no SMTP server and an earlier holder began an attempt it never reported; the module
   recorded that attempt unclear, and a person decides).
3. `mail:beginAttempt {id, attempt}` before talking to the server: the module notes the attempt at
   the order (`started`). A drone that finds `started` in the job and has no journal of its own
   that tells what became of that attempt reports it `unclear` (step 5) instead of sending.
4. Send the message unchanged: envelope sender the mailbox's sender address, recipients `rcpt`.
   Credentials come from the drone's own environment, named by `secretRef`; the module never holds
   secrets.
5. `mail:recordAttempt {id, attempt, result, serverAnswer?, errorId?, message?, final?, sentCopy?,
   rejected?, at?}` with `result`:
   - `sent`: the server took the mail (`rejected` names recipients it refused while it took the
     mail for the others; `sentCopy` `ok`, `failed` or `skipped`). The module closes the send log
     `sent`, detaches the order, sets `sentAt`, sets the end of the wait for bounces
     (`bounceUntil`) and attaches the mail's archive order; the schedule freezes the mail later.
   - `retry` (a 4xx answer, a connection error): recorded; then report the failed attempt to the
     kernel with `POST /v1/objects/{id}/fail` on `mail:SendOrder` (message, `final: false`), and
     release the lock. The kernel decides when the order is offered again.
   - `failed` with `final: true` (a 5xx answer): the module closes the send log `failed` and
     detaches the order in the same call; do not report it to the kernel. Without `final` as
     `retry`.
   - `unclear`: the module either answers `{resend: true, attempt}` (the order asks to send again
     without asking, `resendIfUnclear`): send again under that number, from step 3; or holds the
     order for a person (`resolveUnclear`), and it leaves `needsSend`. An order sends again at
     once only once: a second unclear attempt of the same order always waits for a person. While
     it waits, a drone whose journal later shows that the server took the mail may report `sent`
     for that same attempt: the module takes it as `resolveUnclear` with `sent` would. A report
     refused with `room.protected` (see *Protected rooms* above) is not recorded: the drone keeps
     it in its journal and reports again later. A drone that loses that journal meanwhile, and
     reports the attempt `unclear` at last, may make an order with `resendIfUnclear` send the mail
     a second time.
   - `not_sent` with `errorId` `setup.*` (for example `setup.login`, `setup.connect`): the attempt
     ended before the mail was handed over (no `DATA`). The module records the entry (it replaces a
     `not_sent` entry before it and counts `repeats`), takes `started` and the send log's `begun`
     off and leaves the order waiting; the number is used up (`sendJob` hands out the next one),
     but the attempt is not counted: do not report it to the kernel, release the lock and take the mail again after a
     pause of the drone's own (a lasting setup error, a wrong password, keeps recurring until it
     is fixed). After 20 repeats in a row a further `not_sent` is refused with
     `mail.report_to_kernel` (409): report that attempt as `retry` and to the kernel (`fail`), which
     counts it, so a lasting setup error ends in the failure list. An `errorId` of another kind is
     `mail.bad_params`.
6. A report under another number than the one the order waits for is `mail.stale_attempt` (409):
   ask `sendJob` again. The same report again answers as the first time (`repeated: true`).
   `mail.not_waiting` means the mail carries no order (taken back, or reported already).
   `rejected` is also kept as the list `rejected` of the send log (the last attempt).

The drone writes nothing else. A mail of a paused campaign is refused by `sendJob`
(`mail.campaign_paused`): release the lock and report nothing, neither to the module nor to the
kernel; no attempt is counted and the order leaves the window while the campaign is paused. A mail
of a cancelled campaign (`mail.campaign_cancelled`): release the lock and drop it. A retired
mailbox (`mail.mailbox_retired`): release the lock.

A mail of a cancelled campaign whose attempt was begun (`beginAttempt`, then the drone stopped
before its report) is never offered again (`readyToSend` leaves out cancelled campaigns, and
`sendJob` refuses it), and nobody can take it back while the attempt is open: `cancelCampaign`
only counts it (`started`), `withdrawSending` answers `mail.send_started`, and `deleteCampaign`
stays `mail.campaign_in_use`. Its way out is the report of that attempt: the account of the
sending drone (or a person working with it) reads the number from the order (`started.attempt`
of `mail:SendOrder`) and calls `recordAttempt` with it, from the drone's journal:

- `sent` when the server took the mail: the mail counts as sent and freezes as usual;
- `not_sent` (with an `errorId` `setup.*`) when the mail was never handed over, or `failed` with
  `final: true` when the server refused it: `started` comes off; the next `cancelCampaign` takes
  the order back (`not_sent`), or the order has ended (`failed`);
- `unclear` when the journal cannot tell: the order waits for a person, who decides with
  `resolveUnclear` (`sent` if the mail is known to have gone out, else `withdraw`). Until then
  `cancelCampaign` leaves it (it counts it in `unclear`), `withdrawSending` answers
  `mail.send_unclear`, and `deleteCampaign` stays `mail.campaign_in_use`.

Then `cancelCampaign` reports `started: 0` and `unclear: 0`, and `deleteCampaign` goes on. An order
sent again after an unclear attempt (`resentAt`) may have gone out once already: `cancelCampaign`
does not take it back but marks it unclear (`unclearAt`), for a person to decide the same way.

The switch `FINAL_FAILURE_ENDS_ORDER` of the module decides step 5 for `failed` with `final`.
It is on: a final answer of the server ends the order at once, without a failure in the
administrators' list (the kernel lets a module detach its own processing type while no failure
of it hangs), and the drone must not report that failure to the kernel. If it is turned off, the
module only records such a report, and the drone reports the failure to the kernel with
`final: true`.

Failures of the kernel (`mail:SendOrderFailure`) are resolved in the tenant administrators'
failure list, not by the module: the module only reads them (its carrier, and `reader`), to know
that one hangs. While it hangs the order stays: `withdrawSending` answers `mail.failure_open`,
`cancelCampaign` leaves the mail (`failing`), and a late `recordAttempt` with `sent` is recorded
in the send log (outcome `sent`, `sentAt`) with the warning `mail.failure_open`, but the order
stays and the mail is not frozen until the failure is discarded. Discarding it detaches the order;
the module then settles such a mail as sent, and otherwise records the outcome `failed`,
with an `unclear` entry when an attempt was begun (`begun` of the send log) and never reported.
If the failure is resolved otherwise and the order is offered again, it is never sent twice:
`beginAttempt` answers `mail.not_waiting`, and `sendJob` ends the order itself and answers
`{mail, state: "sent", send: false, hint}` without a message (release the lock, send nothing).

A report repeated after its order ended (`sent`, or `failed` with `final`) no longer finds the
drone's right at the mail: the module then asks for the drone's marker `create@mail:Report` in
the work room `mail-work/smtp` (profile `mail-smtp:dispatcher`) and answers the repeated report as the first time (`repeated: true`),
or `mail.not_waiting` for a new number. A repeated `unclear` of an order that sends again answers
`resend: true` and the next attempt again.

Mails queued by earlier versions (`sendStatus` `queued`, no order) are not handed out by `sendJob`
(`mail.not_waiting`). The upgrade itself writes nothing over them (the lifecycle hook
`upgradeSending` only reports `pendingStock` and `pendingUnheld`). The schedule `convertStock`
(every 10 minutes, as the carrier) turns those no drone can hold (failed ones, and queued or
cancelled ones outside the send window of earlier versions) into orders and send logs, 50 per
run. The mails in the old send window it leaves: a drone of an earlier version may still send
them from `readyToSendStock` and report with `sent`, as before. **A mailbox administrator must stop
that drone and then run `upgradeStock` while `next` is set**; nothing else turns them.

### Sending for others: attaching the order

A module or a person with the profile `mail:sender` at the mailbox's room may also send a draft by
attaching `mail:SendOrder` to it directly, at most with `resendIfUnclear`. The module then does
what `send` does: it checks the draft, builds the message and fills in the order (`placeSendOrder`).
Only the module detaches the order: `withdrawSending` takes the mail back, a direct detach is
refused (`mail.module_only`), for administrators too. The one exception is the kernel's own
identity (the nil account), in which it discards an order's failure: until the kernel marks a
discard as such, every detach in that identity is let through. It means "the kernel writes", not
only a discard: the kernel's cleanup when a module is deactivated or removed runs without an
account too. The hook `onSendOrderDetached` then records the outcome. The transaction
hook `checkSending` refuses an order at a mail sent already (`mail.already_sent`), at a received
mail (`mail.imported`), or at one whose deposit to the drafts folder is queued
(`mail.deposit_queued`).

What other modules may read (profile `mail:reader`):

| Filter | Type | Meaning |
|---|---|---|
| `needsSend` | `mail:SendOrder` | waiting for the drone (neither failed nor unclear) |
| `readyToSend` | `mail:SendOrder` | the send window |
| `sendUnclear` | `mail:SendOrder` | an attempt was unclear; a person decides (`resolveUnclear`) |
| `sendFailing` | `mail:SendOrder` | the kernel's failure hangs (failure list) |
| `sendFailed` | `mail:Mail` | the last order failed (final answer, or its failure discarded) and the mail carries no new one |
| `sent` | `mail:Mail` | sent (send log, or `sendStatus` of earlier versions) |

`mail:SendLog`: `placedBy`, `placedAt`, `outcome` (`sent`, `failed`, `withdrawn`, `unclear`),
`outcomeAt`, `confirmedBy` (who counted an unclear attempt as sent), `lastAttempt`, `entries`
(`attempt`, `at`, `result` `sent`, `retry`, `failed`, `unclear` or `resent`, `serverAnswer`,
`errorId`, `message`, `sentCopy`, `rejected`), `bounceUntil`, `bouncedAll`, `lastBounceAt`,
`events` (bounces and complaints while the mail is open).

### Delivery events

A module or importer that learns of a bounce or complaint (a delivery status notification it
imported, a feedback loop) records it with `recordDeliveryEvent {mail, kind, recipient?, at?,
source?, report?}` (`kind` `bounce` or `complaint`). The caller reads the mail and holds the
marker right `create@mail:DeliveryReport` at it: its profile includes `mail:deliveryReporter`
(else `mail.not_a_mail`); the reporting account is kept with the event (`reportedBy`). While the
mail is open the event goes into its send log, expecting the version read (`version.changed`:
call again); the log keeps the newest 200 events and counts all (`bounces`, `complaints`); a
bounce of every envelope recipient closes the log, so the mail freezes before `bounceUntil`.
After the freeze the event becomes a `mail:DeliveryEvent` pointing to the mail, frozen at once;
a frozen mail whose room cannot be told is `mail.room_unknown` (409). The
filter `bounced` lists bounced mails either way. A mail sent waits for bounces for `bounceWait`
days of its mailbox (1 to 365, default 30) before it freezes.

## The depositing drone

A drone account with the profile `mail-imap-proposal:depositor` of the way module
`mail-imap-proposal` (not part of this repository), assigned without a room (plus `mail:fetcher`
when it also fetches). It reads mailboxes in `mail` and `mail-private`, and reads and writes the
deposits in the work room `mail-work/imap-proposal`; it reads no mails or attachments. The module
puts there every queued deposit of the way `mail-imap-proposal` and every mailbox the drone may
deposit in (filter `reachedOverImap`).

Which mailboxes those are (from 0.23.0):

| `access` of the mailbox | Deposit |
|---|---|
| `davmail` (also a mailbox of a mailbox connection) | yes |
| `imap-password`, or none | only with `depositWithPassword: true` at the mailbox (off when missing) |
| `imap-oauth` | no |
| `graph`, `client` | no (no way module reaches them) |

`depositPreview` and `deposit` refuse the others with `mail.no_deposit_way` (`params` `{id,
mailbox, access, reason, hint}`, `reason` `password` or `oauth`; the hint names the switch). The
switch is a safe default, not a statement about the server: it keeps the mailbox's IMAP password
from being used to deposit until a mailbox administrator decides so. When a mailbox may no longer
be deposited in (the switch turned off, `access` changed), mail ends its queued deposits itself:
`failed` with `depositError` `{class: "target", code: "mail.no_deposit_way"}`, or `unclear` when an
append was begun (`begun`), in the order of the update (hook `endDeposits`, at most 20; a dry run
ends nothing) and otherwise in the phase `depositRights` of `prepareStock`; the mailbox leaves the work room (filter
`reachedOverImap`, and the phase `deniedMailboxes` for mailboxes earlier versions placed there). A
deposit the drone holds locked refuses that update (`lock.held`): stop the drone first, or update
again later. `depositJob` (for a deposit without `begun`) and `beginDeposit` refuse a deposit of
such a mailbox with `mail.no_deposit_way`; the drone then does not append and reports it `failed`
with that code. With `begun`, `depositJob` answers as before, so that the drone searches.

1. For mailboxes in its work room whose drafts folder is not recorded yet (a list of the way
   module), find the drafts folder (`draftsFolder`, else the folder marked `\Drafts`) and record
   it: `mail:draftsFolderFound {mailbox, name, uidValidity}`.
2. Learn of deposits through `@mail:needsDeposit`; take them by lock from `@mail:readyToDeposit`
   (or from a list of the way module). Present the lock (`I3cm-Lock`) on every call below that
   writes: mail writes as its carrier with the locks of the calling order.
3. `mail:depositJob {id}` gives the frozen message from the deposit's own content, the target,
   `depositId`, `messageId`, the flags, `confirmedBy` and `confirmedAt`, and `begun` when an
   earlier holder began an append and its outcome was never settled. Then, in this order:
   1. Search the target folder for the header `X-I3cm-Deposit-Id` with the job's `depositId`.
      Found: report `deposited` (with its `uid` and the folder's `uidValidity`); never append.
   2. With `begun` from the job and the draft not found: report `unclear`; never append (the
      person may have sent or moved the draft meanwhile; a second copy would be wrong).
   3. Check the confirmation (at most 7 days old), over a connection its sign-in generation, and
      that the lock still runs long enough for the append.
   4. `mail:beginDeposit {id}`, right before the append. Without an answer (an error, a lost
      connection): do not append; release the lock and report nothing, or report `retry` without
      `written` (the note may have been written). Answered `repeated: true` (a note was there
      already): do not append; report `retry` without `written`, and search next time. Answered
      with a new note: keep its `begun.at` for the report.
   5. Append the message unchanged to the target folder (`APPEND` with `\Draft`).
   6. Report with `mail:deposited`: `deposited` with `uid` and `uidValidity` from `APPENDUID`.
      Connection lost during the append: search again over a new connection; found: `deposited`;
      not found: `unclear`; mailbox not reachable: report nothing (the note stays and the next
      holder decides by searching).
4. Reports (`mail:deposited {id, status, …}`): `deposited`, `retry` (error class `pending` while
   not ready), `failed` or `unclear`. Only `class` and `code` of an error are kept.
   - `failed` and `retry` with `written: false` only from the holder whose own `beginDeposit`
     wrote the note, and only when certainly nothing was written (the server refused the append
     clearly); that holder echoes the note's time (`begun`, the `begun.at` it was answered). Only
     then the note is cleared: a `retry` with `written: false` without a matching echo counts as a
     plain `retry`, and a `failed` without it ends the deposit `unclear`. A holder that got
     `begun` from `depositJob` and cannot search (mailbox unreachable, login refused) reports
     `retry` without `written`, or `unclear`; never `failed` or `written: false`.
   - A `retry` without `written` keeps the note, and the next `depositJob` names it as `begun`.
     When the last allowed attempt is used up while the note is set, the deposit ends `unclear`.
   - `unclear` ends the deposit: it leaves the work lists and a person decides (a new
     `depositPreview`). A `deposited` that comes later for that deposit is still taken (with a
     folder or UIDVALIDITY mismatch it stays `unclear`). The same `unclear` or `deposited` report
     again answers `repeated: true`. A drone that no longer reads the unclear deposit (it has left
     the work room, and the drone reads deposits only there) gets `mail.not_depositor` for such a
     late report: the deposit stays `unclear`, a person decides, and the drone drops its note.
   - Contract duty: call `beginDeposit` before every append, and never append when `depositJob`
     names `begun` or `beginDeposit` gave no answer or answered `repeated: true`. mail does not
     enforce it (a drone that never calls it is served as before), so a drone that relies on
     `beginDeposit` needs mail 0.22.4 or later.
5. For a mailbox connection: `mail:createConnectionMailbox {connection}` makes its mailbox after
   the first sign-in; the caller must read the connection and may create a `mail:Mailbox` with
   its `dms:Channel` part in the connection's room (`create@mail:Mailbox+dms:Channel`, create on
   both types; `rights.denied` otherwise; a connection the caller cannot read at all is
   `mail.connection_unavailable`). The mailbox's room goes below the room of the connection's own
   placement (not a room it lies in by a placement rule, such as a person's task folder); a
   connection with no room of its own, or with more than one (an explicit `place` counts as its
   own as well), is `mail.connection_unplaced` (422, class `stop`, not worth a retry: `params`
   `{connection, hint}`; the connection must lie in exactly one room of its own). Answer `{mailbox, room, created, adopted?,
   stockPending?, hint?}`. With `stockPending: true` (a mailbox of the same address was taken
   over) its mails still lie in the old room: report it to the tenant administrator, who calls
   `prepareStock` with `after` `"rooms:"` until `next` no longer starts with `rooms:`. On
   `version.changed` or `integrity.not_unique`, call again.

## Workers: archive PDF and TNEF

Both workers follow the pattern of the sending drone: their work is an order the kernel counts (a
processing type with `@retries(3)`), events of a `needs…` filter, locks from a `ready…` filter, a
job operation, and one report operation for success. Failed attempts go to the kernel (`POST
/v1/objects/{id}/fail` on the order's type), which lets the order wait between attempts and, after
the third, attaches its failure (`<Type>Failure`) for the administrators' failure list. Each worker
has one profile, assigned without a room: it reads in `mail` and `mail-private` and holds `write`
on its order types there, only for the write lock it takes them by, and `read` on their failure
types, so that the `needs…` filters (`failedAt.empty()`) leave out work whose failure hangs for it
as well; the module records its reports as the carrier. There is no work room.

| | Archive PDF | TNEF |
|---|---|---|
| Profile | `mail:archiver` | `mail:tnefReader` |
| Order | `mail:ArchiveOrder` at an open mail; for a mail frozen before its PDF was made, the open `mail:ArchivePdf` (`state` `open`) | `mail:TnefOrder` at a TNEF attachment of a received mail |
| Filters | `@mail:needsArchivePdf`, `@mail:readyToArchive`; `@mail:needsArchiveStock` | `@mail:needsTnef`, `@mail:readyToTnef` |
| Job | `archiveJob {id}` (the mail, the open archive PDF, or a frozen mail without any) → `{worker: "archive-pdf", task: {}, archiveOrder? \| archivePdf?, inputs: [{name: "eml", object, sha256}]}` | `tnefJob {id}` → `{worker: "tnef", task: {}, inputs: [{name: "tnef", object, sha256}]}` |
| Success | `storeArchivePdf {id, status: "done", upload, sha256, tool?, toolVersion?, pdfA?, pages?, warnings?}` | `addTnefParts {id, status: "done", sha256, outcome, parts, body?, note?}` |
| Failure | kernel `fail` on `mail:ArchiveOrder` or `mail:ArchivePdf`; reads `mail:ArchiveOrderFailure`, `mail:ArchivePdfFailure` | kernel `fail` on `mail:TnefOrder`; reads `mail:TnefOrderFailure` |

- Pass the `sha256` of the job back: a changed original is refused (`mail.content_changed`);
  report the attempt as failed to the kernel so the next job takes the new one.
- The archiving worker locks the order (or the open archive PDF) and reads the mail. The PDF it
  stores is a new `mail:ArchivePdf` beside the mail (`source`), frozen with its PDF, and the order
  is detached; for a frozen mail the open archive PDF gets the PDF (`state` `done`) and freezes.
  `archiveJob` on a frozen mail without any archive PDF makes the open one first and names it in
  `archivePdf`: lock and report on that one.
- `mail.not_waiting` needs no report. `mail.kernel_too_old` from `storeArchivePdf` is the
  operator's to fix: release the lock without a report and stop archiving.
- `lock.held`, `version.changed` and `order.retry` are not attempts: release the object and take
  it again after a while.
- `addTnefParts` with `ok` or `skipped` detaches the TNEF order; `partial` keeps it, but only when
  it stores a new part or a new body: a `partial` report without progress is `mail.no_progress`
  (409), and the worker reports that attempt to the kernel with `fail` instead. TNEF parts it
  stores (below depth 2) get orders of their own. The report that ends the mail's last inbox work
  attaches its archive order (`inboxDone: true`). TNEF attachments of sent mails are not unpacked.
- When an administrator discards a failure, the mail freezes as it is: without its archive PDF
  (`archive` becomes `false`), or, for TNEF, marked `incomplete` in `mail:Imported`.

## The cutting drone

A mail the module cannot read or cut itself is stored uncut ([decision 0012](../decisions/0012-large-mails-are-cut-by-a-drone.md)):
its original as content, header data empty, and the part `mail:CutRecord` attached. The record
marks the mail as unfinished work; it is not a job in a queue, and there is no work room. The record holds
the state of the cut (`cutRound`, `cutGroups`, `cutKey`, `cutTotals`, `cutRestarts`,
`cutReceivedGiven`; `cutTries`, `cutRetryAfter`, `cutError` and `cutStatus` only from earlier
versions); only the module writes it (`checkModuleOnly`), and the drone's last report detaches it.
It is a processing type (`@retries(3)`, failure context `inbox`): failed attempts go to the
kernel (`fail` on `mail:CutRecord`).
The cutting drone gets the profile `mail:cutter`, assigned without a room: it reads in `mail` and
`mail-private` and holds `write` on `mail:CutRecord` only, so that it can lock the mail; it has no
write on the mail. It reads the failures of the cuts (`mail:CutRecordFailure`), so that
`@mail:needsCut` leaves out mails whose failure hangs for the drone as well. The module writes its reports as the carrier. It follows `@mail:needsCut` and
takes mails by lock from `@mail:readyToCut` (both on `mail:CutRecord`; the kernel leaves out
records whose failure hangs or that wait after a failed attempt; poll it as well).

- `cutJob {id}` → `{worker: "mail-cut", task: {id, groups, round, lastKey?, receivedAt?}, inputs:
  [{name: "eml", object, sha256}]}`. `groups` counts the groups already stored in this round and
  `lastKey` names the last one: a drone that stopped goes on with group `groups + 1`.
  `receivedAt` is there only when the importer gave it, and the cut keeps it; without it the
  uncut mail holds the time of its import (`cutReceivedGiven: false`), and group 1 replaces it by
  the reported `receivedAt` (the topmost `Received` field with a date), else `sentAt`; with
  neither the time of the import stays and the answer of group 1 carries the warning
  `mail.no_date`, as `import` does for a mail it reads itself.
- `cutMail {id, sha256, idempotencyKey, group, more?, totals?, headers?, texts?, parts?, nested?,
  warnings?}`, one call per group, in order from 1:
  - `idempotencyKey` is `cut:<id>:<sha256>:<round>:<group>:<rev>`; the same key again answers
    `{repeated: true}` and writes nothing. A key of another round is `mail.cut_stale_round`, a
    group out of order `mail.cut_out_of_order`, a changed original `mail.content_changed`.
  - Group 1 carries `totals {parts, nested, groups}` and `headers` (as the module's own reading
    gives them), and the texts `txt`, `html` (each inline up to 64 KiB, else `{ticket}`); later
    groups carry neither. A text that an earlier round stored and group 1 of this round leaves
    out is ended: only what this reading gives enters the Markdown and the key.
  - `parts` (at most 100 per group) and `nested` (at most 20) each name `path` (the MIME path),
    `ticket` (the uploaded bytes), `filename`, `mediaType`, `size`, `sha256`, `contentId?`,
    `inline?`; nested mails add their `headers`, and a part inside a nested mail names it by the
    path prefix. A part whose upload does not match its `sha256` and `size` is
    `mail.part_mismatch`. Each MIME path stands once: twice in one report, or a part at the path of
    a nested mail stored before, is `mail.bad_params` (`nested.path`, `parts.path`).
  - The group with `more` absent or `false` is the last: the stored parts must match `totals`
    (`mail.cut_incomplete`). It writes the key, the duplicate of stage 2 (an original in another
    room the drone does not read is neither linked nor named: the answer's `duplicateOf` is then
    `null`; a twin in the same room is linked all the same from 0.23.0, since the mail cannot hold
    the key beside it, and named only when the drone reads it; a link made at the import is named
    only when the drone reads its target), ends the waiting and
    settles the mail as `import` does (`mail:Imported`, TNEF orders, else the archive order); the
    mail stays open (`frozen: false`) and freezes later.
- `failCut {id, status: "restart", errorId?, description?, error?}` starts a new round (the
  drone's reading changed, the groups so far are void) and deletes the parts stored so far; after
  three restarts without a finished cut it is `mail.too_many_restarts` (409). When a live reference
  of another module points at one of those parts (a task that concerns it), the restart is refused
  beforehand with `mail.cut_blocked` (409, `params.blocked` the kinds of reference the module's
  carrier can read `[{type, field}]`, `params.count` the parts held, `params.hidden: true` when the
  kernel holds back a holder the carrier cannot read, a task or a person's own setting,
  `params.hiddenSettings: true` when one of those is a person's own setting; no ids) and nothing
  is written. Not counted are the module's own references (released by the delete's hook); weak
  references (the records `dms` keeps of a document from `dms` 0.7.0-alpha.20 on,
  `dms:RenderRecord.document`, `dms:UnpackRecord.document`, `dms:Image.of`,
  `dms:Document.containerOf`) are never named by the kernel and end with the part. The cut record
  stays as it is: the drone lets the reference be released, then reports the restart again. When the kernel cannot tell what points at
  a part, its error is answered as it is: `lock.held` while someone holds the holder of a weak
  link locked (a renderer writing a document's record, say) is passing, report the restart again
  later. `failed` and `retry`
  are `mail.report_to_kernel` (409): report a failed attempt to the kernel (`fail` on
  `mail:CutRecord`) instead.
- `retryCut {id}`, for whoever may write the mailbox (profile `mailboxAdmin`; the mail, when it has
  no mailbox): opens a cut that failed under an earlier version (`cutStatus` `failed`) again in a
  new round. The mail is read as the carrier, so the
  administrator needs no read on mails; a caller without the right gets `mail.not_mailbox_admin`
  (also for an id that is not found), before `mail.not_failed` for a cut that has not failed. From
  0.26.1 a caller refused only because of a protection against writing (the mailbox write-protected,
  or a protected room it lies in or points to) gets `room.protected` instead, when it reads the mail
  and the mailbox; an administrator who reads no mails keeps `mail.not_mailbox_admin`.
- `lock.held`, `version.changed` and `order.retry` are not attempts: send the same group again (with
  the same key); a group that was stored meanwhile answers `{id, group, repeated: true, done:
  false}`. The last group ends the waiting: sent again, it answers `mail.not_waiting` (409), which
  then means the cut is done (`cutJob` answers the same).

## Re-checking mails stored from a stripped copy

Earlier importers sent a large mail as a stripped copy (the original without the bodies of its
large parts) and the large parts separately; the module read the mail from the stripped copy and
froze it. Each such mail is checked once against its real original by the cutting drone: does
reading the original give what was stored? For an open mail the work is a `mail:RecheckOrder` at
the mail (`import` attaches it for each mail it still reads from a stripped copy); for a frozen
mail it is a `mail:Recheck` beside the mail (the frozen mail takes no part), which `prepareStock`
(phase `recheck`, see `recheckStock` in [types.md](types.md)) makes for the mails earlier versions
stored, and `recheckJob` on such a mail without one. Both are processing types (`@retries(3)`,
failure context `inbox`): failed attempts go to the kernel. The drone (profile `mail:cutter`,
which holds `read` and `write` on `mail:RecheckOrder` and `mail:Recheck` in `mail` and
`mail-private`, `write` only to lock, and `read` on `mail:RecheckOrderFailure` and
`mail:RecheckFailure`, so that both `needs…` filters leave out work whose failure hangs) follows `@mail:needsRecheck` and `@mail:needsRecheckStock`
and takes the work by lock from `@mail:readyToRecheck` (open mails) or `@mail:needsRecheckStock`
(re-checks of frozen mails); poll as well.

- `recheckJob {id}` (an open mail with its re-check order, a re-check, or a frozen mail) → `{worker: "mail-recheck", task: {id, mail, limits,
  stored}, inputs: [{name: "eml", object, sha256}]}`; `object` is the mail, `sha256` the hash of
  its original. It reads only. `stored` is what was stored of the mail, always with every field:
  `{contentHash, messageId, subject, from, to, sentAt, attachments, texts: {txt, html}}`.
- `limits` names the parser limits (`mail_read::parse::Limits`) the stored values were read
  with; read the original with the same ones, or `attachments` and the rest may differ:
  - `"module"`: `Limits::MODULE`, 100 objects (attachments, inline parts and nested mails over
    all levels), 20 nested mails, level 3 (deeper nested mails stay attachments): the module's
    own reading (`import`, also from a stripped copy);
  - `"cut"`: `Limits::CUT`, 10 000 objects, 1 000 nested mails, level 3: a mail the cutting drone
    cut.
  Nothing on a mail whose cut ended says the drone cut it, so the module decides from what is
  stored: `"cut"` for a mail still carrying `mail:CutRecord`, or one with more objects (its
  attachments and nested mails over all levels, without parts unpacked from a TNEF attachment
  later) or more nested mails than `Limits::MODULE` allows; `"module"` otherwise. A mail within
  the module's limits reads alike under both.
  **`null` means "not stored, not compared"**: compare only the fields that are not null in
  `stored` (in `texts` each of `txt` and `html` on its own); a value the module did not store
  cannot be told from one the original lacks. An empty `to` is null as well.
- Build the values from your own reading of the original with the shared crate `mail-read`:
  `mail_read::stored::Stored::of_mail(&parsed.mail)` after `parse::parse_limited` (or
  `Stored::of_streamed(&streamed.mail)` after `parse::read_streaming`, with or without Markdown:
  the same values), then compare field by field with `stored`. The module stores a mail with
  exactly these readings (`import` writes the header data, the key and the texts of
  `parse::parse_with` as they are), so the rules are:
  - `contentHash`: `Mail::key`, the mail key `mailv2:<hex>` of `hash::mail_key`;
  - `messageId` (without brackets), `subject`, `from` (the bare address): the `Header` fields;
  - `to`: `Header::to`, bare addresses; compare as a set (order and repeats do not count);
  - `sentAt`: `Header::sent_at` as RFC 3339 in UTC, whole seconds, `Z`; compare in UTC;
  - `attachments`: `Mail::attachments.len()`, the mail's own attachments and inline parts; nested
    mails stored as mails (`Mail::embedded`) and their parts do not count, a nested mail too deep
    to be read as a mail does (it is an attachment); parts the TNEF worker unpacked later are not
    counted in `stored`;
  - `texts.txt` and `texts.html`: lower-case hex SHA-256 over the UTF-8 bytes of `Mail::txt` and
    `Mail::html` as read (decoded bodies; the HTML with its tags; no Markdown, no cleaning beyond
    the reading), `null` for none or an empty one (`stored::text_sha256`).
- `recheckMail {id, sha256, idempotencyKey, key?, matches}`: one report, idempotent as `cutMail`.
  `sha256` is the hash of the original the drone read (another one is `mail.content_changed`, 409:
  take the job again). `idempotencyKey` is the report's key, kept as the re-check's `lastKey`:
  what it is made of is the drone's business (for example the re-check id, the sha256 and the
  revision of its reading); a report with the `idempotencyKey` of the last one answers the same
  again with `repeated: true` and writes nothing. `key` is the mail key the drone read
  (`Stored::content_hash`, the same kind of value as `contentHash`); it is information only: the
  answer compares it with the stored key (`keyMatches`, null without `key` or a stored key), and
  `matches` stays the drone's verdict. `matches: true` closes the re-check
  (`matches`, `checkedAt`). `matches: false` makes it `differs` and stores the same original
  again as a new uncut mail in the mail's rooms and mailbox, with `mail:CutRecord`, as `import`
  stores one for the drone; it `replaces` the old mail, which stays as it is, and the re-check
  names it as `replacement`. The drone then cuts the new mail like any other
  (`@mail:readyToCut`); when its cut ends, the duplicate check of stage 2 passes over replaced
  mails, so the new mail does not point to the old one as a duplicate. Answers `{id, status,
  replacement, keyMatches}`. On an open mail the report detaches the re-check order and, when no
  other inbox work is left, attaches the archive order; a difference stores the new mail that
  `replaces` the open one, which stays as it is and freezes later. A repeated report finds no order
  (`mail.not_waiting`).
- Failed attempts: report them to the kernel (`fail` on `mail:RecheckOrder` or `mail:Recheck`).
- A caller who may not write the order or re-check gets `mail.not_cutter` (404); work that is done
  `mail.not_waiting` (409), a re-check that failed under an earlier version `mail.recheck_failed`
  (409). `lock.held`, `version.changed` and `order.retry` are not attempts: send the same report
  again with the same `idempotencyKey`.

## Modules that send their own letters

A module that keeps its own letters and sends them through the sending drone calls
`mail:compose` to build the finished message (it stores nothing) and needs only the profile
`mailboxUser` (reads mailboxes; letterheads, the marked template series of `tpl`, are read with `tpl:user` at their room). Attachments are documents the caller reads, or
upload handles.

## Mailing modules

A mailing module that builds its finished messages itself stores each with `mail:compose` and
`original` (`{ticket, sha256}` of the uploaded message, the envelope as `to`, `cc`, `bcc`, and
`campaign` with `key`): mail stores it unchanged (only a missing `Date` is added), checks `From`,
`To` and `Cc` against the mailbox and the parameters and refuses a `Bcc` header
(`mail.header_mismatch`), and places nothing for sending; the module then attaches
`mail:SendOrder` (or calls `mail:send`) as for any draft, and the stored message goes out as it
is. It replaces `mail:sendRendered` for campaigns, where that is deprecated; for short mails of a
module without a mailing `mail:sendRendered` stays supported until an equivalent with errors per
item exists. The mailing must name the caller as
dispatcher and point to the mailbox; its approval is not asked, since the mails are stored while
the mailing is prepared: the mailing module checks the approval when it attaches the order. With `campaign` the
mail gets neither an archive PDF nor a copy in the IMAP sent folder unless `archive` or
`sentCopy` say so. Addresses are compared without case; the first `From` address counts; the
headers that name sender, recipients, date or id must occur once.

Placeholder rows (recipients not yet rendered) are kept by the mailing module itself; mail
learns of a recipient only with its finished message, and parameters that build a message next to
`original` are `mail.bad_params`.

A mailing module renders its messages itself and places them with `mail:sendRendered` (each new
mail gets its `mail:SendOrder`, `bulk`: it waits behind single mails of the mailbox), up to 50
items per call, in batches of at most 2 MB; on a timeout or kernel error it repeats the same batch
with the same keys (keys already queued come back as `existing`) and halves the batch after two
failures. `mail:cancelCampaign` stops a campaign. `cancelCampaign` and `deleteCampaign` take
`limit` (1 to 50, default 50) for smaller steps per call, and each call stops early once half of
its time budget of 4 s is spent; both answer `more: true` while work is left. The caller (the mailing's dispatcher) needs the
right to create mails in the mailbox's room (`mail:importer` or above); with a `campaign` it needs
no right to send (`mail:SendRight`, profile `mail:sender`): the approved mailing names who sends
it, and from which mailbox. Without a `campaign`, `sendRendered` asks for that right at the
mailbox's room. `mail:send` of a failed mail of a mailing (it queues the stored message again) and
`mail:cancelSend` of a queued one ask for it too: a mailing module that offers either needs
`mail:sender` at the mailbox's room for the account that calls them. `mail:cancelCampaign` needs no
right to send from the mailing's dispatcher; anyone else stops the mails of a cancelled mailing
(or of a campaign the dispatcher cancelled) only with it. The mailing module's carrier, which holds
`create@mail:CampaignWrite` at the mailbox's room, may call `cancelCampaign` and `deleteCampaign`
(also with `probe`) without being the dispatcher and whatever the mailing's status: it retires old
mailings on its upgrade. `pauseCampaign` and `resumeCampaign` stay with the dispatcher and the
senders of the mailbox.

Mails of a campaign, and finished messages stored unchanged (`prerendered`, stored finished: `compose` with
`original`, `sendRendered`), are protected from compose on until they are sent: only the module changes their header data,
content, texts, attachments and links, except for the mailing module's carrier, which holds
`create` on the marker `mail:CampaignWrite` at the mails' room and so may still change an unsent
campaign mail. Anyone who may delete an unsent campaign mail may delete it. Rendered mails get
`archive: false` (no archive PDF); once sent they freeze when their wait for bounces is over.

The mails of one mailing from one mailbox share a `mail:Campaign` in the mailbox's room, which mail
creates with the first mails `sendRendered` queues and which the mails point to (`campaignRef`)
until they freeze; it names the mailing by id only and holds nothing of the mailing module. All
campaign operations take `{mailbox, campaign}`, `campaign` being the mailing's id as for
`sendRendered`:

| Operation | Effect | Who |
|---|---|---|
| `mail:pauseCampaign` | the campaign is `paused`: its waiting mails stay out of the send window and the drone is offered none of its mails (`sendJob` answers `mail.campaign_paused`, 409, with `retryAfter`); mails already in the window take no place while paused (the window may exceed `sendWindow` briefly after resume) | may create mails in the mailbox's room, and the mailing's dispatcher or `mail:sender` there |
| `mail:resumeCampaign` | the pause ends; the window is filled at once | as `pauseCampaign` |
| `mail:cancelCampaign` | the campaign is `cancelled` (for good); the orders of its mails are taken back first (send log `withdrawn`, order detached, 25 per call; mails whose failure hangs stay for the failure list and are counted in `failing`, mails whose attempt the drone began stay for its report and are counted in `started`, mails whose last attempt was unclear stay for a person (`resolveUnclear`) and are counted in `unclear` (an order sent again after an unclear attempt is marked unclear instead of taken back), all in every answer and never stopping the call), then mails queued by earlier versions become `cancelled`, `limit` writes per call (default 50; see `cancelCampaign` in ops) (repeat while `more`); `sendRendered` then refuses the campaign (`mail.campaign_cancelled`) | may create mails in the mailbox's room, and the mailing's dispatcher or the mailing module's carrier (`create@mail:CampaignWrite` there); anyone else with `mail:sender` there once the mailing or its campaign is cancelled |
| `mail:deleteCampaign` | releases the cancelled mails of the campaign still counted in the send window (`inWindow: false`, 50 per call; `{deleted: false, released, more: true}` while more are left; `lock.held` while the drone holds one: call again later), then deletes the campaign once no open (neither frozen nor cancelled) mail of it is left; else `mail.campaign_in_use` (409) with `open`, `sent`, `failed`, `until` (end of the last waiting period, `null` for now) and `more`: delete or cancel the mails not sent, and call again after the sent ones froze. With `probe: true` it only looks, writes nothing and never refuses for the campaign's state: `{probe: true, allowed: true, campaign, mailing, mailbox, releasable, open, sent, failed, more, until, deletable}`; the refusals `mail.not_a_mailbox`, `mail.not_sender` and `mail.not_campaign_dispatcher` come back as data, `{probe: true, allowed: false, reason, mailing, mailbox, hint?}` (no `deletable`: check `allowed` first); parameter errors and kernel or host failures still fail the probe | as `pauseCampaign`, or the mailing module's carrier (`create@mail:CampaignWrite` at the mailbox's room) |

To queue a mailing anew after it was cancelled, delete its campaign first (`deleteCampaign`, after
its open mails are gone). The answers of `sendRendered` and `cancelCampaign` are unchanged. A call that would create a
campaign another call created at the same moment fails with `mail.campaign_busy` (409): call
again.

The sending drone and `sendJob`:

- `mail.campaign_paused` (a mail of a paused campaign): the drone releases its lock and reports
  nothing; no attempt is counted, and `readyToSend` leaves out the campaign's orders until it is
  resumed. A mail queued by an earlier version (no order yet) that a drone of an earlier version
  takes: it reports it `sent {status: "retry", errorId: "mail.campaign_paused"}` (or an `error`
  that starts with that id), which takes it out of the window without counting an attempt
  (`sendAttempts` stays, `retryAfter` one minute ahead without escalating, as `params.retryAfter`
  names).
- `mail.campaign_cancelled` (a queued mail of a cancelled campaign that `cancelCampaign` has not
  reached yet): the drone drops the mail without a report; it stays for `cancelCampaign` to take out.

The job drone does this from its settings (the text `base:settings` of its account): `{"retryIds": ["mail.campaign_paused"], "closedIds": ["mail.campaign_cancelled"]}`.
Without `retryIds` it reports the refusal of `sendJob` as `failed`. With it, it reports
`{status: "retry", errorId: "mail.campaign_paused", description, error: "mail.campaign_paused: …"}`;
`sent` recognises the id in `errorId`, or at the start of `error`, and ignores `description` and
`hint`.

After a cancel, the mailing module calls `cancelCampaign` and then `deleteCampaign` while `more`,
and deletes the cancelled mails (those outside the send window at once, the others once
`deleteCampaign` released them).

The contract with the mailing object, read by id (the module needs no mailing module installed and
holds no reference to it; `campaign` is a plain id):

| Type | Attribute | Meaning to mail |
|---|---|---|
| `massmail:Mailing` | `status` (string, optional) | `approved`: mails may be queued and move into the window; missing (mailing modules from 0.4): mail trusts the mailing as approved and asks nothing, so the mailing module **must** check the approval in its own hook when `mail:SendOrder` is attached to a mail of its mailing; `cancelled`: anyone who may send from the mailbox (`mail:sender`) may cancel its mails; any other value holds waiting mails back |
| `massmail:Mailing` | `dispatcher` (string) | the account id that sends it; `sendRendered` and the campaign operations compare it with the caller |
| `massmail:Mailing` | `mailbox` (reference to `mail:Mailbox`) | the mailbox it is sent from; `sendRendered` with the mailing refuses any other mailbox (`mail.campaign_not_released`) |

`sendRendered` reads the mailing in the caller's identity; the send window reads it as the module's
carrier, and a mailing the carrier cannot read holds nothing back. The carrier holds no right on
`massmail:Mailing`, so pausing or cancelling a mailing does not hold its waiting mails back by
itself: the mailing module calls `pauseCampaign`, `resumeCampaign` and `cancelCampaign`. `cancelCampaign` reads the status in
the caller's identity first.

## Mailbox connection modules

A mailbox can be reached through a mailbox connection: a sign-in held by the drone that reaches the
mailbox (`access` `davmail`, `server` `postzugang`, no `credentialRef`). The mailbox lies in
`mail-private` and in its own room below the connection's room. The module reads the connection as
a plain object by id and needs no module of it. The connection's module must give whoever calls
`createConnectionMailbox` create on both `mail:Mailbox` and `dms:Channel` in the connection's room
(a mailbox requires its channel part): the operation asks
`may(connection, "create@mail:Mailbox+dms:Channel")` at the connection. Which account calls is the
connection module's choice: from `postzugang` 0.14.1 the account the module acts as calls it. Nobody is made a reader of such a mailbox: who reaches it follows from
the rights at the connection's room, which the mailbox's room lies below.

| Attribute of the connection | Use |
|---|---|
| `status` | must be `verbunden` (connected) |
| `address` | must equal the mailbox's `account` (case ignored) |
| `generation` | the sign-in generation; a deposit preview is stale after a new sign-in |

The connection module guards these attributes; `mail` writes `connection` at a mailbox only itself.

## Freezing

Mails freeze last. The schedule `freezeReady` (every 10 minutes, as the carrier) freezes a page of
the filter `readyToFreeze`: received mails once no work and no failure hangs at them or their
parts (cut, TNEF, re-check, archive, and processing types of other modules: the kernel's
`_freezable`), sent mails once their send log is closed (`bounceUntil` passed, or every envelope
recipient bounced). A mail whose archive PDF is wanted and not made is never frozen: it gets its
archive order instead. Drafts and mails whose sending failed never freeze; received mails freeze
in every folder (`Trash` and `Drafts` too). The carrier may freeze every type, so the types other
modules attach to a mail or its attachments freeze with it. Until a mail freezes, other modules
may still attach their types to it (and to its attachments) and write them, and change its folder
and flags; everything else is the module's (`mail.module_only`). A module that wants its own work on a mail finished before
the freeze attaches a processing type of its own: the mail waits for it. `freezeStock` does the
same in pages for a mailbox administrator.

## Deleting and references

From kernel 0.13.0-beta.1 a delete keeps the object's links, and a live reference protects its
target: an order that deletes what a live object outside it points at is refused at its end
(409 `object.referenced`). A module that points at mails, attachments or campaigns of this module
releases its references before it deletes them, or in a `delete` hook of its own (unlink with the
live object as `id`); this module releases only its own (hook `releaseReferences`, see hooks.md).
So a task or binder of another module that points at a draft keeps the draft from being deleted
until the reference is released. References held by frozen mails do not count: a frozen mail no
longer keeps the objects in its `concerns` or `duplicateOf` from being deleted. A mail of this
module points at its mailbox, its campaign until it freezes, and its letterhead series while it
is a draft or not frozen yet: a mailbox with live mails and a letterhead in use are not deleted.
`readers` of a mailbox is weak (from 0.19): an account or group named there is deleted all the
same; the kernel ends the link and gives the mailbox a new version, without a `link` or `unlink`
hook. A module that reads `readers` (or `readableMailboxes`) finds the deleted one gone and a
mailbox perhaps without readers.

Deleting a document needs, from `dms` 0.7.0-alpha.15, a right to delete `dms:Document` or a type
of the document's own module (`mail:Mail`, `mail:MailAttachment`): a right on a type another
module attached to a mail does not delete the mail.

From kernel 0.13.0-beta.5 a mail or attachment that hangs at a whole of another module (a
document, a task, a folder of the kernel) runs this module's `delete` hooks when that whole is
deleted (`deletedWith`): a received, sent, held or queued mail and an attachment of one refuse the
delete of the whole (`mail.module_only`, or the kernel's generic 409 `delete.part_refused` where
the caller cannot read the part); a draft and its attachments go with it.

Refusals of kernel 0.13.0-beta.5 reach a module's caller unchanged: the generic 409
`create.link_refused` and `clone.link_refused` (a hook of this module refused a link the kernel
makes for a new object at a whole the caller cannot read), `delete.part_refused`,
`link.replace_refused` and `unlink.refused` carry no detail and are not to be repeated;
`delete.parts_changed` and `link.replace_changed` may be sent again unchanged (the module's own
runs over many items, which write each item in a transaction of their own, try such an item once
more). This module sends no `link` with `replace: true`, and none of its queries compares an
attribute named `room` in the short form, which the kernel now reads as the filter by placement.

## Planned

Not built yet: a tab "Linked with" at the mail that lists objects of other modules pointing to it
(needs a general form in the user interface).
`import` recording the first origin of a mail (`mail:Source`); until then importers
record further origins with `addSource` after `mail.duplicate`.
