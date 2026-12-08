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
| `mail:Mail` | link, unlink at `mailbox` | before | `checkMail` |
| `mail:Mail` | link, unlink at `mailbox` | after | `followMailbox` |
| `mail:Letterhead` | create, update | before | `checkLetterhead` |
| `mail:LetterheadFile` | create, update, content | before | `checkLetterhead` |
| `mail:MailAttachment` | update | before | `checkAttachment` |
| `mail:MailAttachment` | unlink at `mail`; link, unlink at `fromTnef` | commit | `checkAttachment` |
| `mail:Deposit` | create, update | before | `checkDeposit` |
| `mail:Deposit` | link, unlink at `mail` | commit | `checkDeposit` |

Filter hooks run when an object enters or leaves a named filter; lifecycle hooks when the module
is activated in a tenant or its version rises:

| Filter or event | On | Operation |
|---|---|---|
| `@reportable`, `@needsArchivePdf`, `@needsTnef`, `@needsDeposit`, `@reachedOverImap` | enter, leave | `placeWork` |
| module | activate, upgrade | `setup` |

`placeWork`, `followMailbox` and `setup` run only as hooks and write as the carrier.

The module's own writes as its carrier `system` pass the hooks that guard module-only data.

## `checkMail`

Guards the queue and the send window.

- **Module-only attributes.** `campaign`, `campaignKey`, `campaignSlot`, `prerendered`, `inWindow`,
  `queueMailbox`, `queuedAt` and `retryAfter` are written only by the module
  (`mail.module_only`). A value written back unchanged passes.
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
  it (the module giving an existing mailbox its room: `createConnectionMailbox`, `setup`,
  `prepareStock`), must not be the module room, must
  not point to another mailbox, and no other mailbox may lie in it (`mail.no_room_of_its_own`,
  `mail.room_shared`). A mailbox outside the room tree cannot be checked and is refused.
- Before every create: attaching `mail:Mailbox` to an existing object is refused (`mail.no_attach`).
- Before every create and update: `connection` is written only by the module
  (`mail.connection_fixed`), and so is `queueSeq` (`mail.module_only`); `sendRate` must be a whole number from 1 to 600
  (`mail.bad_send_rate`), `sendWindow` from 1 to 1000 (`mail.bad_send_window`), `sendFrom` an
  address (`mail.bad_params`).
- In a tenant with more than 5000 mailboxes the check cannot finish (`mail.too_many_mailboxes`).

Called directly (`checkMailboxRoom {id}`) it answers `{}` or the error for a mailbox the caller
can read.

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
one in `needsArchivePdf` in `mail-work/archive`, a TNEF attachment of a received or sent mail in
`needsTnef` in `mail-work/tnef`, a queued deposit in the work room of its `way`, and a mailbox the
depositing drone reaches (`reachedOverImap`) in `mail-work/imap-proposal`. Leaving the filter takes
it out again.

## `setup`

On activation and upgrade, as the carrier: up to 100 mailboxes without a `room` get one per run
(answer `{linked, created, skipped, more}`; the phase `mailboxRooms` of `prepareStock` handles the
rest). A mailbox that
still lies in the room `createMailbox` made with it is linked to it (as `linkMailboxRoom` does); any
other gets a new room below `mail` and moves there. Mailboxes of mailbox connections and mailboxes
outside `mail` are left as they are (`skipped`, at most 100 listed); it pages past them, looking
at up to 2000 mailboxes per run, so up to that many do not hide the ones after them. Beyond 2000
skipped mailboxes it gets no further on any run (`more: true`); the phase `mailboxRooms` of
`prepareStock` pages through all of them. It moves no mails (`prepareStock` does that) and never
touches readers. Running it again changes nothing.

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

## `checkDeposit`

Any create or update of a `mail:Deposit` outside the module's operations is refused
(`mail.deposit_fixed`). A deposit is linked only to the draft its target names and unlinked only
when the deposit or the draft is deleted, so a confirmation cannot be written by hand or carried
over to another draft. Deleting a deposit (profile `clerk`) cancels it.

## Planned

Not built yet: `checkMail` will also guard `delete` and the links at `carrier`, `concerns` and
`duplicateOf` of a protected mail (queued or waiting for TNEF), following nested mails up to the
top mail; `checkAttachment` will guard every write to an attachment of such a mail;
`checkMailboxRoom` shrinks once the kernel protects the `room` end itself; new hooks guard the
archive task.
