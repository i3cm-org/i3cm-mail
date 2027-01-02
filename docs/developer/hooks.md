# Hooks

The module declares its hooks in `i3cm/module.ts`. They run inside the order that writes the
object, whoever writes it and through whichever surface (API, tools, file system view). A `before`
hook only reads and may refuse; a `commit` hook checks the end state of the order; an `after` hook
may write in the same order. A refusal aborts the whole order. Every operation below is declared
`hookOnly`: it runs only as a hook, and the kernel refuses a request for it, or a call from module
code, with `module.hook_only` (400), so nobody can pass hook parameters such as `phase`,
`deletedWith` or an id of their own and learn from the answer whether an object they cannot read
exists.

| Type | On | Phase | Operation |
|---|---|---|---|
| `mail:Mailbox` | create | before, commit | `checkMailboxRoom` |
| `mail:Mailbox` | update | before | `checkMailboxRoom` |
| `mail:Mailbox` | update | after | `fillWindow`, `endDeposits` |
| `mail:Mailbox` | delete | after | `dropMailboxRoom` |
| `mail:Mailbox` | link, unlink at `room` | commit | `checkMailboxRoom` |
| `mail:Mail` | create, update | before | `checkForwarded`, `checkMail` |
| `mail:Mail` | content, text | before | `checkMail` |
| `mail:Mail` | link at `letterhead`, `letterheadSeries` | commit | `checkMail` |
| `mail:Mail` | link at `letterheadSeries`, `letterheadEdition` | before | `checkLetterheadSeries` |
| `mail:LetterheadSeries` | create (and attach), delete (and detach) | before | `checkLetterheadSeries` |
| `mail:Mail` | link, unlink at `mailbox`, `carrier`, `concerns`, `duplicateOf`; delete | before | `checkMail` |
| `mail:Mail` | link at `mailbox` | after | `followMailbox` |
| `mail:Mail`, `mail:MailAttachment` | create (a clone only) | after | `settleClone` |
| `mail:Letterhead` | create, update | before | `checkLetterhead` |
| `mail:LetterheadFile` | create, update, content; link at `letterhead` | before | `checkLetterhead` |
| `mail:MailAttachment` | update, delete, content, text; link, unlink at `mail`, `fromTnef`, `concerns`, `duplicateOf` | before | `checkAttachment` |
| `mail:MailAttachment` | unlink at `mail`; link, unlink at `fromTnef` | commit | `checkAttachment` |
| `mail:Deposit` | create, update; link at `mail` | before | `checkDeposit` |
| `mail:Deposit` | link, unlink at `mail` | commit | `checkDeposit` |
| `mail:ArchiveTask`, `mail:Source`, `mail:CutRecord`, `mail:Recheck` | create, update, delete | before | `checkModuleOnly` |
| `mail:OwnMailbox`, `mail:SendRight` | create | before | `checkModuleOnly` |
| `mail:SendOrder`, `mail:SendLog` | create (also attach), update, delete (also detach) | before | `checkModuleOnly` |
| `mail:SendOrder` | create (also attach) | after | `placeSendOrder` |
| `mail:SendOrder` | delete (also detach) | after | `onSendOrderDetached` |
| `mail:Mail` | attach, detach | transaction | `checkSending` |
| `mail:Campaign` | create, update, delete; link at `mails` | before | `checkModuleOnly` |
| `mail:CursorKey` | create, update, delete | before | `checkModuleOnly` |
| `mail:Mail` | link, unlink at `campaignRef` | before | `checkMail` |
| `mail:Recheck` | link, unlink at `mail`, `replacement` | before | `checkModuleOnly` |
| `mail:Mail` | link, unlink at `replaces`, `replacedBy` | before | `checkMail` |
| `mail:ArchivePdf` | update, content; link at `mail` | before | `checkModuleOnly` |
| `mail:ArchivePdf` | create; link at `source`, `mail` | commit | `checkArchivePdf` |
| `mail:Imported`, `mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder`, `mail:DeliveryEvent` | create (also attach), update, delete (also detach) | before | `checkModuleOnly` |
| `mail:DeliveryEvent` | link, unlink at `mail` | before | `checkModuleOnly` |
| `mail:CampaignWrite`, `mail:DeliveryReport` | create | before | `checkModuleOnly` |
| `mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder`, `mail:CutRecord` | delete (also detach) | after | `onOrderDetached` |
| `mail:Mail`, `mail:MailAttachment`, `mail:Campaign`, `mail:Letterhead` | delete | after | `releaseReferences` |

Filter hooks run when an object enters or leaves a named filter; lifecycle hooks when the module
is activated in a tenant or its version rises:

| Filter or event | On | Operation |
|---|---|---|
| `@reportable`, `@sendWork`, `@needsDeposit`, `@reachedOverImap` | enter, leave | `placeWork` |
| module | activate, upgrade | `setup` |
| module | upgrade | `upgradeSending` |

`placeWork`, `followMailbox`, `settleClone`, `onOrderDetached`, `releaseReferences`,
`dropMailboxRoom` and `setup` run
only as hooks and write as the
carrier. The schedules `convertStock` and `freezeReady` are described at the end.

The module's own writes as its carrier `system` pass the hooks that guard module-only data.

## `checkMail`

