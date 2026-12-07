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
| `mail:Letterhead` | create, update | before | `checkLetterhead` |
| `mail:LetterheadFile` | create, update, content | before | `checkLetterhead` |
| `mail:MailAttachment` | update | before | `checkAttachment` |
| `mail:MailAttachment` | unlink at `mail`; link, unlink at `fromTnef` | commit | `checkAttachment` |
| `mail:Deposit` | create, update | before | `checkDeposit` |
| `mail:Deposit` | link, unlink at `mail` | commit | `checkDeposit` |

The module's own writes as its carrier `system` pass the hooks that guard module-only data.

## `checkMail`

Guards the queue and the send window.

- **Module-only attributes.** `campaign`, `campaignKey`, `campaignSlot`, `prerendered`, `inWindow`,
  `queueMailbox`, `queuedAt` and `retryAfter` are written only by the module
  (`mail.module_only`). A value written back unchanged passes.
- **Queue states.** A `sendStatus` that sets or ends `queued` or `cancelled` is written only by the
  module: a mail is queued through `send`, `sendRendered` or a retry report, and cancelled through
  `cancelCampaign`.
- **A queued mail is fixed.** While a mail is queued, `to`, `cc`, `bcc`, `recipients`, `replyTo`,
  `from`, `subject`, `messageId`, `contentHash`, its content and its `txt` and `html` texts cannot
  change (`mail.module_only`). It is sent as it was queued and cannot be withdrawn by editing it.
  Other texts (`md`, `mdplain`) are not the message and stay writable.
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
  checks the end state as `system`: the mailbox must lie in the room it points to; the room must
  have been made with the mailbox (within 10 seconds after it), must not be the module room, must
  not point to another mailbox, and no other mailbox may lie in it (`mail.no_room_of_its_own`,
  `mail.room_shared`). A mailbox outside the room tree cannot be checked and is refused.
- Before every create: attaching `mail:Mailbox` to an existing object is refused (`mail.no_attach`).
- Before every create and update: `connection` is written only by the module
  (`mail.connection_fixed`); `sendRate` must be a whole number from 1 to 600
  (`mail.bad_send_rate`), `sendWindow` from 1 to 1000 (`mail.bad_send_window`), `sendFrom` an
  address (`mail.bad_params`).
- In a tenant with more than 5000 mailboxes the check cannot finish (`mail.too_many_mailboxes`).

Called directly (`checkMailboxRoom {id}`) it answers `{}` or the error for a mailbox the caller
can read.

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
  (`mail.tnef_fields`).
- Linking a part to a TNEF attachment (`fromTnef`) is accepted only for a part with `tnefDepth` of
  the same mail; unlinking one only when the order deletes it (`mail.tnef_fields`).
- Unlinking an attachment from its mail is refused unless the order deletes it
  (`mail.attachment_fixed`).

## `checkDeposit`

Any create or update of a `mail:Deposit` outside the module's operations is refused
(`mail.deposit_fixed`). A deposit is linked only to the draft its target names and unlinked only
when the deposit or the draft is deleted, so a confirmation cannot be written by hand or carried
over to another draft. Deleting a deposit (profile `clerk`) cancels it.

## Planned (kernel 0.12)

Not built yet: `checkMail` will also guard `delete` and the links at `mailbox`, `carrier`,
`concerns` and `duplicateOf` of a protected mail (queued or waiting for TNEF), following nested mails
up to the top mail; `checkAttachment` will guard every write to an attachment of such a mail;
`checkMailboxRoom` shrinks once the kernel protects the `room` end itself; new hooks keep the
readers of a mailbox in step with kernel assignments and guard the archive task.
