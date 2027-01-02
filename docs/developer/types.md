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
| `depositWithPassword?` | `boolean` | from 0.23.0: drafts are deposited in the mailbox with its IMAP password (`access` `imap-password` or none) only when `true`; off when missing. Written by `mailboxAdmin` (the only profile that writes mailboxes) or `createMailbox`; turning it off ends the queued deposits (hook `endDeposits`) |
| `fetch?` | `boolean` | from 0.24.0: whether a fetching drone that reads the filter `fetching` fetches the mailbox; fetched when missing or `true`, only `false` holds it back. No effect on mailboxes of a mailbox connection or with `access` `client`, which the filter leaves out anyway. Written by `mailboxAdmin` or `createMailbox`. `import` does not refuse a mailbox with `false`: mails of a fetch under way still arrive |
| `draftsFolder?` | `string` | drafts folder to use instead of the server's `\Drafts` folder |
| `draftsFolderName?`, `draftsUidValidity?: Int`, `draftsResolvedAt?: DateTime` | | the drafts folder as the depositing drone found it; clear `draftsFolderName` to let it look again |
| `connection?` | `string`, unique, indexed | id of a mailbox connection; set only by `createConnectionMailbox` |
| `sendRate?` | `Int` | mails per minute the sending drone sends, 1 to 600, default 30 |
| `sendWindow?` | `Int` | how many queued mails the drone sees at once, 1 to 1000, default 10 |
| `bounceWait?` | `Int` | days a sent mail waits for bounces before it freezes, 1 to 365, default 30 (`mail.bad_bounce_wait` otherwise); read when the mail is reported sent |
| `readers?` | `Ref<base:Carrier>[]` (other end `readableMailboxes`), weak, `@seat("mailbox", ["informed", "handler", "responsible", "owner"])` | the accounts and groups seated at the mailbox's room, on any of its four seats: derived by the kernel at every change of seating (from 0.22), written by nobody else (`attribute.derived`); weak: it keeps no account or group from being deleted. Empty at a mailbox of a mailbox connection |
| `room?` | `Ref<base:Room, "roomMailbox", "0..1">` | the room of the mailbox, of the room kind `mail:mailbox`; set by the module |
| `queueSeq?` | `Int` | counted up by `sendRendered` in every order that queues mails into the mailbox, so that calls into one mailbox are serialised; written only by the module (`checkMailboxRoom`, `mail.module_only`) |

The sender address of a mailbox is `sendFrom`, else `smtpAccount`, else `account`; it must be an
address.

A mailbox is an inbound channel of `dms`: `@requires(dms:Channel)`, one object carrying both. The
module creates the channel part with the mailbox (`name` the same, `kind` `mailbox`, `state`
`active`) and lets `dms` adopt it (`dms:adoptChannel`: `channelRoom` the mailbox's room,
`ingestTypes` `mail:Mail` and `mail:MailAttachment`, `ingestRooms` the mailbox's room, or for a
mailbox of a mailbox connection only `mail-private`, where its mails are created). `channelReaders` stays empty (a `Ref[]`, 0..n):
the mailbox's own `readers` and `room` are kept apart from the channel's ends. At a mailbox, the
names `name` and `description` read the mailbox's own (they hide the channel's; `typecat` warns
`name.shadows_host`); the other channel attributes (`kind`, `state`, ...) can be named at the
mailbox directly. Mailboxes of earlier versions carry no channel until `prepareStock` (phase
`channel`) adopts them.

### Room kind `mail:mailbox`

The room of every mailbox is of the room kind `mailbox` (`roomKinds` in `module.ts`; kernel
features `room-kinds` and `seats`): it serves `mail:Mailbox` over `room`, and is a folder that
shows only mails (`folder: {types: ["mail:Mail"]}`). New rooms get the kind when they are created
(with `base:Folder` in the same create); rooms of earlier versions get it from the lifecycle hook
`setup`. Its seats name roles (from 0.22.2; 0.22.0-alpha.1 and 0.22.1 named them `reader`, `drafter` and
`sender`); the rights behind them are those of the profiles:

| Seat | Title | Profiles | `single` | `fill` |
|---|---|---|---|---|
| `informed` | Informed / Informierte | `seatReader` | no | `grant` |
| `handler` | Handlers / Bearbeiter | `seatDrafter` (includes `seatReader`) | no | `grant` |
| `responsible` | Responsible / Verantwortliche | `seatSender` (includes `seatDrafter`) | no | `grant` |
| `owner` | Owner / Inhaber | `seatOwner` (includes `seatReader`) | yes | `grant` |