Guards the queue, the send window and the mails that are not frozen yet.

- **Moves.** The kernel runs no hook on `place`, `remove` and `move`. From kernel 0.13.0-beta.3
  the right on one original type of the object moves it, and every other type goes along, so
  type rights alone no longer keep a mail in place. `drafter` therefore blocks `place` and
  `remove` on `mail:SendOrder` (and its failure type), `mail:SendLog` and `mail:Imported`: a
  block on any type of the object stops the move, so a mail placed for sending, sent, failed or
  received is not moved by a drafter; plain drafts stay movable.
- **Module-only attributes.** `waitsFor`, `archive`, `sentCopy`, `campaign`, `campaignKey`,
  `campaignSlot`,
  `prerendered`, `inWindow`, `queueMailbox`, `queuedAt`, `retryAfter` and (from 0.27.0)
  `direction` and `directionBy` are written only by the module (`mail.module_only`). A value
  written back unchanged passes; a create in a writer's identity may carry `direction` `out` with
  `directionBy` `module` and nothing else (what `draft` gives every mail it creates). Only the module links a mail
  to its campaign or unlinks it (`campaignRef`).
- **Queue states.** A `sendStatus` that sets or ends `queued` or `cancelled` is written only by the
  module: a mail is queued through `send`, `sendRendered` or a retry report, and cancelled through
  `cancelCampaign`.
- **Held mails are fixed as a whole.** A mail placed for sending (`mail:SendOrder`), an uncut mail,
  and a mail queued by an earlier version (also one cancelled while in the send window, where the
  drone may still hold it, or waiting for TNEF under an earlier version) is written only by the
  module: every attribute written with a new value, its content and its `txt` and `html` texts,
  links at `mailbox`, `carrier`, `concerns` and `duplicateOf`, and deleting it are refused
  (`mail.module_only`). It is sent as it was placed and cannot be withdrawn by editing it; take it
  back with `withdrawSending`. Other texts (`md`, `mdplain`) are not the message and stay writable;
  they are derived texts of `dms`.
- **Received and sent mails until they freeze.** A mail carrying `mail:Imported`, or one sent, keeps
  what it is until the schedule freezes it: its header data, content, message texts, `archive`,
  links (`mailbox`, `carrier`, `concerns`, `duplicateOf`) and its attachments and nested mails are
  written only by the module (`mail.module_only`), and it is deleted only by the module. Its
  `folder`, `folderUse` (from 0.27.0) and `flags` stay free, and so do attachable types of other modules. An update of its
  `dms:Document` part (title, date) is refused too, except one that writes only `contentHash`, the
  key `dms` derives from the content in its own hook.
