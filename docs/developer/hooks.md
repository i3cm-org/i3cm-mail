# Hooks

The module declares its hooks in `i3cm/module.ts`. They run inside the order that writes the
object, whoever writes it and through whichever surface (API, tools, file system view). A `before`
hook only reads and may refuse; a `commit` hook checks the end state of the order; an `after` hook
may write in the same order. A refusal aborts the whole order.

| Type | On | Phase | Operation |
|---|---|---|---|
| `mail:Mailbox` | create | before, commit | `checkMailboxRoom` |
| `mail:Mailbox` | update | before | `checkMailboxRoom` |
| `mail:Mailbox` | update | after | `fillWindow` |
| `mail:Mailbox` | link, unlink at `room` | commit | `checkMailboxRoom` |
| `mail:Mail` | create, update | before | `checkForwarded`, `checkMail` |
| `mail:Mail` | content, text | before | `checkMail` |
| `mail:Mail` | link at `letterhead` | commit | `checkMail` |
| `mail:Mail` | link, unlink at `mailbox`, `carrier`, `concerns`, `duplicateOf`; delete | before | `checkMail` |
| `mail:Mail` | link, unlink at `mailbox` | after | `followMailbox` |
| `mail:Letterhead` | create, update | before | `checkLetterhead` |
| `mail:LetterheadFile` | create, update, content | before | `checkLetterhead` |
| `mail:MailAttachment` | update, delete, content, text; link, unlink at `mail`, `fromTnef`, `concerns`, `duplicateOf` | before | `checkAttachment` |
| `mail:MailAttachment` | unlink at `mail`; link, unlink at `fromTnef` | commit | `checkAttachment` |
| `mail:Deposit` | create, update | before | `checkDeposit` |
| `mail:Deposit` | link, unlink at `mail` | commit | `checkDeposit` |
| `mail:ArchiveTask`, `mail:Source`, `mail:CutRecord`, `mail:Recheck` | create, update, delete | before | `checkModuleOnly` |
| `mail:OwnMailbox`, `mail:SendRight` | create | before | `checkModuleOnly` |
| `mail:SendOrder`, `mail:SendLog` | create (also attach), update, delete (also detach) | before | `checkModuleOnly` |
| `mail:SendOrder` | create (also attach) | after | `placeSendOrder` |
| `mail:SendOrder` | delete (also detach) | after | `onSendOrderDetached` |
| `mail:Mail` | attach, detach | transaction | `checkSending` |
| `mail:Campaign` | create, update, delete; link at `mails` | before | `checkModuleOnly` |
| `mail:Mail` | link, unlink at `campaignRef` | before | `checkMail` |
| `mail:Recheck` | link, unlink at `mail`, `replacement` | before | `checkModuleOnly` |
| `mail:Mail` | link, unlink at `replaces`, `replacedBy` | before | `checkMail` |
| `mail:ArchivePdf` | create; link at `source`, `mail` | commit | `checkArchivePdf` |

Filter hooks run when an object enters or leaves a named filter; lifecycle hooks when the module
is activated in a tenant or its version rises:

| Filter or event | On | Operation |
|---|---|---|
| `@reportable`, `@sendWork`, `@needsArchivePdf`, `@needsDeposit`, `@reachedOverImap` | enter, leave | `placeWork` |
| module | activate, upgrade | `setup` |
| module | upgrade | `upgradeSending` |

`placeWork`, `followMailbox` and `setup` run only as hooks and write as the carrier.

The module's own writes as its carrier `system` pass the hooks that guard module-only data.

## `checkMail`

Guards the queue, the send window and mails waiting for TNEF.

- **Module-only attributes.** `campaign`, `campaignKey`, `campaignSlot`, `prerendered`, `inWindow`,
  `queueMailbox`, `queuedAt` and `retryAfter` are written only by the module
  (`mail.module_only`). A value written back unchanged passes. Only the module links a mail to
  its campaign or unlinks it (`campaignRef`).