The seat profiles carry no room: they give the rights of `reader`, `drafter`, `sender` and
`importer` at the room and below. `seatDrafter` keeps the block of `drafter` on moving mails placed
for sending, sent, failed or received (until the kernel runs hooks on place and remove), and
`seatSender` includes it. `owner` is seated by `createOwnMailbox` (as the carrier `owner`), the
other seats by whoever may grant memberships at the room and holds the seat's rights there.
`readers` of the mailbox is derived from all four seats.

## `mail:Mail` extends `dms:Document`

mail never sets `container`, inherited from `dms:Document`. A nested mail is already a part of
its mail, and an object has at most one whole (kernel 0.13.0-beta.6): file a mail into a `dms`
archive by a reference (such as `concerns`) or a clone, not `container`.

An e-mail. Content: the original message (`message/rfc822`). It lies in the room of its mailbox
(and in a work room while a drone or worker has work on it). Nothing is declared unique per room,
since work rooms hold mails of several mailboxes: `import` refuses a second mail with the same
`contentHash` in the mailbox's room (`mail.duplicate`), but two imports of the same mail at the
same moment are not caught. `sendRendered` queues a `campaignSlot` once per mailbox; its calls into
one mailbox are serialised through the mailbox's `queueSeq`. Attachments and nested mails are parts
of their mail and lie where it lies.