- **Mails of a campaign.** A mail with `campaign` that is not sent is protected the same way, except
  for a caller who holds `create@mail:CampaignWrite` at the mail (the mailing module's carrier); it
  may be deleted (with its attachments).
- Nested mails share the protection of their top mail (followed up through `carrier`, read as the
  carrier).
- **Deleted with a whole of another module.** From kernel 0.13.0-beta.5 a part deleted with a
  whole it hangs at over a reference foreign to the module (of another module such as `dms` or
  `tasks`, or the kernel's `base:Folder.of` and `base:Folder.parent`) runs the module's `delete`
  hooks, with `id` the part and `deletedWith` the object the delete named. `checkMail`,
  `checkAttachment` and `checkModuleOnly` judge it as a delete of the part itself: a received,
  sent, held or queued mail (also a nested one), an attachment of such a mail and a record only
  the module writes that has a `delete` hook (`checkModuleOnly`: orders, logs, sources, cut
  records, re-checks, delivery events and the like) are refused (`mail.module_only`), which
  refuses the delete of the whole (for a part the caller cannot read, the kernel answers its
  generic `delete.part_refused`); a draft and its attachments pass, as does an unsent mail of a
  campaign. `mail:Deposit` and `mail:ArchivePdf` have no `delete` hook and go with such a whole,
  as a drafter may delete them anyway. `checkAttachment` guards such an
  attachment also when the caller cannot read it. `releaseReferences` releases the module's own
  references to a mail or attachment deleted this way, as for one deleted by name. The module's
  own cascades (a mail with its attachments, nested mails, deposits and records) run no hooks of
  the module and are unchanged.
- **Frozen mails.** A frozen mail needs no hook: the kernel refuses every write (`object.frozen`)
  but its derived texts. The hook lets links, unlinks and deletes of a frozen mail pass, so that
  the caller sees the kernel's `object.frozen` and not an error of the module; `checkAttachment`
  does the same for the attachments of a frozen mail and for a new attachment linked to one. Links
  whose reference is held by an object of another type (an archive PDF or a delivery event pointing
  to the mail) run no hook of the module.
- **Links the kernel makes for a new object.** From kernel 0.13.0-beta.5 on, the links of a
  `create` with `sameWholeAs` and those of a clone fire the link hooks; in phase `before` one end
  does not exist yet, and the kernel names it in the hook parameter `new` (`"id"` or `"other"`;
  absent for explicit links). The hooks go by `new`, not by whether a read of an end fails, and
  read only the end that exists: for a new attachment (`new` = `"id"`) `checkAttachment` guards
  the mail it is linked to (`other`, if the caller reads it), so a new attachment of a protected
  mail is refused (`mail.module_only`), one of a draft passes, and so do the links of a cloned
  draft and its parts; `checkMail` (at `carrier`) and `checkLetterhead` (at `letterhead`) do not
  ask whether the new end is an object the module keeps, and `checkMail` still guards an existing
  carrier. When the caller cannot read the whole, the kernel answers a refusal with its generic
  `create.link_refused` or `clone.link_refused`.
- **Nothing the module keeps becomes a part.** Deleting a whole deletes its parts, and within the
  module's own whole-part structure (over its own part references) the kernel runs no delete hooks
  of the module for them, so before a link over one of the module's part references (`mail:Mail.carrier`,
  `mail:MailAttachment.mail`, `mail:LetterheadFile.letterhead`) an existing object is refused
  (`mail.module_only`) for anyone but the module when it is a protected mail (also a nested one),
  points to one at `mail` or `source` (an attachment, a deposit, an archive PDF), or carries a type
  only the module writes; this also covers such an object given one of the module's types to be
  linked. `mail:Deposit.mail` and `mail:ArchivePdf.mail` are linked by the module alone.
- **Letterheads only at drafts.** At the end of an order that links a letterhead (a series at
  `letterheadSeries`, or one of an earlier version at `letterhead`) to a mail, the mail must be a
  draft (`mail.not_a_draft`).
- **Clones only of ordinary drafts.** A clone (`{"op": "clone"}`, kernel 0.13.0-beta.1) runs the
  `create` hooks with `clonedFrom`, the source. The clone of a mail is refused for every caller,
  the module's carrier too, with `mail.not_clonable` (409, `params.reason`) when the source (or,
  for a nested mail, its top mail) is frozen (`frozen`), received (`received`), queued, sent,
  failed or cancelled or has a send log (`sent`), held for a drone (`held`), of a campaign
  (`campaignRef` or `campaign`: `campaign`), has a deposit preview (`deposit`), a finished original
  (`prerendered` or content:
  `original`), or built in an edition (`letterheadEdition`: `built`). A draft whose sending was
  withdrawn keeps its send log and is refused as well (`sent`). A source the carrier cannot
  read is left to the kernel when it is unknown (`object.not_found`) and refused otherwise
  (`unreadable`). A draft without these is cloned as a draft. A value the clone operation gives
  for an attribute only the module writes (the attributes `sendRendered` writes, and a
  `sendStatus` other than `draft`) that differs from the source's is `mail.module_only`, as at any
  create; for one the clone leaves out (marked `@noClone`) any value given is compared with none;
  the carrier is free. The `before` hook refuses rather than clean up; what a clone must not keep is
  left out by the kernel's markers, and `settleClone` sets what a new draft needs afterwards; the
  kernel's
  clone markers are set as well (`@noClone` on `campaignRef`, `letterheadEdition`, `replaces`, the
  original's
  `messageId`, `sentAt` and `dateAsWritten`, the send, queue and campaign values, `letterheadName`,
  `mail:SendLog` and `mail:Imported`; not on the required `receivedAt`): a clone the hook lets
  through leaves them out. The order parts (`mail:SendOrder`,
  `mail:ArchiveOrder`, `mail:RecheckOrder`, `mail:CutRecord`, `mail:TnefOrder`) are `@noFreeze`
  and never cloned; sources, re-checks, deposits, archive PDFs, archive tasks and delivery events
  are objects of their own that hold the reference to the mail, so a clone does not take them.

## `checkForwarded`

Runs in the writer's identity before every create and update of a mail that writes `forwarded`.
The writer must read every object named (`mail.forward_unreadable`), each must hold a file
(`mail.no_content`), at most 50 (`mail.too_many_parts`). Nobody can hand a draft objects that only a
later sender may read.

## `checkMailboxRoom`

Keeps a mailbox from opening a room its readers should not read, since the holders of the seats
of a mailbox's room read everything in it.

- At the end of every order that creates a mailbox or links or unlinks one at `room`, the module
  checks the end state as `system`: the mailbox must lie in the room it points to (besides, perhaps,
  a work room) and point to one room only; the room must
  have been made with the mailbox (within 10 seconds after it) or by the carrier `system` after
  it (the module giving an existing mailbox its room: `createConnectionMailbox`,
  `prepareStock`), must not be the module room, must be of the room kind `mail:mailbox`
  (`mail.room_kind`), must
  not point to another mailbox, and no other mailbox may lie in it (`mail.no_room_of_its_own`,
  `mail.room_shared`). A mailbox outside the room tree cannot be checked and is refused.
- Before every link at `room`: a room beside the one the mailbox already points to is refused at
  once (`mail.no_room_of_its_own`), for anyone but the module, which unlinks first. The required
  kernel refuses a second target of an end of one at each link as well; the module's check is a
  defence beside it (kernels before 0.13.0-beta.5 checked the end only when the order ended).
- Before every create: attaching `mail:Mailbox` to an existing object is refused (`mail.no_attach`).
- Before every create and update: `connection` is written only by the module
  (`mail.connection_fixed`), and so is `queueSeq` (`mail.module_only`); `sendRate` must be a whole
  number from 1 to 600
  (`mail.bad_send_rate`), `sendWindow` from 1 to 1000 (`mail.bad_send_window`), `bounceWait` from
  1 to 365 (`mail.bad_bounce_wait`), `sendFrom` an address (`mail.bad_params`).
