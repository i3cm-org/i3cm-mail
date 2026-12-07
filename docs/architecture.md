# Architecture

The mail module stores e-mails and prepares mails for sending. It holds data and rules; programs
outside it talk to mail servers. This page explains how the parts fit together; the details are in
the [developer guide](developer/ops.md).

```mermaid
flowchart LR
  subgraph Outside["Programs outside the module"]
    Imp["Importer<br/>(fetches over IMAP)"]
    SD["Sending drone<br/>(SMTP)"]
    DD["Depositing drone<br/>(IMAP APPEND)"]
    AW["Archiving worker<br/>(PDF/A)"]
    TW["TNEF worker<br/>(winmail.dat)"]
    MM["Mailing module"]
  end
  subgraph Mail["mail module (operations and hooks)"]
    I["import"]
    Q["draft, forward, send"]
    R["sendRendered,<br/>cancelCampaign"]
    W["send window"]
    J["sendJob / sent"]
    D["depositPreview, confirmDeposit,<br/>deposit, depositJob / deposited"]
    A["archiveJob / storeArchivePdf"]
    T["tnefJob / addTnefParts"]
  end
  Store[("Kernel: objects in rooms<br/>mail:Mail extends dms:Document")]
  Imp --> I --> Store
  Q --> W
  MM --> R --> W
  W --> Store
  SD -->|filter readyToSend| J --> Store
  DD -->|filter readyToDeposit| D --> Store
  AW -->|filter readyToArchive| A --> Store
  TW -->|filter readyForTnef| T --> Store
```

## Types and rooms

| Type | Role |
|---|---|
| `mail:Mailbox` | One mail account: server, login, sending and depositing settings, readers. Lives in a room of its own. |
| `mail:Mail` | A mail. Extends `dms:Document`; its content is the original message (`message/rfc822`). |
| `mail:MailAttachment` | An attachment or inline part. Extends `dms:Document`; part of its mail. |
| `mail:ArchivePdf` | The PDF/A copy of a mail made by the archiving worker; part of its mail. Not a `dms:Document`. |
| `mail:Deposit` | A draft frozen for the drafts folder of its mailbox: the exact message and where it goes. Part of its mail. |
| `mail:Letterhead`, `mail:LetterheadFile` | A frame for the text of outgoing mails, and its images, stylesheets and fonts. |

Details: [developer/types.md](developer/types.md).

