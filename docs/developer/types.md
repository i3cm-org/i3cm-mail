# Types

The types are TypeScript classes in `i3cm/types/mail.ts` (namespace `mail:`); other modules import
them from `@i3cm/mail`. The module requires `base` and `dms`. `?` marks an optional attribute.
"Module only" means the hook `checkMail` refuses any other writer (`mail.module_only`).

## `mail:Mailbox`

One mail account. It lives in a room of its own and points to it through `room`; its mails lie in
the same room and point to it through `mailbox`. The mailbox of a mailbox connection lies in
`mail-private` as well, and its room below the connection's room. A mailbox the depositing drone
reaches (filter `reachedOverImap`) lies in `mail-work/imap-proposal` as well.

| Attribute | Type | Meaning |
|---|---|---|
| `name` | `string`, indexed | display name; also the name of its room |
| `server` | `string`, indexed | the mail server (host, optional `:port`) |
| `account` | `string`, indexed | the login at the server |
| `credentialRef?` | `string` | names the importer's credentials; never holds a secret |
| `description?` | `string` | |
| `smtpServer?` | `string` | outgoing server, `host:port` |
| `smtpSecurity?` | `Enum<"tls" \| "starttls">` | |
| `smtpAccount?` | `string` | SMTP login; default `account` |
| `smtpCredentialRef?` | `string` | names the SMTP credentials; default `credentialRef` |
| `sendFrom?` | `string` | sender address when the SMTP login is not one; checked as an address |
| `appendSent?` | `boolean` | the sending drone also stores each sent message in the IMAP sent folder |
| `access?` | `Enum<"imap-password" \| "imap-oauth" \| "graph" \| "davmail" \| "client">` | how a drone reaches the mailbox; `imap-password` when missing; `client` for a person's own mailbox (`createOwnMailbox`, `server` `client` too, in a room below `mail-private`), whose mails a client on the person's computer brings in, with no drone |
| `draftsFolder?` | `string` | drafts folder to use instead of the server's `\Drafts` folder |
| `draftsFolderName?`, `draftsUidValidity?: Int`, `draftsResolvedAt?: DateTime` | | the drafts folder as the depositing drone found it; clear `draftsFolderName` to let it look again |
| `connection?` | `string`, unique, indexed | id of a mailbox connection; set only by `createConnectionMailbox` |
| `sendRate?` | `Int` | mails per minute the sending drone sends, 1 to 600, default 30 |
| `sendWindow?` | `Int` | how many queued mails the drone sees at once, 1 to 1000, default 10 |
| `readers` | `Ref<base:Carrier>[]` (other end `readableMailboxes`) | accounts and groups meant to read the mailbox; a record only: they read once the tenant administrator assigns them `mail:reader` at the mailbox's room. Empty at a mailbox of a mailbox connection |
| `room?` | `Ref<base:Room, "roomMailbox", "0..1">` | the room of the mailbox; set by the module |
| `queueSeq?` | `Int` | counted up by `sendRendered` in every order that queues mails into the mailbox, so that calls into one mailbox are serialised; written only by the module (`checkMailboxRoom`, `mail.module_only`) |

The sender address of a mailbox is `sendFrom`, else `smtpAccount`, else `account`; it must be an
address.

A mailbox is an inbound channel of `dms`: `@requires(dms:Channel)`, one object carrying both. The
module creates the channel part with the mailbox (`name` the same, `kind` `mailbox`, `state`
`active`) and lets `dms` adopt it (`dms:adoptChannel`: `channelRoom` the mailbox's room,
`ingestTypes` `mail:Mail` and `mail:MailAttachment`, `ingestRooms` the mailbox's room and, for a
mailbox of a mailbox connection, `mail-private`). `channelReaders` stays empty (a `Ref[]`, 0..n):
the mailbox's own `readers` and `room` are kept apart from the channel's ends. At a mailbox, the
names `name` and `description` read the mailbox's own (they hide the channel's; `typecat` warns
`name.shadows_host`); the other channel attributes (`kind`, `state`, ...) can be named at the
mailbox directly. Mailboxes of earlier versions carry no channel until `prepareStock` (phase
`channel`) adopts them.

