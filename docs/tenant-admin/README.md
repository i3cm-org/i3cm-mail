# Tenant administration

What a tenant administrator sets up for mail: activating the module, mailboxes and their readers,
and the profiles of people, agents, drones and workers. Profiles are assigned with
`POST /v1/assignments` as for every module (see the kernel's tenant administrator guide).

## Activating

```sh
curl -X POST -H "Authorization: Bearer $TOKEN" $SERVER/v1/modules/mail/activate
```

`base` and `dms` must be active. Activation creates the room `mail`, the profiles below and the
carrier `system`. **Planned (kernel 0.12):** the module is mandatory and active from the start.

## Profiles

Rights on mails, mailboxes, letterheads and deposits are given for the module room `mail`; create
mailbox rooms below it. The rights of `mailboxReader` are given for the root room and hold only
where a mailbox names the account (or one of its groups) in `readers`, so it can be assigned
broadly, for example to a group of all staff.

| Profile | For | What it allows |
|---|---|---|
| `reader` | people and agents who read all mail | reads mailboxes, mails, attachments, deposits below `mail` |
| `mailboxReader` | everyone named in `readers` of a mailbox | reads everything in the room of each mailbox that names the account or one of its groups |
| `importer` | importers | `reader`, and creates mails and attachments; changes nothing |
| `clerk` | people and agents who work with mail | `importer`, and writes, moves and deletes mails and attachments; deletes and moves archive PDFs; deletes deposits (cancels them); reads letterheads; may `send` |
| `mailboxAdmin` | administrators of mailboxes | creates, writes and deletes mailboxes and names their readers; `createMailbox`, `linkMailboxRoom` |
| `mailboxUser` | modules that build their own messages | reads mailboxes and letterheads only (`compose`) |
| `letterheadEditor` | whoever designs letterheads | writes letterheads and their files |
| `dispatcher` | the sending drone only | reads mailboxes, mails, attachments; writes only mails it may report on |
| `depositor` | the depositing drone only | reads mailboxes, their rooms and deposits (not mails); writes only queued deposits |
| `archiver` | the archiving worker only | reads mails and archive PDFs; writes only mails waiting for their archive PDF |
| `tnefReader` | the TNEF worker only | reads mails and attachments; writes only TNEF attachments waiting to be unpacked |

`keeper` belongs to the module's carrier `system`; do not assign it.

Points to watch:

- **`letterheadEditor`** decides what every mail framed by that letterhead shows: give it with
  care.
- **Drone and worker profiles** carry plain write rights on the objects in their work lists; give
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
| Send a draft (`send`) | write the draft (`clerk`) |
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
# {"mailbox": "<id>", "room": "<id>"}
```

- The caller needs `mailboxAdmin`. A mailbox with the same `server` and `account` is refused
  (`mail.mailbox_exists`).
- `readers` are accounts or groups; they read the mailbox, its mails, attachments, archive PDFs and
  whatever else lies in its room. Change them later by writing the mailbox.
- Sending and depositing fields, `sendRate` and `sendWindow` are listed in the
  [operator guide](../operator/README.md#mailbox-fields).
- A mailbox created before module 0.7 does not point to its room yet: call
  `linkMailboxRoom {id}` once.
- A mailbox reached through a mailbox connection is created by the depositing drone with
  `createConnectionMailbox`; the creator of the connection becomes its reader.

## Letterheads

A letterhead (`mail:Letterhead`) has a `name`, an HTML frame with `{{ content }}` where the text
goes, an optional text frame, and its files (`mail:LetterheadFile`: images, stylesheets, fonts,
named as the frame uses them; no SVG; nothing loaded from the web). A draft links one through
`letterhead`; deleting a letterhead unlinks the drafts that use it.

## Planned (kernel 0.12)

Not built yet. Profiles lose their conditions: `mailboxReader` is replaced by `mail:reader`
assignments on each mailbox room, kept in step with `readers` by the module; each drone and worker
gets a read and a write profile; `dispatcher`, `depositor`, `archiver` and `tnefReader` are
replaced and their assignments are not carried over. Received mails become final at import
(frozen); a queued mail can be taken back only with `cancelSend`.