- In a tenant with more than 5000 mailboxes the check cannot finish (`mail.too_many_mailboxes`).

The writer of the order need not read the mailbox: one who cannot read it gets the same error ids,
without the rooms or mailboxes involved in `params`. The check is not an operation of its own any
more: like every hook it is `hookOnly`.

## `settleClone`

After the create of a mail or a mail attachment, as the carrier, for a clone only (`clonedFrom`
set; any other create returns at once). The kernel makes the clone's top object first and its
parts after it, each with its own hooks, so each object settles itself:

- the cloned top mail is a new draft: it lies in the room of its mailbox as a draft created there
  does after `followMailbox`: placed there, taken out of `mail` (and of `mail-private` unless its
  mailbox belongs to a mailbox connection); a room the clone operation chose stays, as at a
  create. From kernel 0.13.0-beta.5 the links a clone takes over fire the link hooks as well, so
  `followMailbox` also runs for the clone's link at `mailbox` (with `op` the clone's `create`) and
  places it the same way; whichever of the two runs second finds the mail in place and writes
  nothing. `receivedAt` and `documentDate` are always set
  to the time of the clone, also when the clone operation gave values for them (`receivedAt` is
  required, so no marker leaves it out);
- a nested mail gets the times and is placed in the rooms of its carrier;
- an attachment is placed in the rooms of its mail as they are by then, and the loose objects of
  `dms` follow it (`dms:alignRooms`).

Parts are only placed, never removed from a room. The hook writes nothing when everything is in
place already.

## `followMailbox`

After a link at the end `mailbox` of a mail, as the carrier:

- linked to a mailbox of a mailbox connection: the mail is put into the mailbox's room and into
  `mail-private`, and taken out of `mail`;
- linked to a mailbox below `mail`: the mail is put into the mailbox's room and taken out of `mail`
  and `mail-private`;