## `mail:Mail` extends `dms:Document`

An e-mail. Content: the original message (`message/rfc822`). It lies in the room of its mailbox
(and in a work room while a drone or worker has work on it). Nothing is declared unique per room,
since work rooms hold mails of several mailboxes: `import` refuses a second mail with the same
`contentHash` in the mailbox's room (`mail.duplicate`), but two imports of the same mail at the
same moment are not caught. `sendRendered` queues a `campaignSlot` once per mailbox; its calls into
one mailbox are serialised through the mailbox's `queueSeq`. Attachments and nested mails are parts
of their mail and lie where it lies. A received or sent mail is frozen with its parts (see
[architecture.md](../architecture.md#freezing)); only its derived texts stay writable.

Inherited from `dms:Document` and used by the module: `title` (the subject, or "(no subject)"),
`sender` (display name, else the address), `documentDate`, `contentHash`, `duplicateOf`,
`concerns`, and the texts `txt`, `html`, `md`, `mdplain`.

| Attribute | Type | Meaning |
|---|---|---|
| `subject?` | `string`, indexed | the subject as in the header (for a draft, `send` takes `title`) |
| `from?` | `string`, indexed | the address in `From`, else `Sender` |
| `to?`, `cc?`, `bcc?`, `replyTo?` | `string[]` | bare addresses; groups listed member by member |
| `recipients?` | `string[]` | `to`, `cc`, `bcc` without duplicates; for a queued mail, the envelope |
| `sentAt?` | `DateTime`, indexed | `Date` of the message; for a mail sent here, the time the drone reported |
| `dateAsWritten?` | `string` | `Date` when it cannot be read |
| `receivedAt` | `DateTime`, indexed | from the importer, else the topmost `Received`, else `Date`; for a draft the time written |
| `messageId?` | `string`, indexed | without angle brackets |
| `inReplyTo?` | `string` | first id of `In-Reply-To` |
| `references?` | `string[]` | all ids of `References` |
| `contentType?` | `string` | |
| `folder?` | `string`, indexed | from the importer; `Drafts`, then `Sent` for mails written here |
| `flags?` | `string[]` | from the importer |
| `mailbox?` | `Ref<Mailbox, "mails">` | |
| `carrier?` | `@partOf Ref<Mail, "embedded">` | for a nested mail: the mail it is nested in |
| `sendStatus?` | `Enum<"draft" \| "queued" \| "sent" \| "failed" \| "cancelled">`, indexed | missing at received mails; `draft` at drafts, also while they carry an order; removed when sent. `queued`, `sent`, `failed`, `cancelled`: written by earlier versions (the order and the send log tell the state since 0.16) |
| `queuedAt?` | `DateTime` | module only |
| `retryAfter?` | `DateTime` | after a `retry` report; module only |
| `sendAttempts?` | `Int` | reports of the drone so far |
| `sendError?`, `smtpResponse?` | `string` | last error; the server's answer |
| `waitsFor?` | `Enum<"tnef">`, indexed | the mail waits for the TNEF worker before it freezes; module only |
| `archivePdfAt?`, `archiveTries?: Int`, `archiveError?`, `archiveRetryAfter?` | | state of the archiving work of earlier versions; no longer written |
| `forwarded?` | `string[]` | at a draft from `forward`: ids of objects sent along as files |
| `letterhead?` | `Ref<Letterhead, "mails">` | only at a draft; removed once the mail is sent |
| `letterheadName?` | `string` | name of the letterhead the message was built in |
| `campaign?` | `string`, indexed | id of the mailing (an id, not a reference); module only |
| `campaignRef?` | `Ref<Campaign, "mails">` | the campaign of the mailing from the mail's mailbox; linked by `sendRendered`, ended when the mail freezes; only the module links and unlinks it (`checkMail`). Missing at mails queued before 0.16 |
| `campaignKey?` | `string`, indexed | key of the `sendRendered` item; module only |
| `campaignSlot?` | `string`, indexed | `<campaign>\|<key>`; queued once per mailbox; module only |
| `prerendered?` | `boolean` | queued by `sendRendered`, never rebuilt; module only |
| `inWindow?` | `boolean` | a mail queued by an earlier version is in the send window; module only |
| `queueMailbox?` | `string`, indexed | the mailbox a queued mail waits in; module only |

Other ends: `attachments` (`mail:MailAttachment`), `embedded` (nested mails), `archivePdf` (an
archive PDF of an earlier version), `archiveCopies` (archive PDFs, `source`), `archiveTask`,
`sources`, `deposit`.

## `mail:MailAttachment` extends `dms:Document`

An attachment or inline part: content with its file name, texts, `concerns`. Part of its mail
(`@partOf @inheritsRights`): deleted with it, read and written with the rights on the mail.

| Attribute | Type | Meaning |
|---|---|---|
| `mail` | `Ref<Mail, "attachments">` | |
| `contentId?` | `string`, indexed | `Content-ID` of the part |
| `inline` | `boolean` | an image of the HTML body |
| `fromTnef?` | `Ref<MailAttachment, "tnefParts">` | for a part unpacked from a TNEF attachment |
| `tnefDepth?` | `Int` | 1 or 2; depth 2 is not unpacked again |
| `tnefStatus?` | `Enum<"ok" \| "partial" \| "skipped">` | at a TNEF attachment |
| `tnefAt?`, `tnefTries?`, `tnefError?`, `tnefRetryAfter?`, `tnefFromSha256?`, `tnefNote?` | | state of the unpacking work |

## `mail:ArchivePdf`

The archive copy of a mail as one PDF/A file (content `application/pdf`). Not a `dms:Document`.
Frozen as it is made (`@autoFreeze`). A new one points to its mail through `source`, lies in the
room of the mail and takes no rights from it; one stored by an earlier version is a part of its
mail (`mail`, `@partOf @inheritsRights`) and freezes with it. Exactly one of the two is set (hook
`checkArchivePdf`, `mail.bad_archive_ref`).

| Attribute | Type | Meaning |
|---|---|---|
| `source?` | `Ref<Mail, "archiveCopies">` | the mail it was made from |
| `mail?` | `Ref<Mail, "archivePdf", "0..1">` | earlier versions only |
| `tool?`, `toolVersion?`, `pdfA?` | `string` | as the worker reports them (`pdfA`: level, for example `2b`) |
| `pages?` | `Int` | |
| `fromSha256?` | `string` | hash of the original it was made from |
| `warnings?` | `string[]` | what could not be shown |

## `mail:ArchiveTask`

The archive PDF still to make for a mail. Plain (no document, no part), written only by the module
(hook `checkModuleOnly`). It lies in the room of its mail and, while `open`, in `mail-work/archive`.

| Attribute | Type | Meaning |
|---|---|---|
| `source?` | `Ref<Mail, "archiveTask", "0..1">` | the mail |
| `status` | `Enum<"open" \| "failed">`, indexed | `failed` after the last try, until `retryArchive` |
| `tries?` | `Int` | failed tries reported |
| `error?` | `string` | the last error |
| `retryAfter?` | `DateTime` | after a `retry` report |

## `mail:Source`

A further origin of a mail, recorded by `addSource`; written only by the module. In the room of the
mail; it does not change the mail, so it is added to frozen mails too.

| Attribute | Type | Meaning |
|---|---|---|
| `mail?` | `Ref<Mail, "sources">` | the mail |
| `origin` | `Enum<"imap" \| "import" \| "send" \| "deposit">`, indexed | how the mail arrived or left |
| `account` | `string`, indexed | the mailbox account or import profile |
| `path?` | `string` | the folder or file |
| `at` | `DateTime` | when it was recorded |

## `mail:Deposit`

A draft frozen for the drafts folder of its mailbox. Content: the message as it will lie there
(`message/rfc822`, with `Bcc` and `X-I3cm-Deposit-Id`). Part of its mail, at most one per mail;
written only by the module.

| Attribute | Type | Meaning |
|---|---|---|
| `mail` | `Ref<Mail, "deposit", "0..1">` | |
| `depositStatus` | `Enum<"preview" \| "confirmed" \| "queued" \| "deposited" \| "failed">` | |
| `fingerprint` | `string` | `sha256:` over the message length, `:`, the message and `target` |
| `target` | `string` | canonical JSON of where the message goes |
| `access` | `Enum` as at the mailbox | |
| `depositId`, `messageId` | `string` | |
| `previewAt?`, `confirmedAt?`, `queuedAt?`, `depositedAt?` (indexed) | `DateTime` | |
| `confirmedBy?` | `string` | the account that confirmed |
| `depositAttempts?`, `uid?`, `uidValidity?` | `Int` | |
| `retryAfter?`, `pendingSince?` | `DateTime` | |
| `depositError?` | `string` | `{class, code}` as JSON; server texts are never stored |
| `folder?`, `letterheadName?` | `string` | |
| `way?` | `string`, indexed | the way module that deposits it (`mail-imap-proposal` for a mailbox reached over IMAP or DavMail); set by `depositPreview` from `access`; not part of the fingerprint |

A queued deposit lies in the work room of its way (`mail-work/imap-proposal`) as well.

## `mail:Letterhead` and `mail:LetterheadFile`

| Type | Attributes |
|---|---|
| `mail:Letterhead` | `name` (indexed), `html` (the frame of the HTML part, with `{{ content }}`), `txt?` (the frame of the text part, with `{{ content }}`), `description?` |
| `mail:LetterheadFile` | content (an image, stylesheet or font; no SVG), `letterhead` (`@partOf @inheritsRights`, other end `files`), `name` (the name the frame uses, such as `logo.png`) |

## `mail:Report`

An empty marker type of the work rooms (one optional attribute `note`); nobody creates objects of
it. A drone or worker holds `create` on it in its work room, and the operations that record its
reports ask for that right at the work room the object reported on lies in while it waits
(`may(<work room>, "create@mail:Report")`). Other accounts that may write the object (a drafter) do not hold it.

## `mail:OwnMailbox`

An empty marker type (one optional attribute `note`); nobody creates objects of it (`checkModuleOnly`
refuses it). The profile `mailboxUser` holds `create` on it at the module room `mail`, and
`createOwnMailbox` asks for that right there.

## `mail:SendRight`

An empty marker type (one optional attribute `note`); nobody creates objects of it (`checkModuleOnly`
refuses it). The profile `sender` holds `create` on it at the module room `mail`; assigned at the
room of a mailbox, it acts there only. `send` and `cancelSend` ask for `create@mail:SendRight` at
the room of the mailbox (for a mailbox of a mailbox connection, there or in `mail-private`);
`sendRendered` without a campaign asks at the room of the mailbox only. Else `mail.not_sender`. A drafter who may write a draft does not hold it.

## `mail:CutRecord`

A part type of `mail:Mail` (`@requires(Mail)`): the cutting drone's work on an uncut mail. Attached
when the mail is stored uncut, detached by the drone's last report; written only by the module
(`checkModuleOnly`). The cutting drone holds `write` on it only to lock the mail, and no write on the
mail.

| Attribute | Type | Meaning |
|---|---|---|
| `cutRound` | `Int` | the round, from 1; a restart or `retryCut` counts it up |
| `cutGroups?` | `Int` | groups reported in this round |
| `cutKey?` | `string` | the idempotency key of the last group |
| `cutTotals?` | `string` | the totals of group 1 as JSON (`{parts, nested, groups}`) |
| `cutTries?` | `Int`, indexed | failed tries (`failCut`) |
| `cutRetryAfter?` | `DateTime`, indexed | when the drone may try again |
| `cutError?` | `string` | the last error |
| `cutStatus?` | `Enum<"failed">`, indexed | `failed` after the last try or a final failure |
| `cutRestarts?` | `Int` | restarts without a finished cut |
| `cutReceivedGiven?` | `boolean` | whether the importer gave `receivedAt`; `false`: the mail holds the time of its import until the cut replaces it by the date read. Missing (records of earlier versions): given when the mail has `receivedAt` |

## `mail:Recheck`

The one-time re-check of a mail stored from a stripped copy (the original without the bodies of its
large parts, which earlier importers sent with the large parts uploaded separately): the cutting
drone reads the real original once and reports whether it gives what was stored. A frozen mail
takes no new part, so the re-check is an object of its own beside the mail (`@noFreeze`, no
`@requires`): it points to the mail through `mail` (the link is held by the re-check, so the
frozen mail is not written) and lies in the mail's rooms (for a mail of a mailbox connection in
`mail-private` and the mailbox's room). `import` makes one for each mail it reads from a stripped
copy; `prepareStock` (phase `recheck`) for the mails earlier versions stored that way. Written only
by the module (`checkModuleOnly`); the cutting drone holds `write` on it only to lock it.

| Attribute | Type | Meaning |
|---|---|---|
| `mail?` | `Ref<Mail, "recheck", "0..1">` | the mail re-checked; at most one re-check per mail |
| `status` | `Enum<"open" \| "matches" \| "differs" \| "failed">`, indexed | `open` until the drone's report; `failed` after the last try |
| `checkedAt?` | `DateTime` | when the drone's report was taken |
| `replacement?` | `Ref<Mail, "replacementFor", "0..1">` | on `differs`: the new mail stored from the same original |
| `tries?` | `Int`, indexed | failed tries (`failRecheck`) |
| `retryAfter?` | `DateTime`, indexed | when the drone may try again |
| `error?` | `string` | the last error |
| `lastKey?` | `string` | the idempotency key of the last report |

## `mail:Campaign`

The state of the mails of one mailing sent from one mailbox. It lies in the room of the mailbox and
is never frozen (`@noFreeze`). The mailing is named by its id only, so the campaign never holds the
mailing and needs no mailing module. Written only by the module (`checkModuleOnly`).

| Attribute | Type | Meaning |
|---|---|---|
| `mailing` | `string`, indexed | id of the mailing |
| `queueMailbox` | `string`, indexed | id of the mailbox |
| `slot` | `string`, unique, indexed | `<mailing>\|<mailbox>`: one campaign per mailing and mailbox |
| `paused?` | `boolean` | its waiting mails stay out of the send window, its mails in the window take no place, `readyToSend` offers none of them and `sendJob` refuses them (`mail.campaign_paused`) |
| `cancelled?` | `boolean` | set by `cancelCampaign`; `sendRendered` queues nothing more into it; it stays so |

Other end: `mails` (the open mails of the campaign, through their `campaignRef`).

`sendRendered` creates it with the first mails of a mailing from a mailbox, `pauseCampaign`
(when there is none yet) and `cancelCampaign` as well. `slot` is unique per tenant, and every write
that creates one looks for it first; of two orders that create one at the same moment the kernel's
unique index refuses the second when it writes it (`value.not_unique`, reported as
`mail.campaign_busy`), and it finds the first when called again. `sendRendered` and `deleteCampaign` are serialised per
mailbox through its `queueSeq`. `deleteCampaign` deletes it once no open (neither frozen nor cancelled) mail of it is left, after releasing its cancelled mails from the send window.

A mail stored again on a difference points to the old mail through `replaces?: Ref<Mail,
"replacedBy", "0..1">` (held by the new mail; only the module links it, `checkMail`). The old mail
stays as it is.

## `mail:SendOrder`

The order to send a mail (`@requires(Mail)`), attached while the mail waits for the sending drone
and detached when it ends (sent, failed for good, or taken back). A processing type: `@retries(5)`
(the kernel counts failed attempts, lets the order wait between them, and after the fifth attaches
`mail:SendOrderFailure`, failure context `mail:send`), `@noFreeze`. While it hangs, the mail is
fixed (`checkMail`) and never frozen. Attached by `send` and `sendRendered`, or by a sender with
`resendIfUnclear` at most (`placeSendOrder` fills it in); written and detached only by the module
(and by the kernel when an administrator discards its failure in the failure list; the module
and `reader` read `mail:SendOrderFailure`).

| Attribute | Type | Meaning |
|---|---|---|
| `since?` | `DateTime`, indexed | when it was placed |
| `bulk?` | `boolean` | a mail of a mailing: it waits behind the single mails of its mailbox |
| `lane?` | `string`, indexed | the id of the mailbox it is sent from |
| `started?` | `Struct<{attempt: Int; at: DateTime}>` | the drone began that attempt (`beginAttempt`); every report takes it off |
| `resendIfUnclear?` | `boolean` | an unclear attempt is sent again without asking |
| `unclearAt?` | `DateTime`, indexed | the last attempt was unclear: it waits for a person (`resolveUnclear`) |

## `mail:SendLog`

What happened to the sending of a mail (`@requires(Mail)`): attached with its first order, kept
when the order ends, frozen with the mail. Written only by the module.

| Attribute | Type | Meaning |
|---|---|---|
| `placedBy?`, `placedAt?` | `string`, `DateTime` | who placed the last order, and when |
| `outcome?` | `Enum<"sent" \| "failed" \| "withdrawn" \| "unclear">`, indexed | the end of the last order (`unclear` while it waits for a person); empty while an order runs |
| `outcomeAt?` | `DateTime` | when |
| `confirmedBy?` | `string` | who counted an unclear attempt as sent |
| `lastAttempt?` | `Int` | the number of the last attempt, over all orders of the mail |
| `begun?` | `Struct<{attempt: Int; at: DateTime}>` | the attempt the drone last noted as begun (`beginAttempt`); later than `lastAttempt` while unreported |
| `rejected?` | `string[]` | the recipients the server refused at the last attempt that took the mail |
| `entries?` | list of `Struct<{attempt, at, result, serverAnswer?, errorId?, message?, sentCopy?, rejected?}>` | one per report; `result` `sent`, `retry`, `failed`, `unclear` or `resent`; `rejected` the refused recipients, comma-separated |

## Filters

Named filters (`@mail:<name>`) for events, locks and the work rooms. Filters marked "work room" put
their objects into a work room on entering and take them out on leaving (filter hooks
`placeWork`):

| Filter | Type | Selects |
|---|---|---|
| `needsSend` | `mail:SendOrder` | orders neither failed (`failedAt` of `mail:SendOrderFailure`) nor unclear (`unclearAt`) |
| `readyToSend` | `mail:SendOrder` | the send window: `needsSend` with its campaign (`campaignRef`) neither paused nor cancelled, the first 10 per `lane` (the mailbox), ordered by `bulk`, then `since` (`first`; no events: poll it; the drone needs read on `mail:Campaign`, which `mail-smtp:dispatcher` gives) |
| `sendUnclear` | `mail:SendOrder` | orders whose last attempt was unclear (`resolveUnclear`) |
| `sendFailing` | `mail:SendOrder` | orders whose kernel failure hangs |
| `sendWork` | `mail:SendOrder` | every placed order (`lane` set); work room `mail-work/smtp` |
| `sendFailed` | `mail:Mail` | the send log says `failed` and the mail carries no order |
| `sent` | `mail:Mail` | the send log says `sent`, or `sendStatus = 'sent'` (earlier versions) |
| `queuedStock` | `mail:Mail` | queued by an earlier version and in the send window (or queued before the window existed) |
| `reportable` | `mail:Mail` | `queuedStock`, or cancelled while in the window; work room `mail-work/smtp` |
| `readyToSendStock` | `mail:Mail` | `queuedStock`, no `retryAfter` ahead, campaign neither paused nor cancelled (poll) |
| `needsArchivePdf` | `mail:ArchiveTask` | `status = 'open'`; work room `mail-work/archive` |
| `readyToArchive` | `mail:ArchiveTask` | `needsArchivePdf` and no `retryAfter` ahead (poll) |
| `needsTnef` | `mail:MailAttachment` | TNEF by media type or as `winmail.dat`; not done; fewer than 3 tries; depth below 2 |
| `tnefOpen` | `mail:MailAttachment` | `needsTnef` at a received mail (put into `mail-work/tnef` by `import`, `prepareStock` and `freezeStock` while the mail waits) |
| `waitingForTnef` | `mail:Mail` | `waitsFor = 'tnef'` |
| `readyForTnef` | `mail:MailAttachment` | `tnefOpen` and no `tnefRetryAfter` ahead (poll) |
| `needsDeposit` | `mail:Deposit` | `depositStatus = 'queued'`; work room of its `way` |
| `readyToDeposit` | `mail:Deposit` | `needsDeposit` and no `retryAfter` ahead (poll) |
| `reachedOverImap` | `mail:Mailbox` | mailboxes the depositing drone reaches (`access` empty, `imap-password`, `imap-oauth` or `davmail`); work room `mail-work/imap-proposal` |
| `withoutRoom` | `mail:Mailbox` | mailboxes without a room of their own (`room` empty); the module's own paging in `prepareStock` |
| `roomToGive` | `mail:Mailbox` | mailboxes without a room and without a connection; `setup` asks whether one is left |
| `withoutChannel` | `mail:Mailbox` | mailboxes not yet channels of `dms` (`kind.empty()`, an attribute of the host type); phase `channel` of `prepareStock` |
| `channelToAdopt` | `mail:Mailbox` | `withoutChannel` with a room; `setup` reports them (`pendingChannels`) |
| `inMailbox` | `mail:Mail` | mails linked to a mailbox; the module's own paging in `prepareStock` |
| `localFolder` | `mail:Mail` | open received mails under a localized or prefixed drafts or trash folder, in the spellings it names (lower case, capitalized, upper case; prefix `INBOX`, `Inbox` or `inbox`); the module's own paging in `prepareStock` (phase `folders`). `freezeStock` leaves such mails open in any spelling |
| `needsCut` | `mail:CutRecord` | uncut mails the drone still tries: not failed, fewer than 3 tries |
| `readyToCut` | `mail:CutRecord` | `needsCut` and no `cutRetryAfter` ahead (poll); the drone locks by it |
| `waitingForCut` | `mail:CutRecord` | all uncut mails, failed ones too |
| `needsRecheck` | `mail:Recheck` | open re-checks with fewer than 3 failed tries |
| `readyToRecheck` | `mail:Recheck` | `needsRecheck` and no `retryAfter` ahead (poll); the drone locks by it |
| `recheckDiffers` | `mail:Recheck` | re-checks whose original gave something else (each with its `replacement`) |
| `recheckStock` | `mail:Mail` | top mails with an original over 16 MiB that are cut, not sent and no replacement: the mails earlier versions may have stored from a stripped copy (an importer used one only for such an original); the module's own paging in `prepareStock` (phase `recheck`), which skips those with a re-check |
| `stockToFreeze` | `mail:Mail` | top mails with content and key, not frozen, not waiting, not uncut, received or sent; the module's own paging in `freezeStock` |

The lists of a delivery way (its deposits, mailboxes without a drafts folder) belong to its way
module.

## Views

All four views list mails that are not nested in another mail.

| View | Groups |
|---|---|
| `mailbox` | day of receipt |
| `recipients` | recipient (a mail appears under each recipient) |
| `withAttachments` | day of receipt, only mails with attachments |
| `folders` | folder, then day of receipt |

A mail node shows `sender`, `from`, `subject`, `received`, `folder`, `attachmentCount` and
`waitsFor` (`tnef` while the mail waits for the TNEF worker); the state of a cut is not shown
there (a path at `mail:Mail` cannot name attributes of the part type `mail:CutRecord`), the
filter `waitingForCut` over `mail:CutRecord` shows it; the files
`mail.eml` (the original), `mail.md` (shows `md`, else the plain text; writing it writes `md`),
`body.html`, `body.txt`; the folders `attachments` (a file copied in becomes an attachment) and
`embedded`; the folder `archiveCopies` with the archive PDFs stored beside the mail; and the sub
node `archive` with an archive PDF stored by an earlier version. A file copied into `attachments`
becomes an attachment only at a mail that is not frozen; at a frozen mail the kernel refuses
(`object.frozen`). An attachment shows its file, `text.md` and a tab `concerns`, which at a frozen
mail shows what was set before it froze.

## Planned

Not built yet: spam handling through the kernel's hidden state; showing in the views whether a mail
is frozen (needs the kernel to resolve `_frozen` in view paths); a tab "Linked with" at the mail
for objects of other modules that point to it. See
[architecture.md](../architecture.md#planned).