**Rooms.** The module declares one room, `mail`. `createMailbox` creates a room for each mailbox
below `mail` (or below a given parent room), puts the mailbox into it and points the mailbox to it
(`room`). The mails of a mailbox live in that room; attachments, nested mails, archive PDFs and
deposits are parts and follow their mail. The readers of a mailbox (`readers`) read what lies in its
room through the profile `mailboxReader`. The module checks every link of a mailbox to a room
itself: the room must have been made with the mailbox and hold no other mailbox (see
[hooks](developer/hooks.md#checkmailboxroom)).

**Carrier.** The module has one carrier, `system` (profile `keeper`). Operations check the caller's
rights first, then write the steps the caller may not write directly (queue states, reports of
drones and workers, rooms of mailboxes) as `system`. Every such write is listed in
[developer/ops.md](developer/ops.md).

## How a mail is stored

1. **The original** is the mail's content, byte for byte as received (`message/rfc822`, file name
   `mail.eml` unless the importer gives one). Nothing the module derives replaces it.
2. **Header data** become attributes, decoded and on one line each: `title` (subject, or
   "(no subject)"), `subject`, `sender`, `from`, `to`, `cc`, `bcc`, `replyTo`, `recipients`,
   `sentAt`, `receivedAt`, `messageId`, `inReplyTo`, `references`, `contentType`, `folder`,
   `flags`; `documentDate` is the day sent, else the day received.
3. **Texts** are texts of `dms:Document`: `txt` and `html` are the bodies verbatim, `md` is the best
   Markdown (from the HTML, else the plain text; images link to the attachment files), `mdplain` is
   the plain searchable text cut from `md`.
4. **Attachments** (inline images included) are `mail:MailAttachment` objects, each a `dms:Document`
   with its file, its texts and `concerns`. They are parts of the mail and read and written with the
   rights on the mail.
5. **Nested mails** (a `message/rfc822` part) are mails of their own, parts of their `carrier`, up to
   depth 3; deeper ones stay `.eml` attachments.
6. **The duplicate key** `contentHash` (`mailv2:<hex>`) is a SHA-256 over the normalised content. It
   is unique per room among mails; a mail already stored in another room is linked as `duplicateOf`.
   Nested mails have no key.

All of it is written in one order: the mail, its attachments and nested mails exist completely or
not at all.

## Paths

### Import

`import` takes a mailbox (or a room) and the original as an upload handle (or base64), parses it
and writes the order above. Mails over 16 MiB come as the full original, a stripped copy to parse
and the large parts by MIME path. A mail already in the same room is refused (`mail.duplicate`).
The module does not fetch mail; an importer (a drone, a tool, an agent) calls `import`.

### Draft, reply, forward, compose

- `draft` stores a mail with `sendStatus` `draft` in the room of a mailbox: recipients, subject,
  Markdown text, attachments from upload handles. A draft has no original yet.
- `reply` returns a reply draft (recipients, subject, thread ids, start of the body, a message)
  and writes nothing.
- `forward` stores a new draft forwarding a mail: its text quoted, its attachments named in
  `forwarded` (the same objects, not copies), or the original itself as `<subject>.eml`.
- `compose` builds a finished message and stores nothing, for modules that keep their own letters.

Every message is built in one place, by the message builder of the kernel's text library: the
Markdown text becomes a text part and an HTML part, optionally framed by a letterhead whose images
are embedded. See [decision 0008](decisions/0008-one-message-builder.md).

### Send

`send` builds the final message of a draft (or of a failed mail), stores it as the mail's content
with its header data, key and texts, fixes the envelope recipients and queues the mail
(`sendStatus` `queued`, folder `Sent`). Bcc stays out of the message. The sending drone takes
queued mails from the filter `readyToSend`, reads each with `sendJob`, sends it unchanged and
reports with `sent` (`sent`, `failed` or `retry`). A retry waits 1, 5, 15, then 60 minutes.

```mermaid
stateDiagram-v2
  [*] --> draft: draft / forward
  draft --> queued: send
  queued --> sent: sent(sent)
  queued --> failed: sent(failed)
  queued --> queued: sent(retry)
  failed --> queued: send
  queued --> cancelled: cancelCampaign
  [*] --> queued: sendRendered
```

### Mailings

`sendRendered` queues up to 50 mails rendered elsewhere (one per item) in one call, from a
mailbox. With `campaign` the mailing must be approved and name the caller as its dispatcher.
Each item's `key` makes a repeated call safe: a key already queued comes back as `existing`.
`cancelCampaign` cancels the queued mails of a campaign, 50 per call. Such mails are `prerendered`:
never rebuilt, no copy in the IMAP sent folder, no archive PDF.

### Send window

Of the queued mails of a mailbox at most `sendWindow` (1 to 1000, default 10) are in its window
(`inWindow` true). Only those stand in the drone's filters; the others wait queued, oldest first.

- Every drone report takes the mail out of the window. A retried mail goes to the back of the
  queue, so a mail to an unreachable domain rotates instead of blocking the others.
- A retried mail may wait for its next try inside the window ("parked") only while fewer than
  half the window is parked.
- The window is filled, oldest first, whenever mails are queued, a report comes in, a campaign is
  cancelled, or `sendWindow` is written. One fill moves at most 10 mails in.
- Waiting mails of a campaign move in only while their mailing is `approved`.
- It is a soft limit: orders at the same moment may put a few more mails in.
- `sendRate` (1 to 600 mails per minute, default 30) is handed to the drone with every job; the
  drone keeps the pace.

See [decision 0006](decisions/0006-send-through-a-window-with-module-only-queue-states.md).

### Deposit

A draft can be put into the drafts folder of its mailbox instead of being sent:
`depositPreview` builds and freezes the exact message (with Bcc and an `X-I3cm-Deposit-Id`
header) and its target as a `mail:Deposit` with a fingerprint; an account that may write the draft
confirms that fingerprint (`confirmDeposit`); `deposit` queues it; the depositing drone appends it
over IMAP and reports with `deposited`. A deposited draft sends nothing: whoever sends it from the
mail program is the control. See [decision 0009](decisions/0009-deposit-only-what-was-confirmed.md).

### Archive PDF and TNEF

- **Archive PDF.** Received and sent mails with an original (not mailing mails) stand in the
  filter `needsArchivePdf`. The archiving worker reads the job (`archiveJob`), makes a PDF/A copy and
  stores it with `storeArchivePdf`, or reports a failed try with `failArchivePdf` (three tries).
- **TNEF.** Attachments of type TNEF (`winmail.dat`) stand in `needsTnef`. The TNEF worker unpacks
  them and stores the files as further attachments of the same mail (`addTnefParts`), or reports a
  failed try (`failTnef`).

The module renders and parses neither PDF nor TNEF itself.

## Guard hooks

Ordinary writes through the API are checked by hooks of the module
([developer/hooks.md](developer/hooks.md)):

| Hook | Guards |
|---|---|
| `checkMail` | attributes of the queue and the window are written only by the module; a queued mail cannot be changed; only a draft gets a letterhead |
| `checkForwarded` | the writer of `forwarded` must read every object named |
| `checkMailboxRoom` | the room of a mailbox; `connection` only by the module; `sendRate`, `sendWindow`, `sendFrom` in range |
| `fillWindow` | refills the send window when `sendWindow` changes |
| `checkAttachment` | TNEF state and parts; an attachment is not unlinked from its mail |
| `checkDeposit` | deposits are written only by the module's operations |
| `checkLetterhead` | a letterhead can frame a mail; no SVG files |

## Errors

Every error of the module is a JSON object with `error_id` (`mail.<what>`), `description`,
`params`, a `hint` naming the next step, and an HTTP `status`: 409 for conflicts, 404 for objects
the caller cannot see or act on, 422 for well-formed input that cannot be processed, 400 otherwise
(limits included). Errors of the kernel (rights, uploads, `integrity.not_unique`,
`version.changed`, `lock.held`) come back unchanged. The full table is in
[developer/ops.md](developer/ops.md#errors).

## Planned (kernel 0.12)

The following is planned with kernel 0.12 and **not built yet**. Names and details may change.

- **Mandatory module.** `mail` is delivered with the kernel and active in every tenant, like `dms`.
  Paths of operations, type names and ids stay.
- **Freezing.** A received mail is frozen at import, a sent mail when the drone reports it sent:
  original, header data, attachments and nested mails can no longer change or be deleted. Derived
  texts (`md`, `mdplain`) may still be written. A mail with a TNEF attachment waits until the
  worker is done (`waitsFor`) and freezes then. Drafts, queued and failed mails are not frozen.
  Existing mails are frozen in batches by an operation `freezeStock`.
- **Protected queue.** A queued mail (and a mail waiting for TNEF) is written only by the module;
  a new operation `cancelSend` takes a queued mail back to `failed`.
- **Archive PDF as an object of its own.** New archive PDFs point to their mail (`source`) instead
  of being parts of it, are frozen when stored, and the work list moves to a small task object
  per mail (`mail:ArchiveTask`); `retryArchive` reopens a failed task.
- **Delivery ways as modules.** Work rooms and drone profiles for sending and depositing move into
  small modules (`mail-smtp`, `mail-imap-proposal`, `mail-imap`). Profiles no longer carry
  conditions: each drone and worker gets a read profile on `mail` and a write profile on its work
  room. The profiles `dispatcher`, `depositor`, `mailboxReader`, `archiver` and `tnefReader` are
  replaced; mailbox readers get `mail:reader` assignments on the mailbox room, kept in step with
  `readers` by the module.
- **Stricter sending.** `send` refuses a mailbox without `smtpServer` (`mail.no_smtp`);
  `createMailbox` refuses a parent outside the module room (`mail.bad_parent`).
- **Full-text search** over mails through the kernel's search index. Until then mails are found
  through views, lists and filters on their attributes.
- **Spam handling.** A mail marked as spam is kept unchanged (never redacted) but is removed
  from direct access and from search.
- **Several origins of one mail** (`sources`): a list at the mail recording each way the same mail
  arrived or left (fetched, imported, sent, deposited), with account, path and time, appended by an
  operation that also works on frozen mails. Until then a second delivery into the same room is
  refused as `mail.duplicate`, whose `params.existing` names the stored mail.
