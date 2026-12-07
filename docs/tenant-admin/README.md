# Tenant administration

What a tenant administrator sets up for mail: activating the module, mailboxes and their readers,
and the profiles of people, agents, drones and workers. Profiles are assigned with
`POST /v1/assignments` as for every module (see the kernel's tenant administrator guide).

## Activating

The module is mandatory: it is active in every tenant from the start, together with `base` and
`dms`. Activation creates the module rooms (`mail`, `mail-private` and the work rooms
`mail-work/smtp`, `mail-work/imap-proposal`, `mail-work/tnef`, `mail-work/archive`), the profiles
below and the carrier `system`, and gives every mailbox without a room one (lifecycle hook
`setup`).

## Profiles

Rights act at rooms. Profiles carry no conditions: every right names a fixed room, and a profile
assigned at a room below it acts only there. The profiles of people name the module room `mail`;
create mailbox rooms below it. Assigned at `mail`, a profile reaches every mailbox below it;
assigned at the room of a mailbox, only that mailbox and what lies in its room.

| Profile | For | What it allows |
|---|---|---|
| `mail:reader` | people and agents who read mail; the readers of a mailbox (at its room) | reads mailboxes, mails, attachments (with their loose `dms` documents and images), deposits and archive PDFs |
| `mail:importer` | importers that also read | `reader`, and creates mails and attachments; changes nothing |
| `mail:clerk` | people and agents who work with mail | `importer`, and writes, moves and deletes mails and attachments; deletes and moves archive PDFs; deletes deposits (cancels them); reads letterheads; may `send` |
| `mail:mailboxAdmin` | administrators of mailboxes | creates, writes and deletes mailboxes and names their readers; `createMailbox`, `linkMailboxRoom` |
| `mail:mailboxUser` | modules that build their own messages | reads mailboxes and letterheads only (`compose`) |
| `mail:letterheadEditor` | whoever designs letterheads | writes letterheads and their files |
| `mail:fetcher` | the fetching drone only | reads mailboxes in `mail` and `mail-private`, stores mails with `import`; reads no mail |
| `mail-smtp:dispatcher` | the sending drone only (way module `mail-smtp`) | reads mailboxes; reads and writes the mails in `mail-work/smtp` and reports on them |
| `mail-imap-proposal:depositor` | the depositing drone only (way module `mail-imap-proposal`) | reads mailboxes; reads and writes the deposits in `mail-work/imap-proposal` and reports on them; reads no mails |
| `mail:archiver` | the archiving worker only | reads mails and archive PDFs; writes and reports on the mails in `mail-work/archive` |
| `mail:tnefReader` | the TNEF worker only | reads mails and attachments; writes and reports on the attachments in `mail-work/tnef` |

Assign the drone and worker profiles (the last five) **without a room**: each of their rights then
acts at the room it names (reading in `mail` and `mail-private`, writing in the program's work
room). A drone or worker reports only on objects in its work room, through the marker type
`mail:Report` that only its profile may create there; a clerk cannot report in its place.

`keeper` belongs to the module's carrier `system`; do not assign it.

**Readers of a mailbox.** A mailbox's `readers` are recorded only; they give no rights. To let an
account or group read a mailbox, assign it `mail:reader` at the mailbox's room. `createMailbox`
names the profile and the room in its answer (`readers`).

**`mail-private`.** The mailboxes of mailbox connections, and their mails, lie in `mail-private`
as well as in the mailbox's own room below the connection's room. No profile of a person names
`mail-private`, so `reader` or `clerk` at `mail` does not read them; only drone and worker profiles
do. Give the owner of such a mailbox `mail:reader` at its room.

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
| Send a draft (`send`) | write the draft (`clerk`); the mailbox needs `smtpServer` |
| Take a queued mail back (`cancelSend`) | write the mail (`clerk`) |
| Put a draft into the drafts folder | write the draft: `depositPreview`, `confirmDeposit`, `deposit`; a person's or an agent's account may confirm, since a deposited draft sends nothing |
| Queue a mailing (`sendRendered`) | read the mailbox and create mails in its room; with a campaign, be the approved mailing's dispatcher |
| Stop a campaign (`cancelCampaign`) | create mails beside the mailbox, and be the mailing's dispatcher or the mailing is cancelled |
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
- A mailbox created before module 0.7 does not point to its room yet: call
  `linkMailboxRoom {id}` once.
- A mailbox reached through a mailbox connection is created with `createConnectionMailbox` by an
  account that may read the connection and create a mailbox in the connection's room (its owner or
  its drone). The mailbox lies in `mail-private` and in its own room below the connection's room;
  the creator of the connection is recorded as its reader (assign `mail:reader` at its room).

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
  `mail-imap-proposal:depositor` from their way modules; `archiver` and `tnefReader` keep their
  names with new rights. Assign all of them without a room.
- Call `prepareStock` until `next` is `null`. It brings what earlier versions stored into the
  rooms: mailboxes the depositing drone reaches into its work room, mails into the room of their
  mailbox, mails and attachments with work into the work rooms, and deposits to their way and work
  room. It handles at most `limit` objects per call (default 50, at most 200) and answers
  `{phase, done, skipped, next}`; call it again with `after` set to `next`. It touches only objects
  of mailboxes you may write (the tenant administrator may write all), never readers, and leaves
  the mails of connection mailboxes where they are. Running it again changes nothing.

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/prepareStock -d '{"limit": 200}'
# {"phase": "mailboxes", "done": 12, "skipped": 0, "next": "rooms:"}
```

A queued mail is fixed as a whole for everyone but the module, and keeps its mailbox; take it back
with `cancelSend {id}` (it becomes `failed`).

## Planned

Not built yet: received mails become final at import and sent mails when the drone reports them
(frozen); archive tasks, spam handling and the origins of a mail (`sources`) follow. See
[architecture.md](../architecture.md#planned).