- a `link` that names an existing mail by its id (`from`, also with `replace: true`) also takes the
  mail out of the rooms of other mailboxes it still lies in (rooms of the kind `mail:mailbox` or
  that a mailbox points to, apart from the rooms of the mailboxes it points to): the room of its
  former mailbox. Rooms of another kind stay, and so do the rooms a mail was created in when the
  same order links it by its local name (an import or a draft into a chosen room), and those of a
  clone (the links the kernel makes for a clone pass `op` the clone's `create`).

An unlink at `mailbox` runs no hook and moves nothing: the mail stays where it lies. The kernel's
after hooks cannot tell whether a later operation of the same order links the mail again, and
taking it out of its mailbox's room at the unlink would hide a draft from a drafter who reads only
the mailbox rooms before the order's `link` could find it. A draft unlinked and not linked again
stays in the room of its former mailbox, readable as before; linking it to a mailbox later moves it.

**Moving a draft to another mailbox.** The end `mailbox` holds one target, and the kernel checks
that at each `link`: a `link` to a second mailbox while the first is linked is refused
(`cardinality.violated`). Send either one `link` with `"replace": true`
(`{"op": "link", "reference": "mail:Mail.mailbox", "from": draft, "to": mailbox, "replace": true}`),
which ends the old link and fires its unlink hooks before the link hooks, or one order with an
`unlink` at `mailbox` followed by the `link`. Either way the draft ends in the new mailbox's room
only. Protected mails (received, queued or sent) keep their mailbox (`checkMail`).

Nested mails lie where their carrier lies. Attachments are parts of their mail and follow it; an
import into a mailbox takes them out of the room they were created in. Attachments stored by
earlier versions keep their own placement in their creation room as well (the kernel's view does
not show which placements are an object's own, and a wrong remove would abort the order). Whoever
reads that creation room still reads such an attachment after its mail has moved.

## `placeWork`

On entering and leaving a filter, as the carrier: a mail in `reportable` or `sendWork` lies in
`mail-work/smtp`, a queued deposit in the work room of its `way`, and a mailbox the depositing
drone reaches (`reachedOverImap`) in `mail-work/imap-proposal`. Leaving the filter takes it out
again. The orders of the inbox and the archive need no work room: the worker locks the order by
its right to write the order's type. Objects earlier versions put into `mail-work/tnef` or
`mail-work/archive` leave them when `upgradeStock` turns them into orders.

## `setup`

On activation and upgrade, as the carrier. It calls no other module: the kernel runs it in orders
with a fixed time limit (10 s) and holds the module back in the tenant until it succeeds (every
operation answers `module.upgrade_pending`), and a call of another module that fails aborts the
whole order even when module code catches the error.

**Phase `roomKinds`** (from 0.22), its only work over the stock: the room of each mailbox made
before the room kind (filter `roomWithoutKind`) gets the kind `mail:mailbox`, by an `update` of
`{"base:Room": {"kind": "mail:mailbox"}}` as the carrier. The kernel lets only the module's
lifecycle hook give an existing room a kind; it makes the room a folder and keeps its id,
placements, assignments and mails. Setting the kind also empties the mailbox's `readers`: the
kernel derives them from the room's seats at once, and the room has none yet (operators back up
`readers` before the upgrade). Module rooms, rooms the carrier cannot read, rooms with a kind
and rooms another live mailbox points to as well are passed over (a deleted mailbox keeps its link
but does not count). From 0.23.1 so is a room protected against writing (kernel 0.13.0-beta.6:
by itself or a room above it, its protection read as the carrier, `room-protection`), whose update
the kernel would refuse with `room.protected`: it is counted in `protectedRooms` and logged, the
cursor moves on. Until the room has its kind the phase `seats` of `prepareStock` refuses it with
the reason `room`. Lift the protection of mailbox rooms before the upgrade. A room skipped because it was protected gets its kind from `prepareStock` once the protection is lifted (phase `roomKinds`, from 0.24.0 with kernel 0.13.0-beta.7, which lets the carrier give a room it made its kind outside the hook). The last section answers `report: {protectedRooms, hint?}` (from 0.24.0, kernel feature `hook-report`): the rooms passed over in all sections, counted in `state.protectedRooms` from section to section; the kernel logs it (`lifecycle hook report`, level info) and names it in the report of a sync run as a job (field `modules`), not after `module install` and a restart. `setup` is idempotent: a later run passes over rooms with a kind and
an existing key, and gives the kind only to rooms still without one. A room whose protection cannot be read is passed over the same way. Nobody is
seated and no assignment ends. All updates of a section go in one
order, so a room the kernel refuses holds back the whole section. A section takes at most 50 mailboxes and stops when its time budget is spent; while
mailboxes are left it answers `more: true` with `state: {"roomKinds": <cursor>}`, and the kernel
calls it again with that `state` and `section`. The cursor is the last mailbox the section looked
at (or the end of the kernel's page), and the next section starts behind it: `more` comes only
after progress, so the hook cannot loop. A section that writes nothing still moves the cursor;
a refused update fails the upgrade (the kernel would discard the order anyway).

Its only other write is the tenant's `mail:CursorKey` when
there is none yet, written in the hook's own order (the activation or upgrade): a transaction
beside that order cannot write into the module room, which the sync writes and holds in the same
order (`tx.written_in_order`, or a wait ending in `order.retry`), so earlier versions never made the
key there. A failed `order` in module code discards the whole lifecycle
order even when the error is caught, so the hook asks first: the module room known (`mail.no_room`),
the carrier allowed to create the key there (`may`, `mail.no_cursor_key`), the random source working
(`mail.no_random`). When any of these fails nothing is written, the answer adds
`cursorKey: {error}`, the error is logged, and the first stock run that seals a cursor makes the
key (in a transaction of its own); the activation or upgrade never fails over the key. What earlier
versions left is unfinished work found
by named filters: mailboxes with a room that are no channel of `dms` yet (filter
`channelToAdopt`) are adopted by the phase `channel` of `prepareStock`, which passes over and
reports any that `dms:adoptChannel` would refuse (`mail.channel_not_adoptable`), and a mailbox
becomes a channel when it is created or moved. It answers `{linked: 0, created: 0, skipped: [],
more, state?, roomKinds, protectedRooms, pendingMailboxRooms, pendingChannels}` (`roomKinds`: the
rooms given the kind in this section; `protectedRooms`: those passed over for a protection): `pendingChannels` true when such a mailbox
is left; `pendingMailboxRooms` true when a mailbox without a `room` and without a connection is
left; the phase `mailboxRooms` of `prepareStock` gives those
their rooms, in pieces (a mailbox that still lies in the room `createMailbox` made with it is
linked to it, as `linkMailboxRoom` does, if that room has the kind `mail:mailbox`; any other gets
a new room of the kind below `mail` and moves there; mailboxes of mailbox connections and
mailboxes outside `mail` are left as they are).

## The room of a deleted mailbox

`dropMailboxRoom` runs after the delete of a mailbox (also of one deleted with a whole of another
module), as the carrier, and writes the delete of the room in the same order. From kernel
0.13.0-beta.5 deleting a room ends its seat groups, their memberships and assignments as the
kernel: the right to delete the room is enough.

**Why the hook checks first.** An `after` hook writes into the order that fired it, and a write
the kernel refuses aborts that whole order, also when the module catches the error: there are no
savepoints. A refused room delete would so undo the delete of the mailbox. A transaction of its
own does not help here: the room's delete ends memberships, which the kernel writes in no
transaction (`tx.unsupported`), and a transaction runs beside the open order, where the mailbox
is still alive. So the hook writes the delete only after asking everything that can refuse it,
and leaves the room as it is otherwise. It deletes the room only when

- it is of the kind `mail:mailbox` and no other live mailbox points to it (else `kind`,
  `in_use`; `unreadable` when the carrier cannot read the room);
- the carrier may delete it (`may(room, "delete")`, which takes blocks into account; else
  `rights`): the carrier holds `delete` on `base:Room` and `base:Folder` only at `mail` and
  `mail-private`;
- nothing lies there that ends only with the right to grant it. Any group, assignment or
  membership placed in the room but the room's own seat groups (`base:Group.seat` set, named
  `seat:<room>:…`), their assignments and the memberships in them ends with the room only with
  `grant` on it, which the module's carriers do not hold there, and the kernel's trial does not
  tell: it deletes on trial as the guardian role, and the rights count only at the real delete.
  The hook reads the groups, assignments and memberships placed in the room (`query` with the
  filter key `room`, kernel feature `query-room`; `read` on `base:Group`, `base:Assignment` and
  `base:GroupMembership` at `mail` and `mail-private`) and leaves the room when one is not of its
  seats (`grants`: a direct assignment of `mail:reader` from before the seats, a membership in a
  group of another room) or when it cannot see them all (`grants_unknown`: it may not read them
  there, as in a connection's mailbox room outside the module rooms, or there are more than 200
  groups or assignments or more than 2000 memberships);
- the kernel's trial (`blockers`) finds nothing in the way: live references (`referenced`),
  objects that lie only in the room (`not_empty`), and whatever else the trial answers, by its
  error id: a delete lock, a frozen object, an order an invited agent started (`grant.reserved`:
  such an order ends no assignment, group or membership, so no seat), or a room a placement rule's
  end still holds (`placement.end_reserved`). The kernel counts there only the links of live
  objects, so the channel end of the deleted mailbox does not hold its room.

Otherwise the room stays as it is, with its seats and their holders; the hook answers `{room,
deleted: false, reason}`, which reaches no caller, and the delete of the mailbox goes through. The
last phase `leftRooms` of `prepareStock` lists such rooms (filter `leftMailboxRoom`: rooms of the
kind no live mailbox points to; `rooms`, `reasons` with the code above for each of them as the
module finds it at that call, `clear` when nothing stands in the way any more, and `roomsOthers`
the count of those the caller cannot read), and whoever may grant there ends what is in the way, unseats the holders if
wanted, and deletes the room. Detaching the mailbox type leaves the room.

## `fillWindow`

After an update of a mailbox that writes `sendWindow`, the oldest waiting mails of the mailbox take
the free places in the window, as the carrier. See
[architecture.md](../architecture.md#send-window).

## `endDeposits`

After an update of a mailbox that writes `access`, `depositWithPassword` or `connection`, when the
mailbox may no longer be deposited in (from 0.23.0: `imap-oauth`, or an IMAP password without
`depositWithPassword: true`), its queued deposits end as the carrier, in the order of the update
(as `fillWindow` writes: a dry run or an aborted order ends nothing), each expecting the version
read: `failed` with `depositError` `{class: "target", code: "mail.no_deposit_way"}`, or `unclear`
when an append was begun. At most 20 deposits within about 2 s; the rest the phase
`depositRights` of `prepareStock` ends. A deposit the drone holds locked refuses the write and so
the update (`lock.held`): stop the drone first, or update again later. It answers `{ended, left}`,
which reaches no caller. See [ops.md](ops.md#deposit).

## `checkLetterheadSeries`

Before a mail is linked to a letterhead series (`letterheadSeries`), asks first whether the writer
may read the series (`read@tpl:Template`) (the carrier itself, moving drafts in `prepareStock`, is
not asked): if not,
`mail.bad_letterhead` "cannot be read", the same for every series, so nothing is learned about one
the writer cannot see. Then it reads the series as the carrier: it must be a `tpl:Template` of
`kind` `letterhead` (`tpl` 0.5.0-alpha.3), or of `kind` `other` carrying `mail:LetterheadSeries`
(series made before), have an edition in force
(`current`) and not be retired (`tpl:Retired`); otherwise `mail.bad_letterhead`. Whether the frame
of the edition can be used is checked when a mail is built. `letterheadEdition` of a mail is
linked only by the module (`mail.module_only`); unlinking it is free, so a mail can be deleted.
The hooks of `tpl` do not look at part types of other modules at a series: this is mail's own
check. A series retired or unmarked later is not this hook's: building a linked draft asks only
that the sender reads the series and that it has an edition in force (or the one the mail was
built in); the mark is not asked for again.

On `create` of the mark (attached, or a series made with it): the series must be of kind `other`
or `letterhead`, as the order writes it or as the carrier reads the series
(`mail.bad_letterhead`, naming that whoever attaches it needs `tpl:user` or `tpl:author` to see
the series).

On `delete` of the mark: taking it off a series (`detach`) is the module's alone
(`mail.module_only`; a letterhead ends with `tpl:retire`), and deleting an object that carries it
needs `delete@tpl:Template` on it (`rights.denied`), so that a right on the mark alone never
deletes a series. No profile of mail holds `delete` on the mark; on kernel 0.13.0-alpha.4 (deleting
an object
needed `delete` on each of its types) a marked series was therefore not deleted at all. From
kernel 0.13.0-beta.1 (which this version requires) a right to delete one type deletes the whole
object, so this hook is what
keeps a right on the mark from deleting a series; a series of kind `letterhead` carries no mark,
and a letterhead series a draft or a mail not frozen yet is built in is protected by that
reference (`letterheadSeries`, `letterheadEdition`) until it is released.

`checkModuleOnly` lets through an update that names only part types of other modules (for
example `dms` writing `contentHash` at an attachment with an open `mail:TnefOrder`); a value of
one of mail's types is the module's.

## `checkLetterhead`

Kept for the stock: letterheads of earlier versions. Refuses a letterhead whose frame cannot be used
(`mail.bad_letterhead`): no `name`, no
`{{ content }}` slot in `html` (or in `txt` when given), values other than `content`, a remote
reference (image, stylesheet or CSS `url(…)` on the web), or an SVG image (also as an inline
`data:image/svg+xml` URL). A letterhead file that is SVG (by name, media type or file name of its
content) is refused as well. Missing files are checked when a mail is built.

## `checkAttachment`

- An update that sets any `tnef…` attribute needs the right to write the attachment's mail
  (`mail.tnef_fields`); the TNEF worker writes nothing itself, the module writes its reports.
- Linking a part to a TNEF attachment (`fromTnef`) is accepted only for a part with `tnefDepth` of
  the same mail; unlinking one only when the order deletes it (`mail.tnef_fields`).
- Unlinking an attachment from its mail is refused unless the order deletes it
  (`mail.attachment_fixed`); linking it to another mail while it has one is refused before the
  link, for anyone but the module (`mail.attachment_fixed`).
- An attachment of a protected mail (see `checkMail`: held, received or sent and not frozen, or of
  an unsent campaign; also of their nested mails) is written only by the module
  (`mail.module_only`): updates (but one that writes only `contentHash`), deletion (except with an
  unsent campaign mail), content, the texts `txt` and `html`, and links at `mail`, `fromTnef`,
  `concerns` and `duplicateOf`. A new attachment is caught when it is linked to such a mail (the
  link's other end is the mail). Derived texts and attachable types of other modules stay
  writable. The mailing module's carrier (`create@mail:CampaignWrite` at the mail) still writes
  the attachments of an unsent campaign mail.
- A clone of an attachment (`create` with `clonedFrom`) is refused with `mail.not_clonable` when
  the mail of its source could not be cloned (see `checkMail`); a clone of it alone would hang at
  that mail. Any other create of an attachment passes this hook.

## `checkModuleOnly`

`mail:SendOrder`: others may attach it with `resendIfUnclear` at most (the rights decide who:
`create` on `mail:SendOrder`, profile `sender`); every other write is the module's, detaching too
(`mail.module_only`, hint `withdrawSending`). The kernel discarding the order's failure runs this
hook as well and marks no discard yet: in the kernel's own identity (the nil account) the write of
the failure part (`resolution`, `resolvedAt`, `resolvedBy`, the first operation of both a discard
and a retry) and every detach are let through, by this hook, `checkMail` and `checkAttachment`
alike. That identity means "the kernel writes", not only a discard: its cleanup when a module
is deactivated or removed runs without an account too. Every account with an id is refused,
administrators included. `mail:SendLog`: only the module.

Any create, update or delete of a `mail:ArchiveTask`, a `mail:Source`, a `mail:CutRecord`, a
`mail:Recheck` (also linking a re-check), a `mail:Imported`, a `mail:TnefOrder`, a
`mail:ArchiveOrder`, a `mail:RecheckOrder` or a `mail:DeliveryEvent` (also linking it), any update
or content of a `mail:ArchivePdf`, any create, update or delete of a `mail:Campaign` (also
linking a mail to it at its end `mails`), any create of a `mail:OwnMailbox`, a `mail:SendRight`,
a `mail:CampaignWrite` or a `mail:DeliveryReport`, and any link or unlink of a mail's `replaces` or
`replacedBy`
(`checkMail`) (also attaching and detaching it) that is not the module's own write as its carrier
is refused (`mail.module_only`). The orders of the inbox and the archive, `mail:CutRecord`, open
archive PDFs and re-checks are processing types: a detach by the kernel (the nil account, when an
administrator discards a failure) is let through as for `mail:SendOrder`. The workers and drones
hold `write` on them only to lock them.

## `placeWork` and the work room `mail-work/smtp`

`mail-work/smtp` holds the mails of two filters, `sendWork` (an order) and `reportable` (the queue
of earlier versions): a mail leaving one stays while it matches the other.

## `upgradeSending`

On the upgrade, as the carrier: only reads. It answers `{pendingStock, pendingUnheld}`: whether
mails of the queue of earlier versions, open mails stored finished that miss a flag (the
`flags` phase of `upgradeStock`), or (from 0.27.0) open mails without `direction` (its
`direction` phase), are left, and whether some of them no drone can hold (the
schedule `convertStock` turns those). It writes nothing over the stock (a drone's lock on one mail
would hold the tenant's upgrade back) and never answers `more`.

## Schedule `convertStock`

Every 10 minutes, as the carrier (anyone else: `mail.module_only`): one page of 50 of the queue
of earlier versions that no drone can hold (failed mails, queued or cancelled ones outside the old
send window) becomes orders and send logs as with `upgradeStock`, and the inbox and archive work
of earlier versions (archive tasks, mails waiting for TNEF; pages of 20 under a time budget)
becomes orders, as with `upgradeStock`. Answers `{done, passed, inbox}`; once nothing is left it
only reads. The mails in the old send window, and the open received mails without
`mail:Imported`, stay for `upgradeStock`.

## Schedule `freezeReady`

Every 10 minutes, as the carrier (anyone else: `mail.module_only`): up to 50 mails of the filter
`readyToFreeze` are frozen, each in an order of its own (the letterhead and campaign links end
first). It pages on through the filter (pages of 50) until 50 are frozen, the filter ends or its
time budget is spent, so that mails the kernel keeps refusing do not hold back the ones behind
them. A mail whose work is not done yet (an order to send or archive, a TNEF attachment with its
order, an uncut mail, a re-check order) is passed over; a mail whose archive PDF is wanted and
not made gets its `mail:ArchiveOrder` instead of the freeze. Answers `{frozen, archiveOrders,
failed, firstFailure, more}`; each mail is written in a transaction of its own, and a mail the
kernel refuses counts in `failed` (the first one in `firstFailure` `{mail, error, params?}`, with
the kernel's error id and the parameters that name nothing the caller may not see, see `ops.md`,
*Errors*); it is tried again next time. The module also writes a line to its standard
error, which the kernel need not collect: rely on the result fields.

## `onOrderDetached`

After `mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder` or `mail:CutRecord` is detached,
as the carrier, but only when the kernel detached it (an administrator discarded its failure in
the failure list; the module's own detaches pass without work). A discarded archive order sets
`archive` of the mail to `false`, so the mail freezes without an archive PDF. Discarded inbox work
marks the top mail `incomplete` in its `mail:Imported` (`incompleteReason` `tnef`, `recheck` or
`cut`; `mail:Imported` attached as `stock` when missing) and, when no other inbox work is left,
attaches its archive order. The mail then freezes as it is.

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
failure hung), the hook settles the mail as sent: letterhead link ended, archive order attached,
`bounceUntil` set; the schedule freezes it later.

## `checkSending`

In phase `transaction`, once per order, for the mails that had `mail:SendOrder` attached or
detached: a mail whose send log says `sent` carries no order (`mail.already_sent`), nor one whose
deposit to the drafts folder is queued (`mail.deposit_queued`), nor a received mail (one carrying
`mail:Imported`, `mail.imported`); a mail whose order was detached has an outcome in its send log
(`mail.send_log_missing`).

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

## `releaseReferences`

From kernel 0.13.0-beta.1 a delete keeps the object's links, and a live reference from outside
what an order deletes refuses the order at its end (`object.referenced`); frozen and deleted
objects hold no reference that counts. The hook runs in phase `after` of a delete (not of a
detach, which runs the same hooks), also for a mail or attachment deleted with a whole of another
module (`deletedWith`, kernel 0.13.0-beta.5; `op` is then the delete of that whole), and asks the
kernel, as the carrier, what still points at the deleted object (`blockers`). The module's own references among them are released in the same
order, as the carrier, until none is left (at most 20 rounds of 100). An object the carrier still
reads alive was not deleted, and nothing is released for it; a read that fails otherwise than
with `object.not_found`, and an error of `blockers`, fail the hook with that error, so the order
fails with its cause. From kernel 0.13.0-beta.2 `get` answers an object the same order deleted,
marked `"deleted": true`; the component reads such an answer as `object.not_found` (`gone`), so
the hook and every check of the module see the object as gone, as on earlier kernels:

| Reference | Release |
|---|---|
| `mail:Source.mail`, `mail:Recheck.mail`, `mail:ArchiveTask.source`, `mail:ArchivePdf.source`, `mail:DeliveryEvent.mail` | the referencing object is deleted (it only describes the deleted mail) |
| `mail:Recheck.replacement`, `mail:Mail.replaces`, `mail:Mail.campaignRef`, `mail:Mail.letterhead`, `mail:MailAttachment.fromTnef` | the live object unlinks (`target` the deleted one) |

Everything else stays and protects its target: `mail:Mail.mailbox` (a mailbox with live mails),
`mail:Mailbox.room`, `mail:Mail.letterheadSeries` and
`mail:Mail.letterheadEdition` (a letterhead in use is retired, not deleted), and references of
other modules (`tasks:Task.concerns`, `dms:Document.duplicateOf`, binders). A reference pending in
another open transaction is that transaction's. The kernel's refusal names what is left.
`mail:Mailbox.readers` is weak (from 0.19) and derived from the seats of the mailbox's room (from
0.22): it protects no account or group, and the kernel ends the link itself when one is deleted;
no hook of the module runs for that, and none is needed.
Weak references of `dms` (from `dms` 0.7.0-alpha.20: its records of a document, `concerns`, the
readers of a channel) protect nothing either: `blockers` never names them, so the module's runs
neither count nor release them, and the kernel ends their links with the target. A mail or
attachment not frozen yet whose `concerns` points at a deleted object loses that link without a
hook of the module (the guard `mail.module_only` does not see it); a frozen one keeps it.

The module's own deletes in runs over many objects ask first (`blockers`) and leave out what is in
the way: `freezeStock` keeps such a deposit preview (`deposits.referenced`), the upgrade of the
stock such an archive task (`referenced`); an object the kernel cannot answer for (`lock.held`,
`blockers.unavailable`, …) is no reference: its mail or task is passed over as a failure. A dry
run of `freezeStock` asks as well. `deleteCampaign` unlinks the mails still pointing at the
campaign in calls of their own (where a call stopped is kept at the campaign) or in the delete's
order before the delete (the hook then finds
none left; an unlink after the delete would find no reference and fail the order). A restarted cut
(`failCut`) asks first too and is refused with
`mail.cut_blocked` (the kinds of reference only) while another module points at a part it would
delete. A new deposit preview and `send` delete parts of a mail that nothing of the module points
at; a reference of another module to one of them refuses that call with the kernel's
`object.referenced`.
