# Tenant administration

What a tenant administrator sets up for mail: activating the module, mailboxes and their readers,
and the profiles of people, agents, drones and workers. Profiles are assigned with
`POST /v1/assignments` as for every module (see the kernel's tenant administrator guide).

## Activating

The module is mandatory: it is active in every tenant from the start, together with `base` and
`dms`. Activation creates the module rooms (`mail`, `mail-private` and the work rooms
`mail-work/smtp`, `mail-work/imap-proposal`, `mail-work/tnef`, `mail-work/archive`), the profiles
below and the carrier `system`, and runs the lifecycle hook `setup`, which does no work over the stock (`prepareStock` gives
mailboxes without a room one).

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
  then act at the root room and reach everything below it: `mail-private`, the work rooms, and the rooms of other
  modules.

Create mailbox rooms below `mail` (`createMailbox` does).

| Profile | For | What it allows |
|---|---|---|
| `mail:reader` | people and agents who read mail; the readers of a mailbox (at its room) | reads mailboxes, mails, attachments (with their loose `dms` documents and images), deposits, archive PDFs and the origins of mails (`mail:Source`) |
| `mail:importer` | importers that also read | `reader`, and creates mails and attachments; changes nothing |
| `mail:drafter` | people and agents who work with mail but do not send | `importer`, and writes, moves and deletes mails and attachments (drafts among them); deletes and moves archive PDFs; deletes deposits (cancels them); reads archive tasks and letterheads; may put drafts into the drafts folder, but not `send`. Frozen mails, attachments and archive PDFs it can no longer change or delete |
| `mail:sender` | people and agents who send mail | `drafter`, and sends from the mailboxes below the room it is assigned at (`send`, `cancelSend`, `sendRendered` without a mailing): it may create the marker `mail:SendRight` there |
| `mail:clerk` | existing assignments only (deprecated) | the same as `sender`; kept so that existing assignments keep working. Assign `drafter` or `sender` instead |
| `mail:mailboxAdmin` | administrators of mailboxes | creates, writes and deletes mailboxes (with their `dms:Channel` part) and names their readers; reads archive tasks; `createMailbox`, `linkMailboxRoom`, `retryArchive`, `retryCut`, `freezeStock`, `prepareStock` |
| `mail:mailboxUser` | modules that build their own messages; people who bring in their own mail with a client on their computer | reads mailboxes and letterheads (`compose`); may make one own mailbox per address with `createOwnMailbox`, in a room below `mail-private` that no drafter or sender reads, and then gets `mail:reader` and `mail:importer` at its room from the module |
| `mail:letterheadEditor` | whoever designs letterheads | writes letterheads and their files |
| `mail:fetcher` | the fetching drone only | reads mailboxes in `mail` and `mail-private`, stores mails with `import`; reads no mail |
| `mail-smtp:dispatcher` | the sending drone only (way module `mail-smtp`, not yet packaged: the operator installs it from source and activates it first, see [Way modules from source](../operator/README.md#way-modules-from-source)) | reads mailboxes and campaigns; reads the mails in `mail-work/smtp`, writes them only to lock them, and reports on them |
| `mail-imap-proposal:depositor` | the depositing drone only (way module `mail-imap-proposal`) | reads mailboxes; reads and writes the deposits in `mail-work/imap-proposal` and reports on them; reads no mails |
| `mail:archiver` | the archiving worker only | reads mails, archive PDFs and archive tasks; locks (writes) and reports on the archive tasks in `mail-work/archive` |
| `mail:tnefReader` | the TNEF worker only | reads mails and attachments; locks (writes) and reports on the attachments in `mail-work/tnef` |

Assign the drone and worker profiles (the last five) **without a room**: each of their rights then
acts at the room it names (reading in `mail` and `mail-private`, writing in the program's work
room). A drone or worker reports only on objects in its work room, through the marker type
`mail:Report` that only its profile may create there; a drafter or sender cannot report in its place.

`keeper` belongs to the module's carrier `system`, `ownerGrant` to its carrier `owner`; do not assign them. `owner` hands on only `mail:reader` and `mail:importer`, only below `mail-private` at the room of a person's own mailbox and only to that person, in `createOwnMailbox`, which only a person starts (not an agent or drone). Those assignments carry `origin` `module:mail`; ending one takes the person's access to that mailbox, and calling `createOwnMailbox` again gives it back.

**Readers of a mailbox.** A mailbox's `readers` are recorded only; they give no rights. To let an
account or group read a mailbox, assign it `mail:reader` at the mailbox's room. `createMailbox`
names the profile and the room in its answer (`readers`):

```sh
curl -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
     -d '{"profile": "mail:reader", "carrier": "<account or group id>", "room": "<mailbox room id>"}' \
     $SERVER/v1/assignments
```

Assigning needs the right to grant rights in that room. The module records `readers` but never
assigns profiles itself; keep the assignments in step with the record.

**`mail-private`.** The mailboxes of mailbox connections, and their mails, lie in `mail-private`
as well as in the mailbox's own room below the connection's room. No profile of a person names
`mail-private`, so `reader`, `importer`, `drafter` or `sender` assigned without a room (acting at `mail`) does
not reach them; only drone and worker profiles do. Such a mailbox has no readers: who reaches it
follows from the rights at the connection's room, which its room lies below. To give a person or
an importer a connection mailbox, assign `mail:reader` or `mail:importer` at the mailbox's room.

Points to watch:

- **`letterheadEditor`** decides what every mail framed by that letterhead shows: give it with
  care.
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

Create it with the operation, not with a plain create, so that it gets its room:

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/createMailbox -d '{
    "name": "Accounting inbox", "server": "imap.example.org", "account": "accounting@example.org",
    "credentialRef": "accounting-imap", "readers": ["<group id>"],
    "smtpServer": "smtp.example.org:465", "smtpSecurity": "tls", "appendSent": true }'
# {"mailbox": "<id>", "room": "<id>", "readers": {"profile": "mail:reader", "room": "<id>", "hint": "..."}}
```

- The caller needs `mailboxAdmin`. A mailbox with the same `server` and `account` is refused
  (`mail.mailbox_exists`). A `parent` outside `mail` is refused (`mail.bad_parent`).
- `readers` are accounts or groups; the mailbox records them, but they read the mailbox, its
  mails, attachments, archive PDFs and whatever else lies in its room only once you assign them
  `mail:reader` at the mailbox's room. Change the record later by writing the mailbox; the
  assignments are yours to keep in step.
- Sending and depositing fields, `sendRate` and `sendWindow` are listed in the
  [operator guide](../operator/README.md#mailbox-fields).
- A mailbox without a room (made before module 0.7) gets one automatically: the first phase of
  `prepareStock` (`mailboxRooms`) links or creates rooms for them. `linkMailboxRoom {id}` remains for a single
  mailbox.
- A mailbox reached through a mailbox connection is created with `createConnectionMailbox` by an
  account that may read the connection and create a mailbox in the connection's room (its owner or
  its drone). The mailbox lies in `mail-private` and in its own room below the connection's room.
  Nobody is made its reader: assign `mail:reader` at its room to whoever should read it.

## Letterheads

A letterhead (`mail:Letterhead`) has a `name`, an HTML frame with `{{ content }}` where the text
goes, an optional text frame, and its files (`mail:LetterheadFile`: images, stylesheets, fonts,
named as the frame uses them; no SVG; nothing loaded from the web). A draft links one through
`letterhead`; deleting a letterhead unlinks the drafts that use it.

## After an upgrade from module 0.12

Module 0.13 (kernel 0.12) replaces the profiles with conditions:

- `mailboxReader` is gone: give the readers of each mailbox `mail:reader` at the mailbox's room.
  The module records `readers` but does not assign profiles itself.
- `mail:dispatcher` and `mail:depositor` are gone: the drones get `mail-smtp:dispatcher` and
  `mail-imap-proposal:depositor` from their way modules (`mail-smtp` is not yet packaged: the
  operator installs it from source and activates it before `mail-smtp:dispatcher` can be assigned,
  see [Way modules from source](../operator/README.md#way-modules-from-source)); `archiver` and `tnefReader` keep their
  names with new rights. Assign all of them without a room.
- Call `prepareStock` until `next` is `null`, before `freezeStock`. It brings what earlier versions
  stored into the rooms, phase by phase: open received mails under a localized or prefixed drafts
  or trash folder (`Entwürfe`, `INBOX.Drafts`, `Papierkorb`, …) get `Drafts` or `Trash`, so
  `freezeStock` leaves them open; mailboxes without a room get one (phase `mailboxRooms`), mailboxes the
  depositing drone reaches go into its work room, mails into the room of their mailbox (those of
  connection mailboxes into `mail-private` as well), mails and attachments with work into the work
  rooms, and deposits to their way and work room. It handles at most `limit` objects per call
  (default 50, at most 200; at most 50 mails when it moves mails) and answers
  `{phase, done, skipped, next}`; call it again with `after` set to `next`. It touches only objects
  of mailboxes you may write (the tenant administrator may write all) and never readers. Running it
  again changes nothing.

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/prepareStock -d '{"limit": 200}'
# {"phase": "folders", "done": 3, "skipped": 0, "next": "mailboxRooms:"}
```

A queued mail is fixed as a whole for everyone but the module, and keeps its mailbox; take it back
with `cancelSend {id}` (it becomes `failed`).

**Freezing.** From module 0.13 received mails are final once imported and sent mails once the
drone reports them sent (frozen): nobody, the tenant administrator included, can change or delete
them, their attachments or nested mails; only derived texts are still written. Mails delivered into
`Trash` or `Drafts` stay open. Freeze the mails stored before with `freezeStock`, after
`prepareStock` is through: count first, then call it until `next` is `null`. `count: true`
counts a whole stock fast (200 mails per call by default, at most 500; per set of rooms, which
names the mailbox's room; without deposits; mails waiting for TNEF parts count as `frozen`); `dryRun: true` does each mail as a run would, without writing.

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/freezeStock -d '{"limit": 100, "dryRun": true}'
# {"frozen": 87, "waiting": 2, "open": 11, "skipped": 0, "skippedFor": {"notWritable": 0, "cannotFreeze": 0}, "deposits": {"deleted": 1, "failed": 0}, "next": "<id>", "dryRun": true}
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/freezeStock -d '{"count": true}'
# {"frozen": 190, "open": 10, "skipped": 0, "skippedFor": {...}, "byRoom": {"<room>": {"frozen": 190, "open": 10, "skipped": 0}}, "next": "<id>", "dryRun": true, "count": true}
```

It deletes deposit previews of those mails and marks queued deposits `failed`. When a call runs
into the kernel's time limit, call it again with the same `after` and a smaller `limit`. A mailbox
with frozen mails can no longer be deleted. An archive task whose tries are over (`failed`) is
opened again with `retryArchive {id}` (the task or its mail).

`freezeStock` cannot be undone: a frozen mail is never unfrozen. Note before running it: mails in
`Junk` freeze too and can then no longer be deleted (spam handling is planned); objects that mails
point to through `concerns` or `duplicateOf` can no longer be deleted while a frozen mail points to
them, and `concerns` of a frozen mail can no longer be changed (tasks, projects and binders that
should relate to a mail later must hold the reference on their side; binders of `dms` 0.5 hold
their documents at the binder and take frozen mails); a sent mail still linked to its
letterhead loses that link, so the letterhead stays deletable; `skipped` counts mails of mailboxes you may not write (another administrator who may write
them must run it as well) and mails in rooms where the module may not freeze
(`skippedFor` says which).

**A mail waiting for TNEF** (`waitsFor: "tnef"`, filter `mail:waitingForTnef`) stays open and is
written only by the module until the TNEF worker reports on its last TNEF attachment. There is no
deadline: a worker that never reports leaves the mail waiting. The way out is to give up on the
attachment by hand. Only the TNEF worker's account holds the marker in `mail-work/tnef`, so the
call needs that account's token: ask whoever runs the worker, stop the worker first, and send
`mail:failTnef {id: <the TNEF attachment>, status: "failed"}` with it:

```sh
curl -s -H "Authorization: Bearer $TNEF_WORKER_TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/failTnef -d '{"id": "<attachment id>", "status": "failed"}'
```

The mail then freezes without the unpacked parts; start the worker again afterwards.

## Planned

Not built yet: spam handling; showing in the views whether a mail is frozen. See [architecture.md](../architecture.md#planned).