- **Queue states.** A `sendStatus` that sets or ends `queued` or `cancelled` is written only by the
  module: a mail is queued through `send`, `sendRendered` or a retry report, and cancelled through
  `cancelCampaign`.
- **A queued mail is fixed.** While a mail is queued (or cancelled while in the send window, where
  the drone may still hold it), no attribute of it changes but through the module: `to`, `cc`,
  `bcc`, `recipients`, `replyTo`, `from`, `subject`, `messageId`, `contentHash` and every other
  attribute written with a new value, its content and its `txt` and `html` texts are refused
  (`mail.module_only`). It is sent as it was queued and cannot be withdrawn by editing it; take it
  out of the queue with `cancelSend`. Other texts (`md`, `mdplain`) are not the message and stay
  writable; they are derived texts of `dms`.
- **A queued mail keeps its mailbox.** Linking or unlinking `mailbox` of such a mail is refused
  (`mail.module_only`): it would leave the queue of its mailbox and lie in a room its sender did not
  choose.
- **A mail waiting for TNEF is fixed too.** `waitsFor` is written only by the module. While a mail
  waits (`waitsFor` set), it is fixed like a queued mail, and so are the nested mails of a queued or
  waiting mail (followed up to the top mail through `carrier`, read as the carrier).
- **Ends and deletion.** Linking or unlinking `carrier`, `concerns` or `duplicateOf` of a queued or
  waiting mail, and deleting it, is refused (`mail.module_only`). An update of another type of
  such a mail (its `dms:Document` part: title, date) is refused too, except one that writes only
  `contentHash`, the key `dms` derives from the content in its own hook. A frozen mail needs no
  hook: the kernel refuses every write (`object.frozen`) but its derived texts. The hook lets
  links, unlinks and deletes of a frozen mail pass, so that the caller sees the kernel's
  `object.frozen` and not an error of the module; `checkAttachment` does the same for the
  attachments of a frozen mail and for a new attachment linked to one. Links whose reference is
  held by an object of another type (a task pointing to the mail) run no hook of the module.
- **Letterheads only at drafts.** At the end of an order that links a letterhead to a mail, the
  mail must be a draft (`mail.not_a_draft`).

## `checkForwarded`

Runs in the writer's identity before every create and update of a mail that writes `forwarded`.
The writer must read every object named (`mail.forward_unreadable`), each must hold a file
(`mail.no_content`), at most 50 (`mail.too_many_parts`). Nobody can hand a draft objects that only a
later sender may read.

## `checkMailboxRoom`

Keeps a mailbox from opening a room its readers should not read, since the readers of a mailbox
read everything in its room.

- At the end of every order that creates a mailbox or links or unlinks one at `room`, the module
  checks the end state as `system`: the mailbox must lie in the room it points to (besides, perhaps,
  a work room) and point to one room only; the room must
  have been made with the mailbox (within 10 seconds after it) or by the carrier `system` after
  it (the module giving an existing mailbox its room: `createConnectionMailbox`,
  `prepareStock`), must not be the module room, must
  not point to another mailbox, and no other mailbox may lie in it (`mail.no_room_of_its_own`,
  `mail.room_shared`). A mailbox outside the room tree cannot be checked and is refused.
- Before every create: attaching `mail:Mailbox` to an existing object is refused (`mail.no_attach`).
- Before every create and update: `connection` is written only by the module
  (`mail.connection_fixed`), and so is `queueSeq` (`mail.module_only`); `sendRate` must be a whole number from 1 to 600
  (`mail.bad_send_rate`), `sendWindow` from 1 to 1000 (`mail.bad_send_window`), `sendFrom` an
  address (`mail.bad_params`).
- In a tenant with more than 5000 mailboxes the check cannot finish (`mail.too_many_mailboxes`).

Called directly (`checkMailboxRoom {id}`) it answers `{}` or the error; the caller need not read
the mailbox. One who cannot read it gets the same error ids, without the rooms or mailboxes
involved in `params`.

## `followMailbox`

After a link or unlink at the end `mailbox` of a mail, as the carrier:

- linked to a mailbox of a mailbox connection: the mail is put into the mailbox's room and into
  `mail-private`, and taken out of `mail`;
- linked to a mailbox below `mail`: the mail is put into the mailbox's room and taken out of `mail`
  and `mail-private`;
- unlinked: the mail leaves the room of its former mailbox, and falls back to the module room
  (`mail`, or `mail-private` for a mailbox of a mailbox connection) when it would lie nowhere else.
  A mail still linked to a mailbox of that room stays.

Nested mails lie where their carrier lies. Attachments are parts of their mail and follow it; an
import into a mailbox takes them out of the room they were created in. Attachments stored by
earlier versions keep their own placement in their creation room as well (the kernel's view does
not show which placements are an object's own, and a wrong remove would abort the order). Whoever
reads that creation room still reads such an attachment after its mail has moved.

## `placeWork`

On entering and leaving a filter, as the carrier: a mail in `reportable` lies in `mail-work/smtp`,
an archive task in `needsArchivePdf` in `mail-work/archive`, a queued deposit in the work room of
its `way`, and a mailbox the depositing drone reaches (`reachedOverImap`) in
`mail-work/imap-proposal`. Leaving the filter takes it out again. TNEF attachments are put into
`mail-work/tnef` by `import`, `prepareStock` and `freezeStock` when their mail starts waiting, and
taken out by the worker's reports.

## `setup`

On activation and upgrade, as the carrier. It does no work over the stock and calls no other
module: the kernel runs it as one order with a fixed time limit (10 s) and holds the module back
in the tenant until it succeeds (every operation answers `module.upgrade_pending`), and a call of
another module that fails aborts the whole order even when module code catches the error. So an
upgrade cannot lock a tenant over the stock. What earlier versions left is unfinished work found
by named filters: mailboxes with a room that are no channel of `dms` yet (filter
`channelToAdopt`) are adopted by the phase `channel` of `prepareStock`, which passes over and
reports any that `dms:adoptChannel` would refuse (`mail.channel_not_adoptable`), and a mailbox
becomes a channel when it is created or moved. It answers `{linked: 0, created: 0, skipped: [],
more: false, pendingMailboxRooms, pendingChannels}`: `pendingChannels` true when such a mailbox
is left; `pendingMailboxRooms` true when a mailbox without a `room` and without a connection is
left; the phase `mailboxRooms` of `prepareStock` gives those
their rooms, in pieces (a mailbox that still lies in the room `createMailbox` made with it is
linked to it, as `linkMailboxRoom` does; any other gets a new room below `mail` and moves there;
mailboxes of mailbox connections and mailboxes outside `mail` are left as they are).

## `fillWindow`

After an update of a mailbox that writes `sendWindow`, the oldest waiting mails of the mailbox take
the free places in the window, as the carrier. See
[architecture.md](../architecture.md#send-window).

## `checkLetterhead`

Refuses a letterhead whose frame cannot be used (`mail.bad_letterhead`): no `name`, no
`{{ content }}` slot in `html` (or in `txt` when given), values other than `content`, a remote
reference (image, stylesheet or CSS `url(…)` on the web), or an SVG image (also as an inline
`data:image/svg+xml` URL). A letterhead file that is SVG (by name, media type or file name of its
content) is refused as well. Missing files are checked when a mail is built.

## `checkAttachment`

- An update that sets any `tnef…` attribute needs the right to write the attachment's mail
  (`mail.tnef_fields`); the TNEF worker writes only attachments, in `mail-work/tnef`.
- Linking a part to a TNEF attachment (`fromTnef`) is accepted only for a part with `tnefDepth` of
  the same mail; unlinking one only when the order deletes it (`mail.tnef_fields`).
- Unlinking an attachment from its mail is refused unless the order deletes it
  (`mail.attachment_fixed`).
- An attachment of a queued mail or of a mail waiting for TNEF (also of their nested mails) is
  written only by the module (`mail.module_only`): updates (but one that writes only
  `contentHash`), deletion, content, the texts `txt` and `html`, and links at `mail`, `fromTnef`,
  `concerns` and `duplicateOf`. A new attachment is caught when it is linked to such a mail (the
  link's other end is the mail). Derived texts stay writable.

## `checkModuleOnly`

`mail:SendOrder`: others may attach it with `resendIfUnclear` at most (the rights decide who:
`create` on `mail:SendOrder`, profile `sender`); every other write is the module's, detaching too
(`mail.module_only`, hint `withdrawSending`). The kernel discarding the order's failure runs this
hook as well and marks no discard yet: a detach in the kernel's own identity (the nil account) is
let through. That identity means "the kernel writes", not only a discard: its cleanup when a module
is deactivated or removed runs without an account too. Every account with an id is refused,
administrators included. `mail:SendLog`: only the module.

Any create, update or delete of a `mail:ArchiveTask`, a `mail:Source`, a `mail:CutRecord` or a
`mail:Recheck` (also linking a re-check), any create, update or delete of a `mail:Campaign` (also
linking a mail to it at its end `mails`), any create of a `mail:OwnMailbox` or a `mail:SendRight`, and any link or
unlink of a mail's `replaces` or `replacedBy` (`checkMail`) (also attaching and detaching it)
that is not the module's own write as its carrier is refused (`mail.module_only`).

## `placeWork` and the work room `mail-work/smtp`

`mail-work/smtp` holds the mails of two filters, `sendWork` (an order) and `reportable` (the queue
of earlier versions): a mail leaving one stays while it matches the other.

## `upgradeSending`

On the upgrade, as the carrier: only reads. It answers `{pendingStock, pendingUnheld}`: whether
mails of the queue of earlier versions are left, and whether some of them no drone can hold (the
schedule `convertStock` turns those). It writes nothing over the stock (a drone's lock on one mail
would hold the tenant's upgrade back) and never answers `more`.

## Schedule `convertStock`

Every 10 minutes, as the carrier (anyone else: `mail.module_only`): one page of 50 of the queue
of earlier versions that no drone can hold (failed mails, queued or cancelled ones outside the old
send window) becomes orders and send logs as with `upgradeStock`. Answers `{done, passed}`; once
nothing is left it only reads. The mails in the old send window stay for `upgradeStock`.

## `placeSendOrder`

After `mail:SendOrder` is attached by someone other than the module: the module fills it in as
`send` does (the same checks in the caller's identity, the message built, `since`, `lane`, `bulk`,
the send log), keeping `resendIfUnclear`. A refusal of `send` fails the order.

## `onSendOrderDetached`

After `mail:SendOrder` is detached: the module's own operations write the outcome before they
detach, and settle a sent mail in the same order. A detach that arrives without an outcome is the
kernel discarding the order's failure: the hook writes `failed` as the carrier, with an `unclear`
entry when the send log's `begun` names an attempt later than `lastAttempt` (begun, never
reported). When the kernel detaches an order whose send log says `sent` (a late report while the
failure hung), the hook settles the mail as sent: archive task, frozen.

## `checkSending`

In phase `transaction`, once per order, for the mails that had `mail:SendOrder` attached or
detached: a mail whose send log says `sent` carries no order (`mail.already_sent`), nor one whose
deposit to the drafts folder is queued (`mail.deposit_queued`); a mail whose order was detached has
an outcome in its send log (`mail.send_log_missing`).

## `checkArchivePdf`

At the end of an order that creates an archive PDF or links it, the PDF points to exactly one mail:
through `source` (new) or `mail` (as a part, stored by earlier versions), else
`mail.bad_archive_ref`. A PDF deleted by the end of the order passes.

## `checkDeposit`

Any create or update of a `mail:Deposit` outside the module's operations is refused
(`mail.deposit_fixed`). A deposit is linked only to the draft its target names and unlinked only
when the deposit or the draft is deleted, so a confirmation cannot be written by hand or carried
over to another draft. Deleting a deposit (profile `drafter`) cancels it.

## Planned

Not built yet: `checkMailboxRoom` shrinks once the kernel protects the `room` end itself.
