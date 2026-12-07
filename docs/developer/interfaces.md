# Interfaces

How other modules, drones and workers work with mail. Every contract below is a set of operations,
named filters and attributes; nothing is shared beyond them.

## The `dms` module: mails and attachments are documents

`mail:Mail` and `mail:MailAttachment` extend `dms:Document`. Everything that works on documents
works on them: their files, the texts `txt`, `html`, `md` and `mdplain`, `title`, `documentDate`,
`concerns`, `contentHash` and `duplicateOf`.

- A module that relates its objects to a mail or an attachment uses `concerns` of `dms:Document`
  or a reference of its own type; `mail` writes neither.
- Workers of `dms` that make texts of documents (Markdown, text recognition) also reach
  attachments, as far as their profile reaches the mailbox rooms.
- Rights: a right on `mail:Mail` does not cover the inherited document part. Every profile of the
  module that reads or writes mails names `dms:Document` as well; profiles of other modules must do
  the same.
- `mail:ArchivePdf` is deliberately not a document, so document workers leave it alone.

Other modules import the types from `@i3cm/mail` (`i3cm/index.ts`).

## Importers

An importer (a fetching drone, a tool, an agent) fetches messages itself and calls `mail:import`
with the original as an upload handle, the mailbox, and `receivedAt`, `folder` and `flags` as the
server gave them. It needs the profile `importer`. Mails over 16 MiB go as `upload`, `stripped` and
`parts` ([ops.md](ops.md#import)). `mail.duplicate` and the kernel's `integrity.not_unique` both
mean the mail is already stored; `params.existing` names it.

## The sending drone

A drone account with the profile `dispatcher` (see the kernel's drone documentation):

1. Learn of mails through events of `@mail:needsSend`; take them by lock from `@mail:readyToSend`
   (`POST /v1/locks` with the filter; it uses `now()`, so poll it as well).
2. `mail:sendJob {id}` gives `{eml, rcpt, mailbox, messageId, sendRate, copy?}`: the stored
   message (base64), the envelope recipients, the mailbox, the pace (mails per minute) and, with
   `copy`, the request to append the sent message to the IMAP sent folder.
3. Send the message unchanged: envelope sender the mailbox's sender address, recipients `rcpt`.
   Credentials come from the drone's own environment, named by `smtpCredentialRef` (else
   `credentialRef`); the module never holds secrets.
4. Report with `mail:sent {id, status, error?, smtpResponse?, at?}`: `sent` (or `done`), `failed`,
   or `retry` (the module sets the wait). After `version.changed` report again; `mail.not_queued`
   means there is nothing left to report.

The send window needs no work from the drone: it follows the same filters, and a mail moved into
the window raises the same event as a newly queued one.

## The depositing drone

A drone account with the profile `depositor` (plus `importer` when it also fetches):

1. For mailboxes in `@mail:mailboxesWithoutDraftsFolder`, find the drafts folder (`draftsFolder`,
   else the folder marked `\Drafts`) and record it: `mail:draftsFolderFound {mailbox, name,
   uidValidity}`.
2. Learn of deposits through `@mail:needsDeposit`; take them by lock from `@mail:readyToDeposit`
   (or `@mail:readyToDepositImap` for IMAP mailboxes only).
3. `mail:depositJob {id}` gives the frozen message, the target, `depositId`, `messageId`, the flags,
   `confirmedBy` and `confirmedAt`. Check the confirmation (at most 7 days old) and, over a
   connection, its sign-in generation before each append.
4. Append the message unchanged to the target folder (`APPEND` with `\Draft`), and report with
   `mail:deposited`: `deposited` with `uid` and `uidValidity` from `APPENDUID`, `retry` (error
   class `pending` while not ready) or `failed`. Only `class` and `code` of an error are kept.
5. For a mailbox connection: `mail:createConnectionMailbox {connection}` makes its mailbox after
   the first sign-in.

## Workers: archive PDF and TNEF

Both workers follow the same pattern: events of a `needs…` filter, locks from a `ready…` filter,
a job operation that reads only, and two report operations. Only reports count as tries.

| | Archive PDF | TNEF |
|---|---|---|
| Profile | `archiver` | `tnefReader` |
| Filters | `@mail:needsArchivePdf`, `@mail:readyToArchive` | `@mail:needsTnef`, `@mail:tnefOpen`, `@mail:readyForTnef` |
| Job | `archiveJob {id}` → `{worker: "archive-pdf", task: {}, inputs: [{name: "eml", object, sha256}]}` | `tnefJob {id}` → `{worker: "tnef", task: {}, inputs: [{name: "tnef", object, sha256}]}` |
| Success | `storeArchivePdf {id, status: "done", upload, sha256, tool?, toolVersion?, pdfA?, pages?, warnings?}` | `addTnefParts {id, status: "done", sha256, outcome, parts, body?, note?}` |
| Failure | `failArchivePdf {id, status: "failed" \| "retry", errorId?, description?, error?}` | `failTnef {id, status: "failed" \| "retry", …}` |

- Pass the `sha256` of the job back: a changed original is refused (`mail.content_changed`);
  report it as `retry` so the next job takes the new one.
- `mail.not_waiting` needs no report. `mail.kernel_too_old` from `storeArchivePdf` is the
  operator's to fix: release the mail without a report and stop archiving.
- `lock.held`, `version.changed` and `order.retry` are not tries: release the object and take it
  again after a while.
- Poll `readyForTnef` as well as following events: an attachment of a draft that is sent later
  raises no new event.

## Modules that send their own letters

A module that keeps its own letters and sends them through the sending drone calls
`mail:compose` to build the finished message (it stores nothing) and needs only the profile
`mailboxUser` (reads mailboxes and letterheads). Attachments are documents the caller reads, or
upload handles.

## Mailing modules

A mailing module renders its messages itself and queues them with `mail:sendRendered`, up to 50
items per call, in batches of at most 2 MB; on a timeout or kernel error it repeats the same batch
with the same keys (keys already queued come back as `existing`) and halves the batch after two
failures. `mail:cancelCampaign` stops a campaign.

The contract with the mailing object, read by id (the module needs no mailing module installed and
holds no reference to it; `campaign` is a plain id):

| Type | Attribute | Meaning to mail |
|---|---|---|
| `massmail:Mailing` | `status` (string) | `approved`: mails may be queued and move into the window; `cancelled`: anyone who may send from the mailbox may cancel its mails; any other value holds waiting mails back |
| `massmail:Mailing` | `dispatcher` (string) | the account id that sends it; `sendRendered` and `cancelCampaign` compare it with the caller |

`sendRendered` reads the mailing in the caller's identity; the send window reads it as the module's
carrier, and a mailing the carrier cannot read holds nothing back.

## Mailbox connection modules

A mailbox can be reached through a mailbox connection: a sign-in held by the drone that reaches the
mailbox (`access` `davmail`, `server` `postzugang`, no `credentialRef`). The module reads the
connection as a plain object by id and needs no module of it:

| Attribute of the connection | Use |
|---|---|
| `status` | must be `verbunden` (connected) |
| `address` | must equal the mailbox's `account` (case ignored) |
| `generation` | the sign-in generation; a deposit preview is stale after a new sign-in |
| `createdById`, else `ownerId`, else the reference `createdBy` or `owner` | becomes the reader of a mailbox made by `createConnectionMailbox` |

The connection module guards these attributes; `mail` writes `connection` at a mailbox only itself.

## Planned (kernel 0.12)

Not built yet: each drone and worker gets a read profile on the module room and a write profile on
a work room of its own; the sending and depositing profiles move into small delivery-way modules;
the archiving worker's work list becomes a task object (`mail:ArchiveTask`) and its job operations
take the task or the mail as `id`; mails freeze on import and on the `sent` report, so workers of
`dms` write derived texts of frozen attachments with a dedicated right.