Mails freeze last. The schedule `freezeReady` (filter `readyToFreeze`) freezes a received mail
(one carrying `mail:Imported`) once no work and no failure hangs at it or its parts
(`mail:CutRecord`, `mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder`, failures of other
modules too), and a sent mail once its send log is closed (the wait for bounces, `bounceWait` of
its mailbox, is over, or every envelope recipient bounced) and its archive PDF is made or not
wanted. Until then a received or sent mail, and every mail of a campaign, is protected: only the
module changes its header data, content, message texts, attachments, nested mails, links and
`archive` (`checkMail`, `checkAttachment`, `mail.module_only`); its folder, its flags and the
attachable types of other modules stay free (at its attachments too: there only
`mail:MailAttachment` and `dms:Document` are the module's, `contentHash` aside). The carrier of the mailing module (`create` on the
marker `mail:CampaignWrite` at the mail) still changes an unsent campaign mail, and anyone who may
delete it may delete it. Never frozen: drafts and mails whose sending failed; received mails
freeze in every folder (`Trash` and `Drafts` too), and no mail freezes without the archive PDF it
wants (it gets its `mail:ArchiveOrder` instead). Mails frozen by earlier versions stay frozen; at a frozen mail
the kernel refuses writes (`object.frozen`).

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
| `folderUse?` | `Enum<"inbox" \| "sent" \| "drafts" \| "trash" \| "junk" \| "archives" \| "all" \| "templates" \| "outbox">`, indexed | from 0.27.0: the special-use marker of the folder as the server (RFC 6154) or the mail program names it, from the importer (`import`; `addSource` fills it in when missing); a fact, not a direction; free like `folder` |
| `direction?` | `Enum<"in" \| "out">`, indexed | from 0.27.0: received (`in`) or sent or written here (`out`); module only (`checkMail`; a writer's create may carry only `out` by `module`, what `draft` gives); see [interfaces.md](interfaces.md#the-direction-of-a-mail) |
| `directionBy?` | `Enum<"importer" \| "module" \| "heuristic">` | from 0.27.0: where `direction` came from; module only |
| `flags?` | `string[]` | from the importer |
| `mailbox?` | `Ref<Mailbox, "mails">` | |
| `carrier?` | `@partOf Ref<Mail, "embedded">` | for a nested mail: the mail it is nested in |
| `sendStatus?` | `Enum<"draft" \| "queued" \| "sent" \| "failed" \| "cancelled">`, indexed | missing at received mails; `draft` at drafts, also while they carry an order; removed when sent. `queued`, `sent`, `failed`, `cancelled`: written by earlier versions (the order and the send log tell the state since 0.16) |
| `queuedAt?` | `DateTime` | module only |
| `retryAfter?` | `DateTime` | after a `retry` report; module only |
| `sendAttempts?` | `Int` | reports of the drone so far |
| `sendError?`, `smtpResponse?` | `string` | last error; the server's answer |
| `waitsFor?` | `Enum<"tnef">`, indexed | written by earlier versions (a mail waiting for the TNEF worker); `upgradeStock` and `convertStock` clear it and attach `mail:TnefOrder` instead |
| `archive?` | `boolean` | whether an archive PDF is made before the mail freezes; missing counts as `true`, but as `false` at a mail stored finished (`prerendered`) or of a mailing (`campaign`); `false` at mails of `sendRendered`, from `import` with `archive: false`, and when an administrator discards the failure of its archive order; module only while the mail is protected |
| `sentCopy?` | `boolean` | whether the sending drone puts a copy into the IMAP sent folder (with the mailbox's `appendSent`); missing counts as `true`, but as `false` at a mail stored finished (`prerendered`) or of a mailing (`campaign`), as for `archive`; `false` at mails of `sendRendered`; set by `compose` with `original`; module only |
| `forwarded?` | `string[]` | at a draft from `forward`: ids of objects sent along as files |
| `letterhead?` | `Ref<Letterhead, "mails">` | kept for the stock: a letterhead of an earlier version, only at a draft; removed once the mail is sent |
| `letterheadSeries?` | `Ref<tpl:Template, "letterheadMails", "0..n">` | the letterhead series, only at a draft (`checkLetterheadSeries`); removed once the mail is sent |
| `letterheadEdition?` | `Ref<AnyObject, "framedMails", "0..n">` | the edition (`tpl:Edition`) the message was built in; written only by the module (`send`); `tpl` exports no edition type, so the reference names any object |
| `letterheadName?` | `string` | name of the letterhead the message was built in |
| `campaign?` | `string`, indexed | id of the mailing (an id, not a reference); module only |
| `campaignRef?` | `Ref<Campaign, "mails">` | the campaign of the mailing from the mail's mailbox; linked by `sendRendered`, ended when the mail freezes; only the module links and unlinks it (`checkMail`). Missing at mails queued before 0.16 |
| `campaignKey?` | `string`, indexed | key of the `sendRendered` item; module only |
| `campaignSlot?` | `string`, indexed | `<campaign>\|<key>`; queued once per mailbox; module only |
| `prerendered?` | `boolean` | stored finished: the module never builds it (`sendRendered`, `compose` with `original`); protected like a mail of a campaign until sent; archive PDF and sent copy are decided by `archive` and `sentCopy` alone; module only |
| `inWindow?` | `boolean` | a mail queued by an earlier version is in the send window; module only |
| `queueMailbox?` | `string`, indexed | the mailbox a queued mail waits in; module only |

Other ends: `attachments` (`mail:MailAttachment`), `embedded` (nested mails), `archivePdf` (an
archive PDF of an earlier version), `archiveCopies` (archive PDFs, `source`), `archiveTask` (earlier
versions), `sources`, `deposit`, `deliveryEvents` (`mail:DeliveryEvent`).

The attributes `archivePdfAt`, `archiveTries`, `archiveError` and `archiveRetryAfter` of earlier
versions are dropped: the kernel counts the archive work now (`mail:ArchiveOrder`).

## `mail:MailAttachment` extends `dms:Document`

An attachment or inline part: content with its file name, texts, `concerns`. Part of its mail
(`@partOf @inheritsRights`): deleted with it, read and written with the rights on the mail.

An object has at most one whole (kernel 0.13.0-beta.6): an attachment, or a mail nested in another, is already part of its mail, and mail never sets the `container` it inherits from `dms:Document`. To file a mail or attachment into a `dms` archive, use a reference (such as `concerns`) or a clone, not `container`.

| Attribute | Type | Meaning |
|---|---|---|
| `mail` | `Ref<Mail, "attachments">` | |
| `contentId?` | `string`, indexed | `Content-ID` of the part |
| `inline` | `boolean` | an image of the HTML body |
| `fromTnef?` | `Ref<MailAttachment, "tnefParts">` | for a part unpacked from a TNEF attachment |
| `tnefDepth?` | `Int` | 1 or 2; depth 2 is not unpacked again |
| `tnefStatus?` | `Enum<"ok" \| "partial" \| "skipped">` | at a TNEF attachment |
| `tnefAt?`, `tnefFromSha256?`, `tnefNote?` | | when it was unpacked, from which original, the worker's note |
| `tnefTries?`, `tnefError?`, `tnefRetryAfter?` | | try counting of earlier versions; cleared by `upgradeStock` (the kernel counts the attempts of `mail:TnefOrder`) |

## `mail:ArchivePdf`

The archive copy of a mail as one PDF/A file (content `application/pdf`). Not a `dms:Document`. A
new one points to its mail through `source`, lies in the room of the mail and takes no rights from
it; the module freezes it with its PDF. One stored by an earlier version is a part of its mail
(`mail`, `@partOf @inheritsRights`) and froze with it. Exactly one of the two is set (hook
`checkArchivePdf`, `mail.bad_archive_ref`). A processing type: `@retries(3)`, failure context
`archive`.

An open one (`state` `open`, no PDF yet) is the archive work for a mail frozen before its PDF was
made (`needsArchiveStock`): `archiveJob` on a frozen mail without any archive PDF makes it, and
`upgradeStock` makes it from an archive task of an earlier version. `storeArchivePdf` gives it its
PDF, sets `done` and freezes it.

| Attribute | Type | Meaning |
|---|---|---|
| `source?` | `Ref<Mail, "archiveCopies">` | the mail it was made from |
| `mail?` | `Ref<Mail, "archivePdf", "0..1">` | earlier versions only |
| `state?` | `Enum<"open" \| "done">`, indexed | `open` while the PDF is still to make; missing at PDFs made with their content |
| `tool?`, `toolVersion?`, `pdfA?` | `string` | as the worker reports them (`pdfA`: level, for example `2b`) |
| `pages?` | `Int` | |
| `fromSha256?` | `string` | hash of the original it was made from |
| `warnings?` | `string[]` | what could not be shown |

## `mail:ArchiveTask` (earlier versions)

The archive PDF still to make for a mail, as earlier versions recorded it. No longer created:
`upgradeStock` and `convertStock` turn each task into an open `mail:ArchivePdf` (frozen mail) or a
`mail:ArchiveOrder` (open mail) and delete it. Written only by the module (`checkModuleOnly`).
Attributes: `source?` (`Ref<Mail, "archiveTask", "0..1">`), `status` (`open` or `failed`),
`tries?`, `error?`, `retryAfter?`.

## `mail:Imported`

Where a received mail was first found (`@requires(Mail)`), attached when it is imported or cut;
open mails of earlier versions get it from `upgradeStock` (`importedVia` `stock`), frozen ones
never. It freezes with the mail. Written only by the module (`checkModuleOnly`).

| Attribute | Type | Meaning |
|---|---|---|
| `importedVia?` | `string` | the `origin` of `import` (from 0.27.0 free text, the importer's name and version, or `import`, `imap`, `client`), `stock` (a mail of an earlier version) or `recheck`; nothing depends on it |
| `importedAccount?` | `string` | the mailbox account |
| `importedPath?` | `string` | the folder or file name |
| `importedAt?` | `DateTime`, indexed | when |
| `incomplete?` | `boolean`, indexed | an administrator discarded the failure of the inbox work on the mail; it freezes as it is |
| `incompleteReason?` | `string` | `cut`, `tnef` or `recheck` |

## The orders of the inbox and the archive

Processing types: the kernel counts failed attempts (`@retries(3)`), lets an order wait between
them and, after the last, attaches its failure (`<Type>Failure`), which administrators resolve in
the failure list. The drone or worker locks an order by `write` on its type and reports failures
to the kernel (`fail`), not to the module. All are `@noFreeze` (a mail carrying one is not ready to
freeze), each has `since?: DateTime` (indexed, when it was attached), and all are written only by
the module.

| Type | At | Failure context | Attached | Detached |
|---|---|---|---|---|
| `mail:TnefOrder` | a TNEF attachment of a received mail | `inbox` | at import or cut, and for TNEF parts unpacked from one | `addTnefParts` `ok` or `skipped` |
| `mail:ArchiveOrder` | an open mail | `archive` | when a received mail is complete (imported, cut, unpacked, re-checked) and when a mail is reported sent, unless `archive` is `false` | `storeArchivePdf`, `attachArchivePdf` |
| `mail:RecheckOrder` | an open mail stored from a stripped copy | `inbox` | at import, by `prepareStock` | `recheckMail` |

Every report on a `mail:RecheckOrder` ends it; a repeated report finds no order
(`mail.not_waiting`).
`mail:CutRecord` is a processing type the same way (`@retries(3)`, failure context `inbox`).

When an administrator discards a failure, the kernel detaches the order; the hook
`onOrderDetached` then marks the mail `incomplete` (inbox orders) and attaches its archive order,
or, for an archive order, sets `archive` of the mail to `false`. The mail then freezes as it is.

## `mail:DeliveryEvent`

A bounce or complaint for a sent mail that came after the mail froze (before, it is an entry of
the send log). Frozen when it is made; it points to the mail (the frozen mail is not written) and
lies in the room of the mail. Written only by the module (`recordDeliveryEvent`).

| Attribute | Type | Meaning |
|---|---|---|
| `mail?` | `Ref<Mail, "deliveryEvents">` | |
| `kind` | `Enum<"bounce" \| "complaint">`, indexed | |
| `at` | `DateTime` | |
| `recipient?`, `source?`, `report?`, `reportMessageId?`, `reportedBy?` | `string` | the recipient, where it came from (`dsn` or the reporting module), the object reporting it, the `Message-ID` of the report it came from, the reporting account. With `source` `dsn` there is no `report` (the imported report is the mail of the import's open order, which the event's transaction may not name); `reportMessageId` is the trace to it instead (a report without its own `Message-ID` leaves no trace) |

## `mail:Source`

A further origin of a mail, recorded by `addSource`; written only by the module. In the room of the
mail; it does not change the mail, so it is added to frozen mails too.

| Attribute | Type | Meaning |
|---|---|---|
| `mail?` | `Ref<Mail, "sources">` | the mail |
| `origin` | `string`, indexed | how the mail arrived or left, as the first importer at this place named it: from 0.27.0 free text (its name and version), or `imap`, `import`, `send`, `deposit`, `client` (until 0.26.1 an `Enum` of those; the column is text either way, so the kernel takes the change); nothing depends on it, a source is told apart by `account` and `path` |
| `account` | `string`, indexed | the mailbox account or import profile |
| `path?` | `string` | the folder or file |
| `at` | `DateTime` | when it was recorded |
| `direction?` | `Enum<"in" \| "out">` | from 0.27.0: the direction the importer gave at this place |
| `directionConflict?` | `boolean` | from 0.27.0: that direction contradicts the one the mail keeps (given by an importer before, or known to the module); the mail keeps its value, the source is the finding |

## `mail:Deposit`

A draft frozen for the drafts folder of its mailbox. Content: the message as it will lie there
(`message/rfc822`, with `Bcc` and `X-I3cm-Deposit-Id`). Part of its mail, at most one per mail;
written only by the module.

| Attribute | Type | Meaning |
|---|---|---|
| `mail` | `Ref<Mail, "deposit", "0..1">` | |
| `depositStatus` | `Enum<"preview" \| "confirmed" \| "queued" \| "deposited" \| "failed" \| "unclear">` | `unclear`: an append was begun and the drone cannot tell whether the draft lies in the folder; the deposit ends and a person decides (a late `deposited` still settles it) |
| `fingerprint` | `string` | `sha256:` over the message length, `:`, the message and `target` |
| `target` | `string` | canonical JSON of where the message goes |
| `access` | `Enum` as at the mailbox | |
| `depositId`, `messageId` | `string` | |
| `previewAt?`, `confirmedAt?`, `queuedAt?`, `depositedAt?` (indexed) | `DateTime` | |
| `confirmedBy?` | `string` | the account that confirmed |
| `depositAttempts?`, `uid?`, `uidValidity?` | `Int` | |
| `retryAfter?`, `pendingSince?` | `DateTime` | |
| `begun?` | `Struct<{ at: DateTime }>` | the drone's note that it begins to append (`beginDeposit`); `failed` and a `retry` with `written: false` take it off when they echo its time (only the holder that wrote it); attempts running out with it set end the deposit `unclear` |
| `depositError?` | `string` | `{class, code}` as JSON; server texts are never stored |
| `folder?`, `letterheadName?` | `string` | |
| `way?` | `string`, indexed | the way module that deposits it (`mail-imap-proposal` for a mailbox reached over IMAP or DavMail); set by `depositPreview` from `access`; not part of the fingerprint |

A queued deposit lies in the work room of its way (`mail-work/imap-proposal`) as well.

## `mail:LetterheadSeries`, `mail:Letterhead` and `mail:LetterheadFile`

`mail:LetterheadSeries` (`@requires(tpl:Template)`) marks a template series of `tpl` as a
letterhead; it has no attributes. Nobody but the module takes it off; deleting a series that
carries it needs `delete@tpl:Template` (`checkLetterheadSeries`). `mail:Letterhead` and `mail:LetterheadFile` are kept for
the stock of earlier versions.

| Type | Attributes |
|---|---|
| `mail:LetterheadSeries` | none |
| `mail:Letterhead` | `name` (indexed), `html` (the frame of the HTML part, with `{{ content }}`), `txt?` (the frame of the text part, with `{{ content }}`), `description?`, `convertedTo?` (indexed; the id of the series `prepareStock` brought it over to, written only by the module) |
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

## `mail:CampaignWrite`

An empty marker type (one optional attribute `note`); nobody creates objects of it (`checkModuleOnly`
refuses it). Whoever holds `create` on it at the room of a mail of a campaign (the mailing
module's carrier) may still change that mail before it is sent (`checkMail`, `checkAttachment`).

## `mail:DeliveryReport`

An empty marker type (one optional attribute `note`); nobody creates objects of it (`checkModuleOnly`
refuses it). Whoever holds `create` on it at a sent mail (profile `deliveryReporter`, which a
reporting drone or module includes) may report its bounces and complaints (`recordDeliveryEvent`).

## `mail:SendRight`

An empty marker type (one optional attribute `note`); nobody creates objects of it (`checkModuleOnly`
refuses it). The profile `sender` holds `create` on it at the module room `mail`; assigned at the
room of a mailbox, it acts there only. `send` and `cancelSend` ask for `create@mail:SendRight` at
the room of the mailbox (for a mailbox of a mailbox connection, there or in `mail-private`);
`sendRendered` without a campaign asks at the room of the mailbox only. Else `mail.not_sender`. A drafter who may write a draft does not hold it.

## `mail:CutRecord`

A part type of `mail:Mail` (`@requires(Mail)`): the cutting drone's work on an uncut mail. Attached
when the mail is stored uncut, detached by the drone's last report; written only by the module
(`checkModuleOnly`). A processing type (`@retries(3)`, failure context `inbox`): the drone reports
failed attempts to the kernel (`fail`). The cutting drone holds `write` on it only to lock the
mail, and no write on the mail.

| Attribute | Type | Meaning |
|---|---|---|
| `cutRound` | `Int` | the round, from 1; a restart or `retryCut` counts it up |
| `cutGroups?` | `Int` | groups reported in this round |
| `cutKey?` | `string` | the idempotency key of the last group |
| `cutTotals?` | `string` | the totals of group 1 as JSON (`{parts, nested, groups}`) |
| `cutTries?`, `cutRetryAfter?`, `cutError?` | | try counting of earlier versions; no longer written |
| `cutStatus?` | `Enum<"failed">`, indexed | a cut that failed under an earlier version; it waits for `retryCut` |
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
copy of a frozen mail; open mails get `mail:RecheckOrder` instead. `recheckJob` on a frozen mail
without one makes it, `prepareStock` (phase `recheck`) does so for the frozen mails earlier
versions stored that way. A processing type (`@retries(3)`, failure context `inbox`). Written only
by the module (`checkModuleOnly`); the cutting drone holds `write` on it only to lock it.

| Attribute | Type | Meaning |
|---|---|---|
| `mail?` | `Ref<Mail, "recheck", "0..1">` | the mail re-checked; at most one re-check per mail |
| `status` | `Enum<"open" \| "matches" \| "differs" \| "failed">`, indexed | `open` until the drone's report; `failed` written by earlier versions |
| `checkedAt?` | `DateTime` | when the drone's report was taken |
| `replacement?` | `Ref<Mail, "replacementFor", "0..1">` | on `differs`: the new mail stored from the same original |
| `tries?`, `retryAfter?`, `error?` | | try counting of earlier versions; no longer written |
| `lastKey?` | `string` | the idempotency key of the last report |

## `mail:CursorKey`

The key of the tenant that `prepareStock`, `freezeStock` and `upgradeStock` seal their cursors with
(see *Cursors of the stock runs* in [ops](ops.md#rooms)). The lifecycle hook `setup` makes it in
the module room `mail`, in the hook's own order, after asking first whether it can (the module room
known, the carrier allowed to create the key there, the random source working): when it cannot,
the activation or upgrade goes on, and the first sealed cursor makes it, as on a kernel that has
not run the hook yet. Only the module writes it (`checkModuleOnly`), and it is never frozen (`@noFreeze`). It cannot be
turned or deleted: a cursor sealed with it would no longer open (a run then starts again). The
tenant administrator, who reads every room, reads it too and could open the cursors, which name
only objects that administrator reads anyway. A backup, an export or a clone of the tenant takes
it along, so a clone opens the cursors of the original.

From 0.22.1 it also keeps where the schedule `freezeReady` goes on: `freezeAfter?: string`, the id
of the last mail a run looked at (none: the next run begins at the start). Only the module's
carrier writes it (it holds `write` on the type in the module room for that); a position the
kernel no longer takes sends the run back to the start, and after a deleted or frozen mail the
run goes on behind it.

| Attribute | Type | Meaning |
|---|---|---|
| `key` | `string` | 32 random bytes, hex |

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
| `startedAt?` | `DateTime` (indexed) | `started.at` as a plain value for filters (a Struct attribute is no filter path), written and taken off with `started` |
| `resendIfUnclear?` | `boolean` | an unclear attempt is sent again without asking, once per order |
| `resentAt?` | `DateTime` | when this order sent again after an unclear attempt; a second unclear attempt waits for a person |
| `unclearAt?` | `DateTime`, indexed | the last attempt was unclear: it waits for a person (`resolveUnclear`) |

## `mail:SendLog`

What happened to the sending of a mail (`@requires(Mail)`): attached with its first order, kept
when the order ends, frozen with the mail. Written only by the module. A sent mail waits for
bounces until `bounceUntil`; then (or once every envelope recipient bounced) the log is closed and
the mail is ready to freeze.

| Attribute | Type | Meaning |
|---|---|---|
| `placedBy?`, `placedAt?` | `string`, `DateTime` | who placed the last order, and when |
| `outcome?` | `Enum<"sent" \| "failed" \| "withdrawn" \| "unclear">`, indexed | the end of the last order (`unclear` while it waits for a person); empty while an order runs |
| `outcomeAt?` | `DateTime` | when |
| `confirmedBy?` | `string` | who counted an unclear attempt as sent |
| `lastAttempt?` | `Int` | the number of the last attempt, over all orders of the mail |
| `begun?` | `Struct<{attempt: Int; at: DateTime}>` | the attempt the drone last noted as begun (`beginAttempt`); later than `lastAttempt` while unreported |
| `rejected?` | `string[]` | the recipients the server refused at the last attempt that took the mail |
| `entries?` | list of `Struct<{attempt, at, result, serverAnswer?, errorId?, message?, sentCopy?, rejected?, repeats?}>` | one per report; `result` `sent`, `retry`, `failed`, `unclear`, `resent` or `not_sent` (an attempt that ended before the mail was handed over; its number used up, no kernel failure; a further one replaces a `not_sent` entry before it and counts `repeats`); `rejected` the refused recipients, comma-separated |
| `bounceUntil?` | `DateTime`, indexed | set when the mail is reported sent: now plus `bounceWait` of its mailbox |
| `bouncedAll?` | `boolean`, indexed | every envelope recipient bounced: the log closes before `bounceUntil` |
| `lastBounceAt?` | `DateTime`, indexed | the last bounce recorded while the mail is open |
| `events?` | list of `Struct<{kind, at, recipient?, source?, report?, reportedBy?}>` | the newest 200 bounces and complaints reported while the mail is open (`recordDeliveryEvent`); after the freeze they are `mail:DeliveryEvent` objects |
| `bounces?`, `complaints?` | `Int` | how many were reported while the mail was open (all, also those `events` no longer keeps) |
| `bouncedRecipients?` | `string[]` | the envelope recipients that bounced, lower case |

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
| `needsArchivePdf` | `mail:ArchiveOrder` | placed orders without a hanging failure (events) |
| `readyToArchive` | `mail:ArchiveOrder` | placed orders; the worker locks by it (the kernel leaves out failed and waiting ones) |
| `needsArchiveStock` | `mail:ArchivePdf` | open archive PDFs of frozen mails (`state = 'open'`) without a failure; the worker locks at the PDF |
| `needsTnef` | `mail:TnefOrder` | placed orders without a hanging failure (events) |
| `readyToTnef` | `mail:TnefOrder` | placed orders; the worker locks by it |
| `tnefStock` | `mail:Mail` | open mails an earlier version let wait for the TNEF worker (`waitsFor = 'tnef'`); for `upgradeStock` |
| `importedStock` | `mail:Mail` | open received top mails of earlier versions without `mail:Imported`; for `upgradeStock` only (mails of this version never match). The exact list, slow on a large tenant (see `importedCandidate`) |
| `importedCandidate` | `mail:Mail` | `importedStock` without its conditions over `mail:SendLog` and `mail:Imported` (`outcome`, `importedAt`); `upgradeStock` pages through it and checks the rest per mail (from 0.22.1) |
| `imported` | `mail:Mail` | received mails (`mail:Imported`, or frozen by an earlier version without sending state) |
| `created` | `mail:Mail` | all others but the sent ones (drafts, mails placed for sending or whose sending failed) |
| `bounced` | `mail:Mail` | a bounce in the send log (`lastBounceAt`) or a `mail:DeliveryEvent` of kind `bounce` |
| `readyToFreeze` | `mail:Mail` | top mails with their original, not frozen, nothing holding them open (`_freezable`), in any folder, and received, or sent with a closed send log (`bounceUntil` passed or missing, or every recipient bounced; or sent by an earlier version); what `freezeReady` and `freezeStock` freeze. The exact list, slow on a large tenant (see `freezeCandidate`) |
| `freezeCandidate` | `mail:Mail` | `readyToFreeze` without `_freezable` and without its conditions over the attached types `mail:Imported` and `mail:SendLog` (`importedAt`, `outcome`, `bounceUntil`, `bouncedAll`); `freezeReady` and `freezeStock` page through it and check the rest per mail (the attributes, and the work types and open failures on the mail itself for `_freezable`), passing over the others; a mail held open by anything else (a part or a type of another module, or a failure the module cannot read) is passed over when the kernel refuses its freeze (`object.no_freeze`) (from 0.22.1) |
| `needsDeposit` | `mail:Deposit` | `depositStatus = 'queued'`; work room of its `way` |
| `readyToDeposit` | `mail:Deposit` | `needsDeposit` and no `retryAfter` ahead (poll) |
| `reachedOverImap` | `mail:Mailbox` | mailboxes the depositing drone may deposit in (`access` `davmail`, or empty or `imap-password` with `depositWithPassword = true`; from 0.23.0 not `imap-oauth`); work room `mail-work/imap-proposal` |
| `fetching` | `mail:Mailbox` | from 0.24.0: the mailboxes a fetching drone fetches, once it reads this filter: `fetch` not `false`, no `connection`, `access` not `client` |
| `notDepositable` | `mail:Mailbox` | mailboxes not of a connection the drone may not deposit in (`imap-oauth`, or an IMAP password without the switch); phase `deniedMailboxes` of `prepareStock` |
| `withoutRoom` | `mail:Mailbox` | mailboxes without a room of their own (`room` empty); the module's own paging in `prepareStock` |
| `roomWithoutKind` | `mail:Mailbox` | mailboxes whose room has no room kind yet; the phase `roomKinds` of the lifecycle hook `setup` |
| `leftMailboxRoom` | `base:Room` | rooms of the kind `mail:mailbox` no live mailbox points to (the rooms of deleted mailboxes `dropMailboxRoom` left standing); the phase `leftRooms` of `prepareStock` |
| `roomToGive` | `mail:Mailbox` | mailboxes without a room and without a connection; `setup` asks whether one is left |
| `withoutChannel` | `mail:Mailbox` | mailboxes not yet channels of `dms` (`kind.empty()`, an attribute of the host type), connection mailboxes adopted with more than one ingest room by earlier versions (`connection.exists() and ingestRooms.count() > 1`), and channels whose move to another room is not through yet (`formerRooms.exists()`, dms 0.7.0-alpha.6 and later); phase `channel` of `prepareStock` |
| `channelToAdopt` | `mail:Mailbox` | mailboxes not yet channels, with a room; `setup` reports them (`pendingChannels`) |
| `inMailbox` | `mail:Mail` | mails linked to a mailbox; the module's own paging in `prepareStock` |
| `localFolder` | `mail:Mail` | open received mails without `folderUse` (from 0.27.0: a mail whose importer named the folder's use keeps its real folder name) under a localized or prefixed drafts or trash folder, in the spellings it names (lower case, capitalized, upper case; prefix `INBOX`, `Inbox` or `inbox`); the module's own paging in `prepareStock` (phase `folders`). `freezeStock` leaves such mails open in any spelling |
| `needsCut` | `mail:CutRecord` | uncut mails without a hanging failure, not failed under an earlier version |
| `readyToCut` | `mail:CutRecord` | uncut mails not failed under an earlier version; the drone locks by it |
| `waitingForCut` | `mail:CutRecord` | all uncut mails, failed ones too |
| `needsRecheck` | `mail:RecheckOrder` | open mails to re-check without a hanging failure |
| `readyToRecheck` | `mail:RecheckOrder` | placed re-check orders; the drone locks by it |
| `needsRecheckStock` | `mail:Recheck` | open re-checks of frozen mails without a failure; the drone locks at the re-check |
| `recheckDiffers` | `mail:Recheck` | re-checks whose original gave something else (each with its `replacement`) |
| `recheckStock` | `mail:Mail` | top mails with an original over 16 MiB that are cut, not sent and no replacement: the mails earlier versions may have stored from a stripped copy (an importer used one only for such an original); the exact list of the phase `recheck` of `prepareStock`, which skips those with a re-check |
| `recheckCandidate` | `mail:Mail` | `recheckStock` without `cutRound` (an attribute of the attached `mail:CutRecord`); the phase `recheck` paged through it from 0.22.1 to 0.23 |
| `recheckScan` | `mail:Mail` | from 0.24.0: every top mail (`carrier.empty()`); the phase `recheck` of `prepareStock` pages through it (200 per page, up to 25 pages per call while no candidate turns up and the time budget lasts) and takes as candidates the mails whose original the page names over 16 MiB, not sent, no replacement; the uncut ones and those with a re-check are passed over. `_content.size` lies on no index: on a stock of a million mails a page of `recheckCandidate` read the whole table and ran out of time |

**Attributes of attached types in a filter.** The kernel tests an attribute of another type part of
a mail (an attached type such as `mail:SendLog`, `mail:Imported` or `mail:CutRecord`, or a host
type) with a subquery of its own for every mail it looks at, guarded by the reader's rights. On a
tenant with a hundred thousand mails a filter that names such an attribute and matches few mails
reads all of them that way and takes minutes. `_freezable` costs a recursive query over the parts
of every mail it looks at, more than such a subquery. The module's own runs over all mails therefore page
through filters over the mail's own data (`freezeCandidate`, `importedCandidate`,
`recheckScan`) and check the rest per mail from the page the kernel answers. The lists for
people and other modules (`imported`, `created`, `sent`, `sendFailed`, `bounced`, `readyToFreeze`,
`importedStock`, `recheckStock`) keep their meaning; on a large tenant they are slow when they
match few mails (`readyToFreeze` the slowest, through `_freezable`).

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
`waitsFor` (set only at mails of earlier versions not yet upgraded); the state of a cut is not shown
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
