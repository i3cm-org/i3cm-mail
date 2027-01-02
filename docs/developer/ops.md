# Operations

Every operation is called as `POST /v1/modules/mail/ops/<op>` with a JSON body and runs in the
caller's identity: everything it reads or writes is checked against the caller's rights, and
what the caller cannot read does not exist for it. Operations marked **as system** write some
steps as the module's carrier `system` (profile `keeper`), always after their own check of the
caller. Hooks are operations too, all declared `hookOnly`: the kernel runs them only as hooks and
refuses a request or a call from module code with `module.hook_only` (400). They are described in
[hooks.md](hooks.md).

All orders of one request share one kernel transaction. The kernel keeps one set of local names
(`ref`) for the whole request, across every module and hook; the module scopes the local names of
each order it writes with a suffix of its own, so two calls of an operation in one request (for
example `compose` from another module's operation) never meet. A refused order or call aborts the
whole request, also when the module goes on after it: operations over many items ask the kernel
first (`may`) and pass over an item that would be refused, instead of trying and counting a
refusal.

`?` marks an optional parameter. Ids are object ids. Upload handles (`upl_…`) are completed uploads
of the caller (`POST /v1/uploads`); a handle used as content is used up. Wherever an operation
takes `upload` (the original of `import`, the PDF of `storeArchivePdf`, the parts of `addTnefParts`,
the attachments of `draft`), it also takes `ticket`, the name kernels from 0.12 give an upload's
pickup ticket; when an object gives both, `upload` counts. One read of content or of an upload is at
most 16 MiB.

Reports of drones and workers on an order (`beginAttempt`, `recordAttempt`, `storeArchivePdf`,
`addTnefParts`, `cutMail`, `failCut`, `recheckMail`) are taken from a caller who may write the
order's type at the object (`write@mail:SendOrder`, `write@mail:ArchiveOrder` or
`write@mail:ArchivePdf`, `write@mail:TnefOrder`, `write@mail:CutRecord`, `write@mail:RecheckOrder`
or `write@mail:Recheck`), the right the program's profile gives it to lock the order; a repeated
report finds no order (`mail.not_waiting`). Failed attempts go to the kernel (`fail` on the order),
which counts them, lets the order wait and, after the last, attaches its failure for the failure
list; the module takes no failure reports of its own. Reports on objects that lie in a work room
(`sent` for mails queued by earlier versions, `deposited`, `draftsFolderFound`) are taken only for
an object that lies in the program's work room (`mail.not_waiting` otherwise) and from a caller who
may create the marker type `mail:Report` in that work room, which only the program's profile
allows. The right is asked at the work room (`may(<work room>, "create@mail:Report")`): the kernel
answers a create at a room as an order creating there would, also for a drone assigned without a
room, which cannot read the room object. A drafter who may write the object does not hold the
marker.

## Mailboxes

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `createMailbox` (as system) | `name`, `server`, `account`, `credentialRef?`, `description?`, `readers?` (ids, at most 200), `parent?` (room id: `mail` or a room below it; default `mail`), `smtpServer?`, `smtpSecurity?`, `smtpAccount?`, `smtpCredentialRef?`, `sendFrom?`, `appendSent?`, `depositWithPassword?` (boolean, from 0.23.0; off when missing: drafts are deposited with the mailbox's IMAP password only when it is `true`), `fetch?` (boolean, from 0.24.0; fetched when missing: only `false` holds the fetching drone back, filter `fetching`), `sendRate?` (1–600, else `mail.bad_send_rate`), `sendWindow?` (1–1000, else `mail.bad_send_window`) | may create a `mail:Mailbox` with its `dms:Channel` part in `parent` (profile `mailboxAdmin`; asked with `may(parent, "create@mail:Mailbox+dms:Channel")`, since a mailbox requires a channel and the kernel answers `false` for the type alone; else `rights.denied`; from 0.25.1 `room.protected` to a caller who reads `parent` when it, or a room above it, is protected against writing), the module then creates as `system`; a mailbox with the same `server` and `account` that the caller reads is refused; a `parent` outside `mail` is `mail.bad_parent` | `{mailbox, room, seated, readers}`: a room of the kind `mail:mailbox` named like the mailbox below `parent` (created with `base:Folder`), the mailbox (with its `dms:Channel` part: `name`, `kind` `mailbox`, `state` `active`) in it and pointing to it, adopted by `dms` (`dms:adoptChannel`, ingest room: its room); then each of `readers` that is a group (no seat group) or the account of a person or a drone (no other agent account: the record of an agent a person invited may be hidden from the caller, and a refused seat would abort the call; from 0.23.0 no deactivated account either, which kernel 0.13.0-beta.6 refuses to seat; told by `deactivated` in the caller's view of the account, so a caller who reads the account but not that attribute may still have the whole call refused with `seat.holder_invalid`) is seated on the seat `informed` of the room in one order of the caller, when the caller may grant memberships there and read the new mailbox (`may(room, "create@base:GroupMembership")`, which the kernel answers with the grant right on memberships, and `may(mailbox, "read@mail:Mailbox")`); `seated` names them; `readers` is `{seat: "informed", kind: "mail:mailbox", room, notSeated, hint}`, `notSeated` the others, stored nowhere. The kernel checks the limits of granting on `seatReader` and may refuse the whole call (`grant.beyond_own`) |
| `linkMailboxRoom` (as system) | `id` (a mailbox created before module 0.7), `next?` (the `next` of the previous answer, sealed) | write on the mailbox (else `mail.not_mailbox_admin`; from 0.24.0 `room.protected` for a write-protected mailbox the caller reads, whose write `may` refuses on kernel 0.13.0-beta.7; from 0.25.1 also for a mailbox that is not write-protected because it lies in an unprotected work room as well, when a room it lies in (the work rooms left out) or the room it points to is protected and the caller's right lies only inside it; asked only after `may` said no) and read on the room it lies in (else `mail.room_unreadable`; profile `mailboxAdmin` reads the rooms in `mail`) | `{mailbox, room, rehomed, mails?, more?, next?}`: the mailbox points to the room it lies in; an earlier link is ended; `rehomed` is true when `dms:adoptChannel` moved the channel's own room (`channelRoom`) to that room in this call. A channel moved to another room has its documents taken out of the old room by `dms` (0.7.0-alpha.6 and later), a page per call: `adoptChannel` is called again with the `next` it answers, passed unchanged, up to 10 times while half of a time budget of about 4 s is left, and the documents it names in `align` are aligned (`dms:alignRooms`) while the budget lasts; `more: true` when the move needs further calls (call `linkMailboxRoom` again: it goes on with a channel whose `formerRooms` are not empty), with `alignLeft` (ids) for documents the budget left unaligned. What a call leaves of a move, `alignLeft` included, is finished by `dms:upgradeStock` (steps `movedDocuments` and `movedChannels`) or by `dms:alignRooms` with those ids: a `more: true` with only `alignLeft` left does not go on when `linkMailboxRoom` is called again. Only `linkMailboxRoom` and the phase `channel` of `prepareStock` go on with a move; creating mailboxes and `setup` make sure of the room and the ingest lists, which begins a move (one page) when the channel's room differs. **The mails follow** (dms 0.7.0-alpha.22 and later): `dms` moves only documents linked to the channel, and mails and attachments never are. When the mailbox is linked to another room, the rooms its channel lay in (`channelRoom`, `formerRooms`) go into the mailbox's `movedFrom` (written only by the module, `mail.module_only` otherwise), in the order of the link. Once the channel's move is through (no `more` of `adoptChannel`), the module reads the mailbox's mails page by page at its end `mails` (`ends`, 200 positions per page; the kernel leaves out ids the carrier cannot read after it took the page, so only an empty page ends the reading; a pass that goes on looks for the last mail it handled near its position, and begins again at the start when it is not found there, so mails unlinked meanwhile make it pass over none). A mail that lies by a placement of its own in a room of `movedFrom` (for a mailbox without `movedFrom`, moved by an earlier version: a room the carrier made that no mailbox points to now; never the mailbox's room, `mail`, `mail-private`, a work room or a room that is gone or the carrier cannot read; at most 64 rooms per move, the rest in the next pass, `reason` `rooms_left_for_next_pass`) is placed in the mailbox's room and removed from those rooms in one order of the carrier, with what `followMailbox` would change, and its attachments, nested mails, archive PDF and deposit (at every level; ends the kernel lists only in part, `referencesTruncated`, are read page by page) lose their own placements there; what points to the mail without being its part (`mail:Source`, `mail:DeliveryEvent`, `mail:Recheck`, an archive PDF by `source`) and lies in such a room is placed in the mailbox's room and removed from that room. Outside `mail` the carrier places and removes only the module's mail types (the rule at the root room): a mail carrying another type is not moved (`mails.left`, `reason` `type_outside_module_room`), nor is a follower's placement there; a mail the carrier may not remove (asked first) stays, `reason` `not_removable`; such a mail is passed over and the pass goes on. Then `dms:alignRooms {id, from, room}` is called as the carrier for the mail, then for each attachment and nested mail (the walk of `dms` does not follow the module's own references), each chain with `next` unchanged until no `more`, `from` in groups of 16 rooms; `followers.skipped` of every answer is collected. While `movedFrom` is set, a mail already in place is aligned again from those rooms (`mails.aligned`), so a pass begun without `next` finds what a lost state left. Budget: a further mail only while half of about 4 s is left, a further call of a chain only while the budget lasts. A large mail (more than 250 parts and images of `dms` at the mail, its attachments and nested mails together, or such an end the kernel lists only in part) is moved only as the first work of a call (not in a call that called `adoptChannel`), and that call ends after its order; its alignment begins with the next call, and after a large mail's chain is taken up the call takes no further mail. `mails`: `{moved, aligned?, left?, leftOthers?, skipped?, skippedCount?, skippedOthers?}` (ids only of objects the caller reads, the others counted). With work left: `more: true` and `next`, a sealed state: call `linkMailboxRoom {id, next}` until no `more`; an answer with `more` always has a `next` (while the channel still moves, the `next` given comes back unchanged); a `next` not handed out for this mailbox is `mail.bad_params`; without `next` the pass starts again. A pass through to the end empties `movedFrom`, unless a mail stayed behind in any of its calls. Known limit: `import` searches duplicates in the mailbox's room only, not in the rooms of `movedFrom`. To align by hand what a lost state left after `movedFrom` was emptied: as an administrator of `dms`, `dms:alignRooms {id, from: [<old room>], room: <mailbox room>}` for the mail and for each of its attachments, following `next` until no `more`. For one mailbox; `prepareStock` does this for all mailboxes without a room, and its phase `rooms` for the mails of every mailbox |
| `createConnectionMailbox` (as system) | `connection` (id of a mailbox connection) | the caller reads the connection and may create a `mail:Mailbox` with its `dms:Channel` part in the connection's room (`may(<connection>, "create@mail:Mailbox+dms:Channel")`, rights the connection's module gives its caller: create on both types; from `postzugang` 0.14.1 the account that module acts as calls it), else `rights.denied`; a connection the caller cannot read at all is `mail.connection_unavailable`; the connection is connected and has an address | `{mailbox, room, created: true}`: in one order, the mailbox in `mail-private`, its room below the room of the connection's own placement (`placements` with `origin` `own`, not a room it lies in by a placement rule such as a person's task folder; with no room of its own or more than one, `mail.connection_unplaced`), the mailbox placed there; nobody is made a reader. `{mailbox, room, created: false}` for the existing one, which gets its room now if it has none (the order expects the mailbox's version, so of two calls at the same moment one fails with `version.changed` and finds the room when called again); `{mailbox, room, created: false, adopted: true, stockPending: true, hint}` when a mailbox of the same address, whose connection the caller no longer reads, was taken over: it gets a new room below the new connection's room and leaves its old room, in the same order as the change of `connection`. Its mails stay in the old room until `prepareStock` moves them: `stockPending` says so, and someone who may write the mailbox (the tenant administrator) calls `prepareStock` with `after` `"rooms:"` until `next` no longer starts with `rooms:` |
| `createOwnMailbox` (as system and owner; only a person starts it) | `account` (an address), `name?` (default `account`), `description?` | `create@mail:OwnMailbox` at the module room `mail` (profile `mailboxUser`), else `rights.denied` | `{mailbox, room, created: true, seated: ["owner"]}`: as carrier `system` the mailbox (`server` and `access` `client`, no credentials) and its room (kind `mail:mailbox`) below `mail-private`, the mailbox in that room only (private: no profile of a person names `mail-private`, so a drafter or sender of `mail` does not read it; drones and workers reach it through their rights at `mail-private`); then as carrier `owner` the caller is seated on the seat `owner` of that room (profile `seatOwner`: read and import). The caller's own mailbox is found through `seats-of`: the room where the caller itself (not through a group) holds `owner`, of the kind `mail:mailbox`, whose mailbox has `server` `client`; for one with the same `account`, `created: false`, `seated: []`, and nothing changes. A reader of someone else's own mailbox does not find it as theirs. Before creating, the carrier looks for a mailbox with `server` `client` and the same `account` whose room lies below `mail-private` (a shared mailbox below `mail` does not count), that the caller reads (`may(mailbox, "read@mail:Mailbox")`) and whose room has nobody on the seat `owner` (`seat-holders`; a room without seats counts as well): an own mailbox of an earlier version not seated yet; then the call is refused with `mail.own_mailbox_unseated` and creates nothing. The caller then imports into it with `import {mailbox}` |

## Import

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `import` (as system into a mailbox) | `mailbox` or `room` (one of them); `upload` (the handle of the original, any size the kernel takes; `base64`, at most 16 MiB, only for code in a module and for tests); `filename?` (default `mail.eml`), `receivedAt?` (RFC 3339), `folder?`, `flags?` (strings, at most 500), `messageId?` (a search aid for an uncut mail until it is cut; then the header's value counts), `origin?` (from 0.27.0 free text of 1 to 200 printable characters, the importer's name and version, recommended `<program> <version> / <tool> <version>`; the words `import`, `imap`, `client` of earlier versions stay valid; default `import`; anything else is `mail.bad_origin`; before 0.27.0 any other value was taken as `import`), `folderUse?` (from 0.27.0: `inbox`, `sent`, `drafts`, `trash`, `junk`, `archives`, `all`, `templates`, `outbox`, else `mail.bad_folder_use`), `direction?` (from 0.27.0: `in` or `out`, only when the importer knows it for certain, else `mail.bad_direction`; without it the module guesses, see [interfaces.md](interfaces.md#the-direction-of-a-mail)), `archive?` (boolean; `false`: no archive PDF), `archivePdf?` (`{ticket, sha256}`: an archive PDF made elsewhere) | with `mailbox`: into a channel, `dms:mayIngest` answers `ok` for the caller (no read right needed); into a mailbox not adopted yet, the caller reads the mailbox and may create `mail:Mail` and `mail:MailAttachment` in its room (asked at the room, not beside the mailbox, which would include its work room; profile `importer` or `fetcher`; for a mailbox of a mailbox connection, at its room or at `mail-private`, the rooms its mails go to); refused, `mail.not_importer` for a caller who reads the mailbox, `mail.not_a_mailbox` for any other; then a `paused` channel is `dms.channel_paused`, a `retired` one `dms.channel_retired`; the module then searches duplicates and writes as `system`. With `room`: create on `mail:Mail`, `mail:MailAttachment` and `dms:Document` in that room, in the caller's identity; on every import, with `mailbox` or `room` and in every folder (`Trash` and `Drafts` included), the module's carrier must be allowed to freeze the new mail (`mail.cannot_freeze` otherwise, nothing is stored) | `{mail, attachments, embedded, duplicateOf, frozen: false, waiting, warnings, recheck?, archivePdf?, dsn?}`; an uncut mail adds `cut: "pending"` (`waiting: "cut"`). A delivery status notification (top-level `multipart/report`, `report-type=delivery-status` or `global-delivery-status`, RFC 3464/6533) imported into a mailbox (not with `room`, and not one stored uncut for the cutting drone) is matched by the `Message-ID` in the header section of the returned message (its `message/rfc822` or `text/rfc822-headers` part) to a mail the module sent (`outcome` or `sendStatus` `sent`, paged until found, at most 200; the first one found, as the module gives each mail its own `Message-ID`) from the same mailbox object; each recipient with `Action: failed` whose `Original-Recipient` (as written or xtext decoded) or `Final-Recipient` (as written) is an envelope recipient of that mail is a bounce, recorded as `recordDeliveryEvent` records one (`source: "dsn"`, without `report`: the imported report is the mail of the import's open order, which the kernel does not let a transaction beside that order name, `tx.written_in_order`; instead `reportMessageId`, the report's own `Message-ID`, which names no object (a report without one leaves no trace); the answer's `mail` is the report; `at` its `Arrival-Date` when between the mail's `sentAt` and now, else now), all in one transaction of its own as the carrier (open mail: its send log; frozen: a `mail:DeliveryEvent` each); a recipient already bounced, from any source (`bouncedRecipients`, a bounce event, a bounce `mail:DeliveryEvent` of the mail), is not recorded again (`already`); recipients beyond the reader's 100 count in `skipped`; `version.changed` and `object.frozen` are read again and what to record is worked out anew from that view, once; the kernel busy, the report's 2 s spent or another refusal counts the bounces in `skipped` (`firstFailure` `{mail, error, params?}`) and never fails the import; `delayed`, `delivered`, `relayed` and other addresses are no bounce. The answer adds `dsn: {matched: 1, recorded, already, skipped, firstFailure}` only when the caller may read the matched mail; without a match (or without that right) there is no `dsn`; a report not looked at (the import took more than 4 s, or the mail not among the first 200 sent mails with that id) answers `matched: 0`, its failed recipients in `skipped` and `firstFailure` `{mail: null, error: "mail.dsn_time" | "mail.dsn_search_limit"}`. Of a report at most 64 KiB of header section and 256 KiB of body are read, of the returned message its header section only; any other message is passed over on its header section. The report stays an ordinary imported mail |

- After storing, `import` settles the mail as the carrier in the same operation. Any error, the
  kernel's 10 s limit included, aborts the whole import: nothing partial remains. The bounces of a
  delivery status notification are the exception: they are written after the import in a
  transaction of their own (see `dsn` above), attempted only within 2 s after an import that
  took at most 4 s (a write that waits for a lock waits at most until the deadline of the module
  call, kernel 0.13.0-beta.6, then `module.timeout` refuses that transaction alone), and stay recorded even if the import's order
  fails later; on a host without transactions they are written in the open order, where a
  refusal aborts the import. The mail stays
  open (`frozen: false`) and gets `mail:Imported` (`importedVia` the `origin`, the mailbox account,
  the folder or file name, the time). Its TNEF attachments get `mail:TnefOrder` (`waiting: "tnef"`),
  a mail from a stripped copy `mail:RecheckOrder` (`waiting: "recheck"`, `recheck` the mail's id).
  Every folder is handled alike (`Trash`, `Drafts` and `Junk` included): a mail with nothing
  pending gets its `mail:ArchiveOrder` in the same order (`waiting: "archive"`), unless `archive` is `false`
  (`waiting: null`). The schedule `freezeReady` freezes it once its work is done.
- `archive` must be a boolean (`mail.bad_params`); `false` is kept at the mail. `archivePdf` brings
  the mail's archive PDF (an importer of a mail archive): it is created beside the mail in the same
  order (`source` the mail, tool `import`) and frozen, the answer names it in `archivePdf` (also
  for a mail stored uncut), and the mail gets no archive order. `ticket` is the upload of the PDF, `sha256` its hash.
- An importer hands in the original and the mailbox, nothing else. An original the module cannot
  read or cut itself (over 16 MiB, or more parts or deeper nesting than the limits below) is stored
  **uncut**: the upload becomes its content as it is, header data stay empty, and it carries the
  part `mail:CutRecord` (the work for the drone; no work room); the answer has `cut: "pending"` and `waiting: "cut"`. The cutting drone cuts it later
  ([interfaces.md](interfaces.md)); until then views show it as being cut and it is not ready to
  freeze. A mail with the same original in the same room is `mail.duplicate`; one in another room
  is linked as `duplicateOf`. Into a mailbox the originals are looked for as the carrier, but an
  original the caller does not read is neither named nor linked: the first one it reads is, else
  the answer's `duplicateOf` is `null` and no link is written.
- `base64` over 16 MiB is `mail.too_large` (only an upload can be stored uncut).
- Transition: `stripped` (a copy with the large bodies left empty) and `parts`
  (`[{part, upload, size, sha256}]`) are still taken from importers that cut mails over 16 MiB
  themselves. They are not part of the contract for importers and will be removed. Such a mail
  gets its `mail:RecheckOrder` in the same operation (the answer names the mail in `recheck`): the cutting
  drone checks it once against its original (`recheckJob`, `recheckMail`, see
  [interfaces.md](interfaces.md)).
- The time of receipt is `receivedAt`, else the topmost `Received` field that carries a date (the
  newest hop), else `Date`. A message without any of them is taken with the time of its import
  (warning `mail.no_date`); for a mail stored uncut the warning comes with the `cutMail` answer of
  the group that reports the header, when the drone reads neither `receivedAt` nor `sentAt`.
- Limits of the module's own reading: 100 objects and 20 nested mails per import, fewer than 400
  MIME parts. Beyond them, or when the message cannot be read at all, the mail is stored uncut (as
  above), not refused; a `base64` original first gets an upload of its own. Nesting depth 3 is no
  such limit: a mail nested deeper is kept as an attachment (`message/rfc822`) of the mail that
  contains it, with the warning `mail.depth_exceeded`, and the mail is cut as usual.
- Duplicates: the same key in the same room is `mail.duplicate` (`params.existing` names only the
  id of the stored mail). Into a mailbox the mail in the target room is looked for as the carrier,
  so a caller that reads no mails finds it too. An original in another room (`duplicateOf`) is
  named and linked only when the caller reads it (a mail stored uncut looks for it as the
  carrier, a cut one among the mails the caller reads), so no id of another mail leaks: a
  fetcher, which reads no mails, gets no `duplicateOf`. The same holds for stage 2 at the end of
  the cut (`cutMail`): an original in another room the cutting drone does not read is neither
  linked nor named (the mail keeps the key, which finds it again). From 0.23.0 a twin in the
  same room is linked all the same, as the carrier, and named only when the drone reads it: the
  mail cannot hold the key beside it, so without the link it kept no record of the twin. The
  filter goes by the caller alone: whether the link is made depends on what the importer or the
  cutting drone reads, not on what later readers read, so a reader who reads both mails may find
  a duplicate without `duplicateOf` (it still has the key, `contentHash`, and the search by key
  finds the original); the kernel shows a link only to those who read its target.
- Imports into one mailbox are **not** serialised: two imports of the same mail at the same moment
  can both be stored (the key is not declared unique per room, because work rooms hold mails of
  several mailboxes). An importer should not fetch the same message twice in parallel.
- Into a mailbox, the attachments and nested mails are taken out of the room they were created in,
  so they lie only where their mail lies and follow it when it moves. The mails of a mailbox of a
  mailbox connection are created in `mail-private` and placed in the mailbox's room as well.
- Warnings: `mail.cid_unresolved`, `mail.html_not_rendered`, `mail.depth_exceeded`.

## Drafts and messages

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `draft` (reads as system: the room of the mailbox is read as `system`) | `mailbox`, `to?`, `cc?`, `bcc?` (plain addresses, at least one, at most 100 together), `replyTo?`, `fromName?`, `subject?`, `markdown?`, `answering?` (id of the mail answered), `attachments?` (`[{upload, filename?, mediaType}]`, at most 50) | reads the mailbox; the rights of `importer` | `{mail, attachments}`: a draft in the mailbox room, folder `Drafts` |
| `reply` (reads as system: reads the mail as `system` only to refuse an uncut mail) | `id` (a mail) | reads the mail | `{to, subject, inReplyTo, references, markdown, eml, warnings}`; writes nothing |
| `forward` (reads as system: reads the mail as `system` only to refuse an uncut mail; the room of the mailbox is read as `system`) | `id` (a mail), `to?`, `cc?`, `bcc?` (at least one), `mailbox?` (default the mail's), `subjectPrefix?` (default `Fwd: `, at most 20 characters), `additionalText?` (`{md}`, `{txt}` or `{html}`), `asAttachment?` (default false) | reads the mail and each attachment forwarded; the rights `draft` needs | `{mail, forwarded}`: a new draft |
| `compose` (reads as system: the room of the mailbox is read as `system`) | `mailbox`, `to?`, `cc?`, `bcc?` (at least one, at most 100 together), `replyTo?`, `fromName?`, `subject?`, `markdown?`, `inReplyTo?`, `references?`, `attachments?` (`[{document, filename?}]` or `[{upload, filename?, mediaType}]`, at most 50) | reads the mailbox (profile `mailboxUser` is enough) and each document | `{eml, rcpt, from, messageId, contentHash}`; stores nothing |
| `compose` with `original` (as system, serialised per mailbox with `campaign`) | `mailbox`, `original` (`{ticket, sha256}`: the uploaded finished message and the SHA-256 of its bytes), `to?`, `cc?`, `bcc?` (the envelope, at least one, at most 100 together), `campaign?` (id of a mailing), `key?` (required with `campaign`, refused without it), `archive?` and `sentCopy?` (booleans; with `campaign` both default to false, without it `archive` to true and `sentCopy` to the mailbox's `appendSent`); no parameter that builds a message (`subject`, `markdown`, `attachments`, …: `mail.bad_params`) | reads the mailbox; may create `mail:Mail` in its room (asked at the room, else `mail.not_sender`, whose `params.missing` always names `mail:Mail`, and besides it each of `dms:Document` and `mail:MailAttachment` the caller may not create there); its channel is not `retired` (`mail.mailbox_retired`); with `campaign` the mailing names the caller as `dispatcher` and points to the mailbox (`mail.campaign_not_released`), its status is not asked; the campaign is not cancelled (`mail.campaign_cancelled`) | `{mail, messageId, contentHash, attachments, embedded, dateAdded, sendStatus: "draft", state: "draft"}`, or `{mail, messageId, contentHash, existing: true, sendStatus}` for a key stored before; without a key a mail of the mailbox's room with the same Message-ID is `mail.duplicate` (`params.existing`); places nothing for sending |

- `compose` with `original` builds nothing: it stores the finished message as it is, read as
  `import` reads a message (header data, texts, attachments as `mail:MailAttachment` documents,
  nested mails), written as the carrier, and marked stored finished
  (`prerendered`: the module never builds it; `sendStatus` `draft`, `recipients` the envelope `to` + `cc` + `bcc`, `archive`
  and `sentCopy` as given or by default). It gets no folder, as it is not sent yet; the paths that
  record a mail sent (`recordAttempt`, `resolveUnclear`, a late report while a failure hung) set
  `Sent` on a mail without a folder, and placing it with `send` leaves the folder empty.
  `archive` decides whether it gets an archive PDF when it freezes, `sentCopy` whether the drone
  copies it into the IMAP sent folder (only with the mailbox's `appendSent`). The original is never altered, with one exception: without a `Date` header it gets one
  with the time of the call, in front of its header (`dateAdded: true`); `contentHash` is read
  from the bytes as stored. Checks: the SHA-256 of the upload is `original.sha256`
  (`mail.bad_params`, `params.found`); at most 16 MiB including a `Date` header mail may add
  (`mail.too_large`); a `Date` that is there must be readable (`mail.bad_params`: give a valid
  `Date` or none); a `Message-ID` is required (`mail.bad_params`: set one, a new one each time the
  original is prepared anew); `From`, `Sender`, `To`, `Cc`, `Bcc`, `Date` and `Message-ID` occur
  at most once (`mail.header_mismatch` with `{header, count}`); the first `From` address is the
  mailbox's sender address, and `To` and `Cc` name the same addresses as the parameters `to` and
  `cc` (compared as sets; every address compared without case, local part and domain, display
  names and groups resolved to their addresses); a `Bcc` header must not be in the original at
  all (Bcc recipients are given only as `bcc`). A mismatch is `mail.header_mismatch` (409) with
  `{header, expected, got}`. The caller then places the mail for sending as any other: it attaches
  `mail:SendOrder` (hook `placeSendOrder`) or calls `send`; the stored message goes out
  unchanged. With `campaign` the mail is a mail of the mailing as with `sendRendered`
  (`campaign`, `campaignKey`, `campaignSlot`, `campaignRef` to the `mail:Campaign`, created with
  the first mail). Unlike `sendRendered` it does not ask for the mailing's approval: the mailing
  module stores the mails while it prepares the mailing, and checks the approval itself when it
  attaches `mail:SendOrder`.
- `reply`: recipients are `replyTo` of the mail, else `from`; the subject gets `Re: ` once; the
  body starts with `On <date>, <sender> wrote:`; `From` is the sender address of the mail's mailbox,
  else `unknown@i3cm.invalid` with a warning (`mail.no_sender`, `mail.not_a_mailbox`,
  `mail.address_dropped`).
- `forward` quotes the mail's text under a header block; images in the quote become their
  alternative text; attachments go along as the same objects (`forwarded`), inline images stay
  out. With `asAttachment` the original goes along unchanged as `<subject>.eml`.

## Sending

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `send` (as system) | `id` (a draft, or a mail whose sending failed) | write on the mail (profile `drafter`), and create `mail:Mail` and `mail:SendRight` in the room of its mailbox (profile `sender`; for a mailbox of a mailbox connection, there or in `mail-private`; else `mail.not_sender`); the mailing module's carrier (`create@mail:CampaignWrite` at that room, or in `mail-private` for a mailbox of a mailbox connection) needs only write on `mail:Mail` for a `prerendered` mail of a campaign it reads as a mailing, whose campaign is checked instead, before the mailbox (the carrier its dispatcher, the mailing pointing to the mailbox, not cancelled; else `mail.campaign_not_released`); each object in `forwarded` is read in the caller's identity; the mailbox has `smtpServer` (`mail.no_smtp`) and its channel is not `retired` (`mail.mailbox_retired`); no deposit of the draft is queued (`mail.deposit_queued`) | `{mail, messageId, contentHash, sendStatus: "queued", state: "waiting", warnings}`: attaches `mail:SendOrder` (`since` now, `lane` the mailbox, `bulk` for a mail of a mailing, `resendIfUnclear?` as given) and `mail:SendLog` (`placedBy`, `placedAt`) in the same order; `sendStatus` stays `draft`. Refused for a mail that carries an order already or was sent (`mail.not_a_draft`) |
| `withdrawSending`, `cancelSend` (as system) | `id` (a mail with an order) | write on the mail; create `mail:SendRight` in the room of its mailbox (profile `sender`; the mailbox read as the carrier when the caller cannot see it; else, or for a mail of no mailbox, `mail.not_sender`); a mail without an order is `mail.not_queued` (before any question of rights); not while the drone began an attempt (`mail.send_started`), while its last attempt was unclear (`mail.send_unclear`: decide with `resolveUnclear`) or while the kernel's failure hangs (`mail.failure_open`: discard it in the failure list); a lock of the drone fails it with `lock.held` | `{mail, state: "withdrawn"}`: send log `withdrawn`, order detached. A mail queued by an earlier version: as before, `{mail, sendStatus: "failed"}` with `sendError` `cancelSend` |
| `resolveUnclear` (as system) | `id`, `as` (`resend`, `sent`, `withdraw`) | as `withdrawSending`; the order's last attempt was unclear (`mail.not_unclear`) | `{mail, state}`: `resend` offers it to the drone again (not for a mail of a cancelled campaign: `mail.campaign_cancelled`, decide `sent` or `withdraw`); `sent` closes the send log `sent` with `confirmedBy` and settles the mail as sent (it waits for bounces, then freezes); `withdraw` closes it `withdrawn` and detaches the order |
| `convertStock` (schedule, as the carrier only) | none | the caller is the carrier (`mail.module_only`) | `{done, passed, inbox, busy?}`: one page of 50 of the old queue no drone can hold, turned as by `upgradeStock`, and the inbox and archive work of earlier versions (`inbox`, see below), but for the open received mails without `mail:Imported`, which only `upgradeStock` handles; from 0.24.0 a write-protected mail counts in `protected` (and `passed`) without a log line, and a page of passed mails only is followed by the next one, at most 10 per run (each run begins at the head of the list: more than 500 mails passed over there hold back those behind them until the protection is lifted, and pages passed over for another reason are read on the same way); the inbox upgrade counts items it passes over for a protection in `inbox.protected` |
| `upgradeStock` (as system) | `limit?` (1 to 100, default 50), `after?`, `inboxAfter?` (the `inbox.next` of the previous answer), `flagsAfter?` (the `flags.next` of the previous answer), `directionAfter?` (from 0.27.0, the `direction.next` of the previous answer) | may write a mailbox (`mailboxAdmin`, `mail.not_mailbox_admin`); stop drones and workers of earlier versions first (a lock fails the call or the item) | `{done, passed, next, inbox, flags, direction, busy?}`: a one-time migration of the whole tenant, written as the carrier: it works on the mails of all mailboxes, also those the caller cannot read or write, and its counts cover all of them; `next` and `inbox.next` may be sealed and name nothing the caller cannot read (see *Cursors of the stock runs*). A `queued` mail of an earlier version gets an order (`since` its `queuedAt`), a `failed` one a send log `failed` (`withdrawn` after `cancelSend`), a `cancelled` one `withdrawn`; each becomes `draft` without the queue fields. An open mail stored finished (`prerendered`) gets the flags `archive` and `sentCopy` it misses as `false`, what a missing flag meant there; a flag set stays; a frozen mail with missing flags stays untouched, as it is sent and archived already (`flags: {done, passed, next}`, each mail in a transaction of its own; a mail turned is not found again; a budget spent before the first mail answers `busy: true` with `flags.next` the `flagsAfter` of the call). From 0.27.0 every mail without `direction` gets one (`direction: {done, passed, protected, frozen, next}`, paged like `flags`, each mail in a transaction of its own expecting the version read): a mail written here (it has `sendStatus`, a send log or order, is stored finished or of a campaign, and carries no `mail:Imported`) `out` by `module`, any other the module's guess over its stored `folderUse`, `folder`, `from`, `to` and `cc` (`Delivered-To` is not stored and does not count here) by `heuristic`; a frozen mail is passed over without an error and counted in `direction.frozen` (it keeps no direction), a write-protected one in `direction.protected` and `direction.passed`. Repeat with `after: next` while `next` is set, with `inboxAfter: inbox.next` while `inbox.next` is set, with `flagsAfter: flags.next` while `flags.next` is set, and with `directionAfter: direction.next` while `direction.next` is set. A queue whose cursor a call leaves out begins again from its start: with passed-over mails (protected or locked) filling more than one page in two queues, the run ends only in a call where every queue ends (at worst after as many calls as the product of their pages); it does end, and `passed` and `protected` count the passed-over mails again in each such call (the page Mail stock, which follows the cursors the same way, says so). `inboxAfter` is checked before anything is written (`mail.bad_params`), and so is every parameter: one it does not know is `mail.bad_params` naming it (`params.param`), so that a misspelt cursor (`next` for `after`) does not start every call from the beginning. In a tenant without any mailbox and without any mail (mails imported into a room without a mailbox are a stock as well: with one the call is refused as before) a caller who may create mailboxes gets at once `{done: 0, passed: 0, next: null, inbox: {…, more: false, next: null}, flags: {done: 0, passed: 0, next: null}, direction: {done: 0, passed: 0, protected: 0, frozen: 0, next: null}}` instead of `mail.not_mailbox_admin` (from 0.22.1). The phase `imported` of `inbox` pages through `importedCandidate` and passes over the candidates with a send log outcome or `mail:Imported`. When the kernel has no room for another transaction (`tx.too_many`, `server.busy`) the page of the queue ends before that mail with `busy: true` and `next` where it stopped (at the first mail: the `after` of the call, `null` when none was given); call again later with that `after`; from 0.24.0 write-protected mails count in `protected` (and `passed`), items of the inbox upgrade in `inbox.protected` |
| `sendRendered` (as system, serialised per mailbox; deprecated: use `compose` with `original`) | `mailbox`, `replyTo?`, `fromName?` (refused with control characters, `mail.bad_params`, not cleaned as in `compose`), `headers?` (`[[name, value]]`, at most 20; at most 5 more per item), `campaign?` (id of a mailing), `attachments?` (at most 50, each a document id or `{document, sha256?, mediaType?}`: a content or media type other than given is `mail.attachment_changed` and the call writes nothing), `items` (at most 50 of `{key?, to, cc?, bcc?, subject, headers?, parts: {text, html?, images?}}`) | reads the mailbox; may create `mail:Mail` in its room (asked at the room, not beside the mailbox); its channel is not `retired` (`mail.mailbox_retired`); it has `smtpServer` (`mail.no_smtp`, nothing is queued); with `campaign`, the mailing is `approved` and names the caller as `dispatcher`; without it, may create `mail:SendRight` in the room (profile `sender`, else `mail.not_sender`) | `{results}`: per item `{id, messageId}`, `{id, messageId, existing: true, sendStatus}` or `{error}` |
| `cancelCampaign` (as system) | `mailbox`, `campaign`, `limit?` (1 to 50, default 50; else `mail.bad_params`) | may create `mail:Mail` in the room of the mailbox; and is the mailing's `dispatcher`, or the mailing is `cancelled` (status read as the caller, else as the carrier) or its `mail:Campaign` is `cancelled`, and the caller may create `mail:SendRight` in that room (profile `sender`, else `mail.not_sender`); the mailing module's carrier (may create `mail:CampaignWrite` in that room) needs neither, whatever the mailing's status | `{cancelled, failing, started, unclear, more}` (`unclear`: orders whose last attempt was unclear, left for `resolveUnclear`; an order sent again after an unclear attempt is marked unclear instead of taken back); at most `limit` writes of mails per call, plus the mark of the campaign (`cancelled`, in the first call), so 51 at the default; at least one mail of the window with the waiting mails moving into its place, so up to 12 writes for a limit below 12, repeat while `more`. The orders handled per call (taken back, or marked unclear when sent again) are half of `limit` together, at least one. Only mails of the window free a place: a call that takes none fills nothing; one that has spent half of its time budget of 4 s before it fills the window cancels only waiting mails and answers `more: true`. Every call that answers `more` cancels at least one mail or handles an order |
| `pauseCampaign` (as system) | `mailbox`, `campaign` (id of a mailing) | may create `mail:Mail` in the room of the mailbox; and is the mailing's `dispatcher` or may create `mail:SendRight` in that room (profile `sender`), else `mail.not_campaign_dispatcher` | `{campaign, mailing, mailbox, paused: true, cancelled, changed}`; writes only the `mail:Campaign`; creates it when there is none only when a mail of the mailing was queued from the mailbox, or for the dispatcher at the mailbox the mailing points to (another mailbox: `mail.campaign_not_released`) (else `changed: false`, `campaign: null`) |
| `resumeCampaign` (as system) | `mailbox`, `campaign` | as `pauseCampaign` | `{campaign, mailing, mailbox, paused: false, cancelled, changed, promoted?}`; ends the pause, then fills the send window; without a campaign `changed: false` |
| `deleteCampaign` (as system, serialised per mailbox) | `mailbox`, `campaign`, `probe?`, `limit?` (1 to 50, default 50; else `mail.bad_params`) | as `pauseCampaign`, or the mailing module's carrier (may create `mail:CampaignWrite` in the room of the mailbox; also with `probe`); first releases the cancelled mails of the campaign still counted in the send window (`inWindow: false`, at most `limit` per call, expecting their versions; a mail the drone holds fails the call with `lock.held`); then no open (neither frozen nor cancelled) mail of the campaign is left, else `mail.campaign_in_use` with `open` (counted up to 100), `sent` (of them sent), `failed` (of them failed), `until` (end of their last waiting period, `null` for now) and `more` | `{deleted, campaign, mailing, mailbox, released, unlinked}`; `{deleted: false, released, more: true}` while cancelled mails are left to release (call again); the mails not frozen yet that still point to the campaign (cancelled, withdrawn) let go of it in the delete's order, before the delete (`unlinked`; mails deleted already, also by the caller earlier in the same order, need none); a call looks through at most 10 pages of `limit` mails of the campaign (a page no larger than the unlinks still allowed; none once half of its time budget of 4 s is spent), and while it finds `limit` to unlink or more mails are left it only unlinks and answers `{deleted: false, released, unlinked, more: true}`: call again; where it stopped is kept at the campaign (`unlinkAfter`, in the same order as the unlinks, expecting the campaign's version), never handed to the caller; a reference of another module to the campaign refuses the delete (`object.referenced`, kernel 0.13.0-beta.1); `deleted: false` when there is no campaign. With `probe: true` (else `false`; another value is `mail.bad_params`) nothing is released or deleted and the campaign's state is no error: `{probe: true, campaign, mailing, mailbox, releasable, open, sent, failed, more, until, unlinkable, unlinkMore, deletable}` (`releasable` and `open` counted up to 100, `more` when more are open; `unlinkable` the mails still pointing to the campaign a call would unlink, up to `limit`, `unlinkMore` when more are left beyond what a call looks through; both counted from where the last call stopped, so `deletable` holds from there; `deletable` whether a call would delete now: nothing to release, nothing open, `more` and `unlinkMore` false; `campaign: null`, `deletable: false` without a campaign; `allowed: true` added). The refusals `mail.not_a_mailbox`, `mail.not_sender` and `mail.not_campaign_dispatcher` are answered as `{probe: true, allowed: false, reason, mailing, mailbox, hint?}` (`reason` the error id, `hint` when the refusal gives one, `mailing` and `mailbox` the ids as the call reads them), since the kernel aborts the whole request of a module whose module call fails; a refused answer has no `deletable`, so callers check `allowed` before `deletable`. Every other error (a parameter error `mail.bad_params`, a kernel or host failure) fails the probe as it fails a call |
| `sendJob` (as system) | `id` (a mail with an order the caller locked) | write on `mail:SendOrder` at the mail (profile `mail-smtp:dispatcher`, else `mail.not_dispatcher`; for `beginAttempt` and `recordAttempt` of a mail whose order ended, the marker `create@mail:Report` in `mail-work/smtp` counts, so that a repeated report is answered); an order whose send log says `sent` already is ended here (detached, the mail settled as sent), answered `{mail, state: "sent", send: false, hint}` without a message; the mail carries an order neither failed nor unclear (`mail.not_waiting`); the mailbox's channel is not `retired` (`mail.mailbox_retired`); not of a paused campaign (`mail.campaign_paused`: release the lock, report nothing) nor a cancelled one (`mail.campaign_cancelled`); a mailbox (`mail.no_sender`: the mail belongs to no mailbox and carries no `lane`), recipients (`mail.no_recipient`) and the mailbox's `smtpServer` (`mail.no_smtp`): refusals final for the mail, which carry `params.attempt` (the next attempt) and `params.final: true` | `{attempt, eml, messageId, rcpt, mailbox: {id, smtpServer, smtpSecurity, account, secretRef, sendFrom, rate}, sentCopy: {wanted, folder}, resendIfUnclear, sendRate, started?}` (`resendIfUnclear`: whether an unclear attempt would be sent again at once, false once the order did so); reads only, except two answers with `send: false` and no message: an order whose send log says `sent` (above), and a mailbox without `smtpServer` while an attempt was begun and never reported (that attempt is recorded `unclear`, never resent, and the order waits for a person: `{mail, state: "unclear", send: false, hint}`) |
| `beginAttempt` (as system) | `id`, `attempt` (the number `sendJob` handed out) | as `sendJob`; the attempt is the next one and no other is noted (`mail.stale_attempt`); not for an order reported sent already (`mail.not_waiting`) | `{mail, attempt, started}`, noted at the order (`started`) and in the send log (`begun`); the same call again: `repeated: true` |
| `recordAttempt` (as system) | `id`, `attempt`, `result` (`sent`, `retry`, `failed`, `unclear`, `not_sent`), `final?`, `serverAnswer?`, `errorId?`, `message?`, `sentCopy?` (`ok`, `failed`, `skipped`), `rejected?` (addresses), `at?` (RFC 3339, for `sent`) | as `sendJob`; the attempt is the next one (`mail.stale_attempt`); writes expecting the version read | `{mail, attempt, result, state}`; `sent` closes the send log (with `rejected`, `bounceUntil` now plus the mailbox's `bounceWait`), detaches the order, sets `sentAt`, ends the letterhead link and attaches the mail's archive order unless `archive` is `false` (warning `mail.cannot_freeze` when the carrier may not freeze the mail; while the kernel's failure hangs: only recorded, warning `mail.failure_open`); `sent` for the unclear attempt while the order waits for a person is taken like `resolveUnclear` with `sent`; `failed` with `final` closes it `failed` and detaches the order (also without `beginAttempt`, for a final refusal of `sendJob`); `retry` and `failed` without `final` only record (the drone reports the failure to the kernel); `unclear` holds the order (`unclearAt`) or, with `resendIfUnclear` and only once per order (`resentAt` at the order), answers `{resend: true, attempt}`; `not_sent` (needs `errorId` `setup.*`, else `mail.bad_params`: the attempt ended before the mail was handed over) records the entry (it replaces a `not_sent` entry before it and counts `repeats`), takes `started` and the send log's `begun` off, uses up the number (`lastAttempt`) without a kernel failure and leaves the order waiting. The same report again: `repeated: true` |
| `sent` (as system; mails queued by earlier versions) | `id`, `status` (`sent` or `done`, `failed`, `retry`), `error?`, `smtpResponse?`, `at?` (RFC 3339) | reads the mail; it lies in `mail-work/smtp` (`mail.not_waiting`) and the caller may create `mail:Report` in its work room (profile `mail-smtp:dispatcher`, `mail.not_dispatcher` otherwise); writes expecting the version checked; `sent` settles the mail as sent (as `recordAttempt`) | `{mail, sendStatus, sendAttempts}` |

- `send` builds the message as described in [architecture.md](../architecture.md#send), checks the
  recipients again (at most 100), fixes `recipients` as the envelope and queues the mail. A failed
  mail stored finished (`prerendered`, written only by the module at `compose` with `original` and
  `sendRendered`: "has an original, do not build") is queued again unchanged, never rebuilt; a
  draft the module built is built again. Attachments and forwarded objects together:
  at most 50. Message size: at most 16 MiB.
- `sendRendered` is deprecated (use `compose` with `original`); it marks its mails `prerendered`
  and writes `archive` and `sentCopy` `false`, with the same answers and errors. For campaigns `compose`
  with `original` replaces it (the
  mailing module builds the message, mail stores it unchanged and the module attaches the order).
  For short mails of a module without a mailing (no `campaign`) it stays supported, unchanged,
  until an equivalent that reports errors per item exists.
- `sendRendered` checks and builds every item first; an item that fails gets `{error}` and is left
  out. All other mails are then created in one order; a refusal of the kernel fails the whole
  call. Item `key`: printable ASCII without quotes, at most 200 characters, required with
  `campaign`. An item over 2 097 152 bytes (base64 lengths of text, HTML, images and the call's
  attachments) is `mail.item_too_large`; all items together over that size fail the call with
  `mail.too_many_items`. Item images: `{cid, filename, mediaType, data}` (base64), at most 100, no
  SVG.
- `sendRendered` calls into one mailbox are serialised: the order expects the mailbox's version and
  counts up its `queueSeq`. Of two calls at the same moment the later one fails with
  `version.changed`; called again, it finds the keys the first one queued (`existing`).
- `sendRendered` with `campaign` links every new mail to the `mail:Campaign` of the mailing from the
  mailbox (`campaignRef`), creating it in the same order with the first mails; with a campaign
  there already it expects its version too, so a pause or cancel at the same moment fails the call
  with `version.changed` (called again, it sees the new state). Into a cancelled campaign it queues
  nothing (`mail.campaign_cancelled`); the mails of a paused one are queued and wait outside the
  window. `deleteCampaign` is serialised with it through the same `queueSeq`.
- `pauseCampaign` and `resumeCampaign` change only the campaign. A paused campaign's waiting mails
  stay out of the send window, and `readyToSend` offers none of its mails (seen at the drone's next
  poll); its mails already in the window take no place while it is paused (the window fill does not count
  them), so other mails still enter; after a resume they count again and the window may hold more
  than `sendWindow` for a while. Of at most ten campaigns per fill: the mails of further held-back
  campaigns count. `readyToSend` offers no mail of a cancelled campaign either. `sendJob` refuses a
  mail of a paused campaign (`mail.campaign_paused`; the drone releases its lock and reports the mail `sent {status: "retry", errorId: "mail.campaign_paused"}` (or an `error` that starts with that id), which takes it out of the send window without counting an attempt (`sendAttempts` stays, `retryAfter` one minute ahead without escalating, as `params.retryAfter` names); it waits outside the window until the campaign is resumed) or of a cancelled one
  (`mail.campaign_cancelled`; the drone drops the mail without a report; it stays for `cancelCampaign` to take out), also for mails queued before 0.16,
  which have no `campaignRef` and which `readyToSend` therefore still offers. `pauseCampaign` creates a
  missing campaign only when a mail of the mailing was queued from the mailbox, or for the
  dispatcher at the mailbox the mailing points to (as `sendRendered` requires; another mailbox:
  `mail.campaign_not_released`).
- A campaign created at the same moment by another order: the kernel's unique index refuses it
  when it is written (`value.not_unique`, `constraint` ending in `_slot_u`; a kernel that reports
  `integrity.not_unique` at the end of the order is read the same way), and the call answers
  `mail.campaign_busy` (409); call again.
- `deleteCampaign` releases the cancelled mails of the campaign that were in the send window when
  they were cancelled: nothing else ends their protection (the drone may have held them). A mail
  the drone still holds keeps its lock (`lock.held`), and one it reports meanwhile changes its
  version (`version.changed`): the call fails and is repeated later. Released, they are cancelled
  mails like the others, which the mailing module deletes. Cancelled mails do not hold the
  campaign: their links end when it is deleted. The path after a cancel: `cancelCampaign` while
  `more`, `deleteCampaign` while `more` (it releases, then deletes), then delete the cancelled
  mails (or delete them first: those outside the window can be deleted at once).
- `deleteCampaign` reads the mailbox's version before it counts the open mails, so a
  `sendRendered` in between makes the delete fail with `version.changed`.
- `sent`: `retry` keeps the mail queued and sets `retryAfter` 1, 5, 15, then 60 minutes ahead (a
  `retry` with `errorId: "mail.campaign_paused"` (or an `error` starting with it) while the mail's campaign is paused counts no
  attempt, waits one minute and writes no `sendError`; a retried mail of a campaign that holds
  back asks for no place in the window);
  `sent` sets `sentAt` and removes the letterhead reference (`letterhead`, `letterheadSeries`;
  `letterheadEdition` stays); the link to its campaign ends when the
  mail freezes (`campaign` keeps the mailing's id); `failed` ends the sending (`send` again
  builds a new message). A mail cancelled while the drone held it takes only `sent`.
- `cancelSend` of a mail queued by an earlier version: a mail the drone is sending already still
  goes out; its report then comes late (`mail.not_waiting`). `withdrawSending` of an order the
  drone holds fails with the kernel's `lock.held`; once it began an attempt, its report decides.
- Attempts are numbered per mail over all its orders (`lastAttempt` of the send log). A mail sent
  again after a final failure goes on counting.
- A received mail (one carrying `mail:Imported`) is not sent: an order attached to it is refused
  (`mail.imported`); forward it, or make a new draft of it.
- The `inbox` part of `upgradeStock` and `convertStock` turns the inbox and archive work of earlier
  versions into orders, each item in a transaction of its own, paging on (pages of 20) through each
  kind until it ends, the time budget is spent or the kernel has no room for another transaction
  (`tx.too_many`, `server.busy`) (`more`); an item the kernel refuses (a right, a hook, a changed
  version, a task a worker of an earlier version still locks) is counted in `failed`
  (`firstFailure` `{id, error, params?}`, `error` the kernel's error id, `params` its parameters as far as the caller may see them, see *Errors*), passed over and tried again next
  time, while the others go on. An archive task
  becomes an open `mail:ArchivePdf` of its frozen mail (or a `mail:ArchiveOrder` of a mail still
  open) and is deleted; when the frozen mail has an archive PDF already (open or made) the task is
  only deleted; when the room of the frozen mail cannot be told the task stays and counts in
  `failed`. A mail waiting for the TNEF worker (`waitsFor`) gets a `mail:TnefOrder` at each TNEF
  attachment still to unpack, which leaves `mail-work/tnef` with its tries cleared, and loses
  `waitsFor`; with none left to unpack it gets its archive order when no other work is left. Only
  `upgradeStock` (run once by an administrator after the upgrade) gives an open received mail
  without `mail:Imported` the marker (`importedVia` `stock`) and its archive order when no other
  work is left; mails of this version never match (an import attaches the marker, a draft has
  `sendStatus` `draft`). From 0.23.0 this phase writes up to 10 mails in one transaction (a
  transaction costs about half a second whatever it holds, so one per mail reached about seven
  mails a call); a bundle the kernel refuses is written again mail by mail as before (a refused
  mail counts in `failed` and is passed over), while the time budget lasts, else the next call
  takes the bundle up again; `tx.too_many` and `server.busy` stop the call before the bundle. The
  answer and the cursor keep their form: an `inboxAfter` of 0.22 goes on the same. Last, `upgradeStock` reports every uncut mail an earlier version gave up
  (`cutStatus` `failed`) to the kernel as a final failure of its `mail:CutRecord` (`fail`, the
  record's `cutError` as the message; `cutFailures` counts them) and opens its record again as
  `retryCut` does: the mail then shows in the kernel's failure list like a cut of this version,
  and retrying the failure there hands it to the cutting drone again. One the kernel holds a
  failure for already only gets its record opened; one whose report the kernel refuses stays
  given up and counts in `failedCuts` (and `failed`); `retryCut` still opens it. `fail` writes the
  mail in an order of its own, so the record is opened against the mail read again after it; when
  that update is refused (the mail changed meanwhile, a lock), the failure stays reported and the
  mail counts in `failedCuts`: the next run finds the kernel's failure (`failure.open`) and only
  opens the record, so the mail is reported again in that run's counts. The counters of
  earlier versions do not go along. An item whose operations cannot be made (its attachments or
  work cannot be read) counts in `failed` as well. An archive task a live reference of another
  module points at is left as it is and counts in `referenced` (asked of the kernel first:
  deleting it would refuse its transaction); one the kernel cannot answer for (`lock.held`,
  `blockers.unavailable`, …) counts in `failed` and may be named in `firstFailure`. `inbox` is `{archiveTasks, tnef, imported,
  cutFailures, failed, firstFailure, failedCuts, referenced, more, next}`: `next` (`<phase>:<id>`, phases
  `archiveTasks`, `tnef`, `imported`, `cuts`) names where the call stopped; pass it as
  `inboxAfter` to `upgradeStock`, so that items failing at the head of a phase do not stall the
  rest.

## Deposit

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `depositPreview` (as system) | `id` (a draft) | write on the draft; over a connection, reads the connection; the mailbox may be deposited in (`mail.no_deposit_way` otherwise, see below) | `{mail, deposit, mailbox, server, account, access, folder, from, replyTo, to, cc, bcc, subject, attachments, size, messageId, fingerprint, letterheadName, warnings}`; the deposit records its way (`way`: `mail-imap-proposal` for `access` empty, `imap-password` or `davmail`) |
| `confirmDeposit` (as system) | `id` (the draft), `fingerprint` | write on the draft (a person's or an agent's account); over a connection, reads it and it is still on the previewed sign-in | `{mail, deposit, depositStatus: "confirmed", confirmedBy, confirmedAt}` |
| `deposit` (as system) | `id` (the draft), `fingerprint` | write on the draft; confirmed within 7 days; mailbox target unchanged; the mailbox may (still) be deposited in and a known way (`mail.no_deposit_way` otherwise, for example for `access` `graph` or `imap-oauth`) | `{mail, deposit, depositStatus: "queued"}`; the deposit then lies in the work room of its way |
| `depositJob` (as system) | `id` (a queued deposit) | reads the deposit (`mail.not_depositor` otherwise); then, read as the carrier, without `begun` its mailbox may still be deposited in (`mail.no_deposit_way` otherwise, also for a mailbox the drone no longer reads) | `{eml, target, mailbox, depositId, messageId, flags, fingerprint}` (plus `confirmedBy`, `confirmedAt`, and `begun` when an append was begun and not settled by a report); the message comes from the deposit's own content, so the drone reads no mail; reads only |
| `beginDeposit` (as system) | `id` (a queued deposit the caller locked) | as `deposited`, plus the right the lock needs (`write@mail:Deposit`, `mail.not_depositor` otherwise); the deposit is queued (`mail.not_deposit_queued`); its mailbox may still be deposited in (`mail.no_deposit_way` otherwise, nothing noted; a note already there is answered as before); writes expecting the version read and with the caller's locks (a lock the call does not present: `lock.held`) | `{deposit, begun: {at}}`, noted at the deposit right before the drone's `APPEND`; the same call again writes nothing and answers the note already there with `repeated: true`; `at` is written to the millisecond from 0.23.0 (in whole seconds before), and the echo of `deposited` is compared as an instant, so a note of an earlier version still matches its echo |
| `deposited` (as system) | `id` (the deposit), `status` (`deposited`, `retry`, `failed`, `unclear`), `folder` (required for `deposited`), `uid?`, `uidValidity?`, `error?` (`{class, code}`), `retryAfter?` (seconds), `written?` (boolean, for `retry`), `begun?` (the `begun.at` of the reporter's own `beginDeposit`, echoed), `at?` | the deposit lies in `mail-work/imap-proposal` (`mail.not_waiting`) and the caller may create `mail:Report` in its work room (profile `mail-imap-proposal:depositor`, `mail.not_depositor` otherwise); for a deposit reported `unclear`, which has left the work room, only `deposited` is taken (the marker suffices), any other status is `mail.not_deposit_queued` | `{deposit, depositStatus, depositAttempts, folderMismatch}` |
| `draftsFolderFound` (as system) | `mailbox`, `name`, `uidValidity` | reads the mailbox; it lies in `mail-work/imap-proposal` (filter `reachedOverImap`, `mail.not_waiting` otherwise) and the caller may create `mail:Report` in its work room (`mail.not_depositor` otherwise) | `{mailbox, draftsFolderName, draftsUidValidity, draftsResolvedAt}` |

- The preview needs the drafts folder recorded at the mailbox. A mailbox with `connection` needs
  `access` `davmail` and no `credentialRef`.
- Which mailboxes may be deposited in (from 0.23.0): `davmail` (also over a connection) always;
  `imap-password` or no `access` only with `depositWithPassword: true` at the mailbox (off when
  missing; only `mailboxAdmin` writes mailboxes, besides the tenant administrator); `imap-oauth`
  never. Otherwise `depositPreview`, `deposit` and `beginDeposit` (and `depositJob` for a deposit
  without `begun`) answer `mail.no_deposit_way`
  with `params` `{id, mailbox, access, reason, hint}` (`reason` `password` or `oauth`; the hint
  names `depositWithPassword`). The switch is a safe default: it says nothing about which servers
  a password may go to.
- When a mailbox may no longer be deposited in (an update that writes `access`,
  `depositWithPassword` or `connection`), the hook `endDeposits` ends its queued deposits as the
  carrier in the order of the update (a dry run or an aborted order ends nothing): `failed` with
  `depositError` `{class: "target", code: "mail.no_deposit_way"}`, or `unclear` when an append was
  begun (`begun`, kept). At most 20 deposits within about 2 s; the rest the phase `depositRights`
  of `prepareStock` ends. A deposit the drone holds locked refuses the write and so the update
  (`lock.held`): stop the drone first, or update again later. The mailbox leaves `mail-work/imap-proposal` with the filter
  `reachedOverImap`.
- `deposited`: `retry` waits 1, 5, 15, then 60 minutes (or the drone's `retryAfter` when longer, at
  most a day); from the 8th report the deposit fails (or ends `unclear`, see below). A `retry` of error class `pending` uses up no
  attempt for 30 minutes. A folder or UIDVALIDITY other than the target's makes it `failed` and
  clears the recorded folder at the mailbox.
- The note of a begun append (`begun`, from `beginDeposit`): only the holder whose own
  `beginDeposit` wrote it may take it off, by echoing its time (`begun`, the `at` it was answered;
  compared as a point in time, an echo that is not a time is `mail.bad_params`). `failed` with the
  echo, and a `retry` with `written: false` and the echo, take it off (certainly nothing was
  written; the next attempt appends as usual). A `retry` with `written: false` but without a
  matching echo counts as a plain `retry`; a `failed` without it ends `unclear`. A `retry` without
  `written` (or with `written: true`) keeps the note, also a `pending` one, and `depositJob` hands
  it to the next holder. A deposit whose attempts run out while the note is set ends `unclear`,
  not `failed`. A folder or UIDVALIDITY mismatch ends `unclear` (the note kept, the recorded
  folder cleared all the same) on an `unclear` report, on a late `deposited`, and on any report
  while the note is set and not cleared by it; otherwise `failed` as before.
- `unclear` ends the deposit (it leaves `needsDeposit`, `readyToDeposit` and the work room): the
  draft may or may not lie in the drafts folder. A person decides; a new deposit starts with
  `depositPreview`, which replaces an unclear deposit. A late `deposited` for an unclear deposit
  still makes it `deposited`. The same `unclear` report again on an unclear deposit, or the same
  `deposited` report again on a deposited one (same folder, `uid` and `uidValidity`, as far as the
  report names them), answers `repeated: true` and writes nothing; from 0.23.0 its
  `folderMismatch` says whether the stored folder or UIDVALIDITY differs from the target, as the
  first report answered (before, always `false`). Other reports on them are
  `mail.not_deposit_queued`: a `retry` or `failed` after `unclear` (or after `deposited`) is not
  taken, since only a person decides an unclear deposit; the drone drops it (no repeat, no new
  append). Unifying these answers would change what a drone reads, so they stay as they are. A
  late `deposited` for an unclear deposit that froze with its mail meanwhile is
  `mail.not_deposit_queued` with `frozen: true` from 0.23.0 (before, the kernel's
  `object.frozen` at the write): nothing is recorded, the deposit stays `unclear`.
- `beginDeposit` cannot see the caller's lock itself (module code has no way to ask the kernel for
  locks): its write runs with the locks of the calling order and expects the version read. The
  kernel refuses it with `lock.held` while the deposit is locked by a lock the call does not
  present (also the caller's own lock, not presented), and with `version.changed` when the
  deposit changed since it was read (a second caller that wrote first); a deposit nobody holds
  locked is not refused. mail does not enforce the call: a drone that never calls it reports as
  before.

## Archive PDF and TNEF

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `archiveJob` (as system) | `id` (an open mail with its archive order, an open archive PDF, or a frozen mail) | write on `mail:ArchiveOrder` at the mail, or on `mail:ArchivePdf` (profile `archiver`; `mail.not_archiver` otherwise); a mail with nothing to archive is `mail.not_waiting`, one without original `mail.no_content` | `{worker: "archive-pdf", task: {}, archiveOrder? \| archivePdf?, inputs: [{name: "eml", object, sha256}]}`; for a frozen mail without any archive PDF it first makes the open one (`state` `open`, `source` the mail) as the carrier and names it in `archivePdf`; otherwise reads only |
| `storeArchivePdf` (as system) | `id` (the mail with its order, the open archive PDF, or its frozen mail), `status: "done"` (anything else is `mail.bad_params`: failed attempts go to the kernel), `upload` (the PDF), `mediaType?`, `filename?` (default `archive.pdf`), `sha256?` (from the job), `tool?`, `toolVersion?`, `pdfA?`, `pages?`, `warnings?`, `metrics?`, `note?` (ignored) | as `archiveJob`; a repeated report finds no work (`mail.not_waiting`) | `{mail, archivePdf}` |
| `attachArchivePdf` (as system) | `mail`, `ticket` (the upload of the PDF), `sha256` | reads the mail and may create `mail:Mail` at it (profile `importer`; `mail.not_importer`, or `mail.not_a_mail`); a top mail | `{mail, archivePdf, existing}`: the PDF fills the mail's open archive PDF, else a new one (frozen with its PDF); an open mail's archive order is detached; a mail that has its archive PDF keeps it (`existing: true`) |
| `retryCut` (as system) | `id` (an uncut mail whose cut failed under an earlier version) | the caller may write the mail's mailbox (`mailboxAdmin`; for a mail without mailbox, the mail), else `mail.not_mailbox_admin`, also for an id that is not found; the mail is read as the carrier, so no read on mails is needed; from 0.26.1 `room.protected` (403, `params.room` the protecting room, `params.id` the mail) instead when `may` refused the write because of a protection against writing (the mailbox write-protected, or a protected room it lies in or points to), only to a caller who reads the mail and the mailbox (for a mail without mailbox: who reads the mail); then the cut must have failed (`mail.not_failed`) | `{id, round, waiting: true}`: `cutStatus` and the tries cleared, a new round |
| `tnefJob` (as system) | `id` (a TNEF attachment with its order) | reads the attachment | `{worker: "tnef", task: {}, inputs: [{name: "tnef", object, sha256}]}`; reads only. Reading the job needs no more than reading the attachment, but the report `addTnefParts` needs `write@mail:TnefOrder` on it (profile `tnefReader`, `mail.not_tnef_worker` otherwise) |
| `addTnefParts` (as system) | `id`, `status: "done"`, `sha256`, `outcome` (`ok`, `partial`, `skipped`), `parts` (at most 100 of `{upload, filename, mediaType?, size?, sha256}`), `body?` (`{md}`), `note?`, `toolVersion?` (ignored) | the attachment carries `mail:TnefOrder` (`mail.not_waiting`) and the caller may write it (profile `tnefReader`; `mail.not_tnef_worker` otherwise) | `{id, mail, parts, skipped, outcome, bodyToMail, frozen: false, inboxDone, dropped}`; `partial` without a new part or a new body (one that differs from the attachment's `md`) is `mail.no_progress` |

- `storeArchivePdf` checks that the upload starts with `%PDF-` only when module code can read the
  upload; a larger one is taken unread (by design: size is never a reason to refuse, and only the
  archiver profile can store). The worker is responsible for uploading a PDF. For an open mail it
  creates a new `mail:ArchivePdf` pointing to the mail (`source`), in the room of the mail, gives
  it the PDF, freezes it and detaches the mail's archive order, expecting the mail's version; the
  mail then is ready to freeze. For a frozen mail it fills the open archive PDF (`state` `done`)
  and freezes it, expecting its version. The carrier assigns the caller's upload, which kernel 0.12
  allows; a kernel that refuses it gives `mail.kernel_too_old` (the worker then releases the lock
  without a report).
- Failed attempts of the archiving worker, the TNEF worker and the cutting drone go to the kernel
  (`fail` on `mail:ArchiveOrder`, `mail:ArchivePdf`, `mail:TnefOrder`, `mail:CutRecord`,
  `mail:RecheckOrder` or `mail:Recheck`). After three the kernel attaches the failure. An
  administrator who discards it in the failure list ends the work: for an archive order the mail's
  `archive` becomes `false`, for inbox work the mail is marked `incomplete` (`mail:Imported`) and
  gets its archive order; either way it freezes as it is (hook `onOrderDetached`).
- `addTnefParts` skips a part with the same file name and SHA-256 as one already there; a mail gets
  parts only up to 100 attachments in all (the rest counted in `dropped`). `body.md` becomes the text
  of the TNEF attachment, and of the mail when it has no body. `ok` and `skipped` detach the order,
  `partial` keeps it. New parts that are TNEF themselves (below depth 2) get an order of their own.
  When the report ends the mail's last inbox work, the same order attaches the mail's archive order
  (`inboxDone: true`), expecting the mail's version. The mail stays open.
- Reports write expecting the version they checked: of two workers reporting the same object, the
  second gets `version.changed`. `lock.held`, `version.changed` and `order.retry` are not attempts.

## Freezing, sources and delivery events

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `freezeReady` (schedule, as the carrier only) | none | the caller is the carrier (`mail.module_only`) | `{frozen, archiveOrders, failed, firstFailure, more}`: up to 50 mails of `readyToFreeze` (paging through `freezeCandidate`, the rest checked per mail; candidates not due are passed over, a further page only while the time budget lasts), each in a transaction of its own, paging on (pages of 50) past mails the kernel refuses (a type the carrier may not freeze, a lock another holds, a hook: counted in `failed`, the others go on) until 50 are frozen or got their archive order (from 0.27.0 every write counts: frozen and archive orders together at most 50), the filter ends, the time budget is spent or the kernel has no room for another transaction (`more`); a mail with work left is passed over; a mail whose archive PDF is wanted and not made gets its `mail:ArchiveOrder` instead (`archiveOrders`); a run goes on where the last one stopped (the id of the last candidate it looked at, kept as `freezeAfter` at the tenant's `mail:CursorKey`), from the end back at the start up to the first candidate it has looked at already, and a position the kernel no longer takes sends it to the start (from 0.22.1); `firstFailure` `{mail, error, params?}` (`error` the kernel's error id, `params` its parameters as under *Errors*; nothing of that mail was written); the module may also write refusals to its standard error, which the kernel need not collect: rely on the result fields; from 0.24.0 a write-protected mail, or one whose freeze the kernel refuses with `room.protected` (a part lies in a protected area by a placement of its own), is passed over and counted in `protected` without a log line, and frozen in a later round once the protection is lifted |
| `freezeStock` (as system) | `limit?` (default 50, at most 100; more counts as 100; `0` or not a number: `mail.bad_params`), `after?` (the `next` of the previous answer), `dryRun?`, `count?` (see below); any other parameter gives `mail.bad_params` | the caller may write at least one mailbox (`mailboxAdmin`), else `rights.denied` (in a tenant without any mailbox and without any mail a caller who may create mailboxes gets the empty answer with `next` null, from 0.22.1; mails imported into a room without a mailbox are a stock as well, and with one the call is refused as before); per mail it may write the mail's mailbox (a mail without one: the mail; reading the mail is not needed, the profile `mailboxAdmin` reads no mails, and `firstFailure.mail` is `null` and the cursor sealed for a mail the caller cannot read), and the carrier may freeze it, else the mail counts in `skipped` (`skippedFor: {notWritable, cannotFreeze, waiting}`; `waiting` is never set from 0.22.1 and is always 0: an uncut mail is passed over as not due, like any mail its work holds open, and counts nowhere; the key stays for compatibility); each mail is written as the carrier in a transaction of its own, and a mail the kernel refuses (a part the carrier may not freeze, a lock another holds, a hook) counts in `cannotFreeze` while the others go on | `{frozen, waiting, archiveOrders, open, skipped, skippedFor, deposits: {deleted, failed, referenced}, firstFailure, next, dryRun}` (`deposits.referenced`: previews kept because a live reference of another module points at them, asked of the kernel first, in a dry run as well; they freeze with their mail; a mail with a preview the kernel cannot answer for (`lock.held`, `blockers.unavailable`, …) is passed over in `cannotFreeze` and named in `firstFailure`) (`open` always 0; `firstFailure` `{mail, error, params?}` of the first mail refused, `params` the parameters of the kernel's error as far as the caller may see them (see *Errors*), else `null`); a call stops after about 4 s of work, or before a mail when the kernel has no room for another transaction (`tx.too_many`, `server.busy`; that error when it is the first mail), and goes on from there with its `next` (sealed when it names a mail the caller cannot read, see *Cursors of the stock runs*); from 0.24.0 such mails count in `skippedFor.protected` |
| `addSource` (as system) | `mail` (or `id`), `origin` (free text as at `import`, or `imap`, `import`, `send`, `deposit`, `client`; else `mail.bad_origin`), `account?` (from 0.27.0; default the account of the mail's mailbox, required for a mail without one), `path?`, `folder?`, `folderUse?`, `direction?` (from 0.27.0, as at `import`) | the caller may create `mail:Mail` in the room of the mail's mailbox (`importer`, `fetcher`; for a mailbox of a mailbox connection, there or in `mail-private`; for a mail without a mailbox in the room the source goes to), else `mail.not_importer`; from 0.25.1 `room.protected` (403) to a reader of the mailbox (of a mail without mailbox: of the mail) when that room is protected against writing, as at `import`, with `params.id` the mail given: such a reader learns that the mailbox is protected and that the id names an object of it, nothing about other mails | `{mail, source, created, direction, directionConflict}` (from 0.27.0: the mail's direction after the call, and whether the given one contradicted the kept one) |
| `recordDeliveryEvent` (as system) | `mail`, `kind` (`bounce` or `complaint`), `recipient?`, `at?` (RFC 3339; default now), `source?` (for example `dsn` or the reporting module), `report?` (the object that reported it) | reads the mail and holds the marker right `create@mail:DeliveryReport` at it (profile `deliveryReporter`; `mail.not_a_mail` otherwise); the mail was sent (`mail.not_sent`); a frozen mail's room can be told (`mail.room_unknown`) | `{mail, recorded: "sendLog" \| "event", event?}` |

- Runs that write each item in a transaction of its own (`freezeReady`, `freezeStock`,
  `convertStock`, `upgradeStock`) open those transactions as the module's carrier, beside the
  call's own order: each item's transaction commits on its own when it ends, also when the call
  runs inside a caller's transaction (`?transaction=`), whose rollback does not undo it. An item
  the caller's transaction (the open order) already wrote is refused by the kernel
  (`tx.written_in_order`) and counted like any refused item (`skippedFor.cannotFreeze`, `failed`,
  `passed`). An end that runs into a lock (`order.retry`, after the kernel waited for it; the end
  is the kernel's own work, not cut off by the deadline of the module call) is tried
  again once, and only while the call's time budget lasts; otherwise the item is rolled back,
  counted and passed over, and the run goes on. A write of an item's order that waits for a row
  another order holds waits until the deadline of the module call (kernel 0.13.0-beta.6; before,
  5 s) and is refused with `module.timeout`: from 0.23.0 the run stops there, as when the kernel
  has no room for another transaction (`tx.too_many`, `server.busy`), and answers with its `next`
  while it still can, instead of passing over the item.
- `freezeReady` and `freezeStock` freeze the mails of `readyToFreeze` (paging through
  `freezeCandidate` and checking `importedAt`, `outcome`, `bounceUntil` and `bouncedAll`, and for
  `_freezable` the work types (`mail:SendOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder`,
  `mail:CutRecord`) and open failures on the mail itself, per mail from the page; a mail held open
  by anything else, a part or a type of another module (or a failure the module cannot read), is
  passed over when the kernel refuses its freeze with `object.no_freeze`, neither counted nor
  named; a dry run and a count cannot ask the kernel that and count such a mail as one to freeze;
  a mail whose archive PDF is wanted may get its archive order while it is still held open that
  way): top mails with their
  original, not frozen, nothing holding them open, in any folder, received (`mail:Imported`), or
  sent with a closed send log (`bounceUntil` passed or missing, or every recipient bounced). Per
  mail, in the same order: the letterhead link and the campaign link end, and the mail is frozen
  with its parts. A mail with work left (an order to send or archive, a TNEF attachment with its
  order, an uncut mail, a re-check order) waits; `freezeStock` counts it in `waiting`. A mail
  whose archive PDF is wanted (`archive` not `false`, not rendered, with its original) and not
  made is never frozen: it gets its `mail:ArchiveOrder` instead and freezes once the PDF is
  stored.
- `freezeStock` per mail also deletes deposits in `preview` or `confirmed` and makes `queued` ones
  `failed` (`unclear` when an append was begun, `begun`), also at mails the caller cannot read (it may write their mailbox); the answer counts
  them and names none. One call writes one order (none with
  `dryRun: true`). After the kernel's time limit, call again with the same `after` and a smaller
  `limit`. With `count: true` (a dry run; not with `dryRun: false`) it only counts, from the query page
  alone, with the mails' references (`limit` default 200, at most 500): mails are grouped
  by the set of rooms they lie in (work rooms and `mail-private` aside; in none: `skipped`); per
  set and mailbox, at its first mail, whether the caller may write that mailbox (as in a run; a
  mail without one is asked on its own: read and write of the mail) and the carrier's freezing are
  asked once; per mail whether the caller reads it (a mail it does not read counts under `others`,
  naming no room); a mail gone meanwhile counts as not writable; deposits are not counted. It answers `{frozen, open, skipped,
  skippedFor, byRoom: {<rooms>: {frozen, open, skipped}}, next, dryRun: true, count: true}`: an
  estimate for a whole stock in a few hundred calls.
- `addSource` writes no source when a source with the same account and path is there
  (`created: false`; from 0.27.0 a source is a place: its `origin` does not count, and the
  account is compared without case), nor when they equal the mail's own provenance in
  `mail:Imported` (`importedAccount` and `importedPath`; from 0.27.0 `importedVia` does not count;
  `created: false`, `source: null`): an importer whose answer to an import was lost gets
  `mail.duplicate` for its own mail when it tries again, and records nothing new. Both sides are
  cleaned alike (one line, at most 1000 bytes) and the account is compared without case; an
  absent `path` is not guessed: the importer must give the same account and the folder it gave at
  the import (without a folder, the filename) for the repeat to be recognised. From 0.25.1 the
  `path` given is also compared as `import` cleans a filename (NFC, no path, no leading dots or
  spaces, at most 200 bytes), so the filename it gave is found as the import stored it; only for
  a mail without `folder` (with one the import recorded the folder, compared as a line:
  `INBOX/Archive` is a further source to a mail from `Archive`), and cleaned as a line afterwards
  like the stored side; what `addSource` stores is unchanged (one line). Limit: `folder` can be
  edited later, so a mail filed after its import loses the filename form (its filename given again
  makes a further source), and one whose folder was cleared regains it. `addSource` works
  on frozen mails, since the source is an object of its own. From 0.27.0, at a mail not frozen,
  it fills in a missing `folder` and `folderUse` (present values stay), and gives the direction:
  a given `direction` replaces a missing or guessed one (`directionBy` `importer`), also when no
  source is written; without one a missing direction is guessed, and a guessed one is guessed
  again when `folder` or `folderUse` were just filled in. A given `direction` that contradicts
  one an importer gave before or the module's is not written: the new source carries `direction`
  and `directionConflict: true` (a source at the same place without that conflict does not count
  as there already), the answer `directionConflict: true`, no error. At a frozen mail nothing of
  the mail changes; the source records the given `direction` all the same.
- `recordDeliveryEvent`: while the mail is open the event goes into its send log, expecting the
  version read (a concurrent report fails with `version.changed`: call again). `events` keeps the
  newest 200, each with `reportedBy` (the caller's account); `bounces` and `complaints` count all;
  a bounce sets `lastBounceAt`, adds its recipient to `bouncedRecipients` when it is one of the
  mail's, and sets `bouncedAll` once every envelope recipient bounced, which closes the log so the
  mail freezes before `bounceUntil`. Once the mail is frozen the event becomes a `mail:DeliveryEvent` pointing
  to the mail, in the room of the mail, frozen in the same order; a mail that froze between the
  read and the write fails the call (`version.changed`), and a report again records the event. The filter `bounced` lists bounced
  mails either way.

## Rooms

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `prepareStock` (as system) | `limit?` (1 to 200, default 50), `after?` (the `next` of the previous answer); any other parameter gives `mail.bad_params` naming it (from 0.22.1) | objects of mailboxes the caller may write (`write@mail:Mailbox`; the tenant administrator may write all); others count in `skipped` | `{phase, done, skipped, passed, next}` (`passed`: objects already in place, passed over without work); call again with `after: next` until `next` is `null`; a call stops after about 4 s of work (phase `rooms` after about 2 s) and goes on from there with its `next`; phase `rooms` passes over mails already in the room of their mailbox (and in no room but the work rooms and, for a connection's mailbox, `mail-private`) without reading them again, and reads on past a page whose mails all lie so, up to 40 pages of `limit` per call while its budget lasts (from 0.22.1), and moves a mail left in a room its mailbox lay in before as `linkMailboxRoom` does (for mailboxes without `movedFrom`, by the rule for the stock; mails of a mailbox with `movedFrom` count in `passed` and go in the next phase `movedMailboxes`, which runs the pass of `linkMailboxRoom` for each such mailbox the caller may write: mails in place aligned again, `movedFrom` emptied after a full pass, a further mailbox only while half the budget is left, a pass left half done going on with a sealed cursor; same rights, large mails only as the first work of a call, which then writes no other order and aligns nothing else; `mails` in the answer; it does not align mails already in place and does not empty `movedFrom`; a chain of `dms:alignRooms` left half done goes on first in the next call, whose cursor is then always sealed, and after a large mail's chain or with the budget spent that call ends there); phase `channel` also answers `moving` (mailboxes whose move is left half done) and `alignLeft?` (ids of documents left unaligned that the caller reads; `alignLeftOthers?` counts the others); `next` may be sealed (see *Cursors of the stock runs* below); phases `channel` and `mailboxRooms` also answer `failed` (mailboxes passed over and reported) and `firstFailure?` (the first of them, `{mailbox, error, reason?}`): mailboxes `dms:adoptChannel` would refuse are passed over without a call and the run goes on (`error` `mail.channel_not_adoptable`, `reason` one of `not_writable`, `not_in_room`, `room_unreadable`, `root_room`, `room_of_another_channel`); they stay in `withoutChannel` for a later run (in `mailboxRooms` such a mailbox still gets its room); in `mailboxRooms` a mailbox outside `mail` is reported with `error` `mail.mailbox_outside_module`, `reason` `outside_module_room`; a mailbox the carrier cannot read, or whose room cannot be planned, counts there as well (`firstFailure` names its `error`, without `reason`); `firstFailure.mailbox` names only a mailbox the caller can read, else it is `null`. After `channel` (from 0.22.2) the phase `seats`, meant for the tenant administrator, goes over every mailbox linked to a room (filter `withRoom`), up to `limit` and at most 25 rooms per call, at most 90 operations per call and within the budget (counted from before its first query), and moves the assignments of earlier versions onto the seats of its room, in one order of the caller per room, written right after the room is planned (so a holder never loses the mailbox in between): each assignment of `mail:reader`, `mail:drafter` or `mail:sender` at the room (`query` of `base:Assignment` by `room`, in the caller's view, in pages of 200 while the call has operations left for what it found; a room the call does not finish is taken up again by the next call while this one moved some there, else it counts as refused `more`) has its holder seated on `informed`, `handler` or `responsible` (not again when the carrier finds it seated there, `seat-holders`) and is deleted; at an own mailbox (`server` `client`, its room below `mail-private`) whose seat `owner` nobody holds, the one account holding the assignments `createOwnMailbox` of an earlier version made there (`origin` `module:mail`, `mail:reader` or `mail:importer`) is seated on `owner` and those assignments end (while the owner is not clear or cannot be seated, the assignments `createOwnMailbox` made for those people stay as they are); other `mail:importer` and `mail:clerk` assignments stay. Asked first, since a refused order would abort the call (these checks stand in for the kernel's; the tenant administrator passes them all): the room has the kind `mail:mailbox` (read as the carrier) and the carrier reads its seats; the caller may grant memberships and assignments at the room (`may(room, "create@base:GroupMembership")`, `may(room, "create@base:Assignment")`, asked of every room: a caller who may not grant there and sees no assignment to move gets the room counted in `unchecked`, without looking for its owner); the caller holds the seat's rights (`read@mail:Mailbox` of the mailbox for `informed`, `create@mail:Mail` at the room for `handler` and `owner`, `create@mail:SendRight` for `responsible`); the holder is an account or group the caller reads that may hold a seat (no seat group, no agent a person invited, no deactivated account (from 0.23.0: kernel 0.13.0-beta.6 seats none, `seat.holder_invalid` with `reason` `deactivated`, unless it holds the seat already); `owner` an account); the assignment has no `mask` and no `profileRooms`. The phase goes by the caller's grant at the room, not by `write@mail:Mailbox`, and counts rooms, not objects. The answer adds `unchecked`, `seated`, `ended`, `refused` (`{reason: count}`, reasons `grant`, `rights`, `holder` (also an own mailbox whose one person is no account the caller reads or is deactivated; the assignments of a deactivated holder stay as they are, so it loses nothing; a room with nothing else to do counts in `skipped` until the account is switched on again or the assignment is moved by hand), `mask`, `profileRooms`, `owner_unknown`, `room`, `more`), and with a refusal `firstRefusal` `{mailbox, reason}` (`mailbox` `null` when the caller cannot read it) and `reason` (what the reasons mean, and with `unchecked` above 0 that those rooms were not examined); `done` counts the rooms changed, `skipped` the rooms where only something was refused, `passed` the rooms with nothing to do (only where the caller may grant), `unchecked` the rooms not examined: the phase is not done while it is above 0. A second run changes nothing. Last the letterhead phases (needs a kernel that lets module code call `tpl:publish`, else `mail.no_call`): `letterheads` (only for a caller who manages a mailbox, else `skipped`; at most one letterhead published per call (a second publication in one order meets `order.retry`), each letterhead in a transaction of its own that holds it and expects the version read, its contents inline; a call that has to make the room `letterheads` makes it in an ordinary order, answers `madeRoom: "letterheads"` and goes on in the next call) makes each letterhead of an earlier version without `convertedTo` a template series of `tpl` in the room `letterheads` below `tpl`, made when missing (`kind` `letterhead`, no mark: `convertedTo` keeps it from being brought over twice; the description as its text), its frame the content of a draft edition (`engine` `typst`, `output` `pdf`), its text frame the asset `letterhead.txt`, every file an asset by its name (by a content ticket), calls `tpl:publish` for it and records the series in `convertedTo`; letterheads brought over count in `passed`, ones whose edition `tpl` would refuse (names set and unique once trimmed, not `template` or `letterhead.txt`, at most 100 assets with the text frame, the frame rules; checked before anything is written) in `failed` with `firstFailure` `{letterhead, error, reason?}` (`letterhead` `null` when the caller cannot read it), as do ones whose transaction failed (`error` the kernel's, `params` as for the other phases), and the run goes on; a refusal of `tpl:publish` all the same stops the call with `mail.letterhead_not_published` (`letterhead`, `series`, `error`; a refused call cannot be caught), the series staying with its draft edition: the next call publishes that series (one brought over whose only edition is a draft); other series without an edition in force count in `failed` (`reason`: no published edition); `letterheadDrafts` moves every draft whose letterhead has its series (mailbox writable by the caller) to the series (`letterheadSeries`, the link to the letterhead ends); other mails count in `passed`, drafts whose letterhead is not brought over in `skipped`, drafts whose series can no longer be linked (retired, no letterhead any more, or edition in force gone) in `failed` with `firstFailure` `{mail, letterhead, reason}`. Last `leftRooms` (from 0.22), which writes nothing: the rooms of the kind `mail:mailbox` no live mailbox points to (filter `leftMailboxRoom`: the rooms of deleted mailboxes `dropMailboxRoom` left standing, see [hooks.md](hooks.md#the-room-of-a-deleted-mailbox)), `rooms` the ids the caller reads, `reason` why such rooms stay, `reasons` `{room: code}` for each room named (the reason `dropMailboxRoom` would answer at that call, or `clear` when nothing stands in the way any more), `roomsOthers` the count of the others; in `mailboxRooms` a room made before the kind that did not get it is not linked: the mailbox gets a new room of the kind; from 0.24.0 (kernel 0.13.0-beta.7): the phase `roomKinds` (after `channel`, before `seats`; filter `roomWithoutKind`) gives the rooms `setup` passed over the room kind as the carrier, for mailboxes the caller may write and rooms the carrier made itself, answering `{phase, done, skipped, passed, protected, notOwn, next}` (`protected`: still protected, `notOwn`: made by someone else, which only the lifecycle hook may give a kind, or where the carrier lacks `create@base:Room`, which the kernel asks for then); every phase passes over a write-protected object (`protectedBy`) and operations into, out of or on a protected room, counting them in `protected` (moves of mails in `mails.left` with the reason `protected` and the room, documents of a move's chain too), and moves on; the phases `mailboxRooms` and `channel` pass over a mailbox whose target room is protected; write-protected documents are not handed to `dms:alignRooms` and stay unaligned until a later alignment; known limit: what `dms` does with the loose objects of documents cannot be checked beforehand, and a refusal there fails the call with the same cursor again (lift the protection, then run again); the phase `seats` refuses a protected room with the reason `protected`; where `may` says no because the object is write-protected (kernel 0.13.0-beta.7), the phases count it in `protected`, not in `skipped` (`roomKinds`, the phases over mails of a mailbox, and `movedMailboxes`, which answers `protected` for a write-protected mailbox, whose mails keep the mark; from 0.26.1 `movedMailboxes` and `depositRights` also count a mailbox that is not write-protected itself but whose room is, where the caller's right lies only inside it, and only for a caller who reads the mailbox: others count in `skipped`); the rights check of the stock runs is not widened by that: `prepareStock` (phase `letterheads`), `freezeStock` and `upgradeStock` refuse a caller who may write none of the mailboxes, also when a protection is why (lift the protection first); the phase `recheck` pages through `recheckScan` (every top mail, 200 per page, up to 25 pages per call while none is a candidate) and takes as candidates the mails whose original the page names over 16 MiB, so a cursor `recheck:<id>` moves on over a large stock (one of an earlier version goes on after that mail) |
| `placeWork` (as system, hook only) | from the filter hook | | see [hooks.md](hooks.md#placework) |
| `followMailbox` (as system, hook only) | from the hook | | see [hooks.md](hooks.md#followmailbox) |
| `settleClone` (as system, hook only) | from the hook | | `{id, placed}` for a cloned mail or attachment it settled, `{}` otherwise; see [hooks.md](hooks.md#settleclone) |
| `setup` (as system, hook only) | from the lifecycle hook | | `{linked: 0, created: 0, skipped: [], more, state?, report?, roomKinds, protectedRooms, pendingMailboxRooms, pendingChannels, cursorKey?}`: no call of another module; its only work over the stock is the phase `roomKinds` (from 0.22): the rooms of mailboxes without a room kind (filter `roomWithoutKind`) get `mail:mailbox` by an `update` as the carrier, at most 50 mailboxes per section, `roomKinds` the rooms given the kind, `protectedRooms` (from 0.23.1) the rooms passed over because they are protected against writing (lift the protection of mailbox rooms before the upgrade; `prepareStock` catches up once the protection is lifted, phase `roomKinds`, from 0.24.0), `more: true` with `state: {roomKinds: <cursor>, protectedRooms: <count so far>}` while some are left (only after progress), the kernel calling again with that `state`; the last section adds `report: {protectedRooms, hint?}` (from 0.24.0, kernel feature `hook-report`: the kernel logs it, and names it in the report of a sync run as a job, field `modules`), the rooms passed over in all sections and that `prepareStock` gives them their kind; the cursor key is made in the first section only; its only write is the tenant's `mail:CursorKey` when there is none, in the hook's own order (a transaction beside the activation cannot write into the module room the sync writes there; after asking first whether it can: the module room known, the carrier allowed to create the key there, the random source working; when not, nothing is written, `cursorKey: {error}` and the first sealed cursor makes it then, the activation going on) (the kernel runs it as one order within 10 s and holds the module back while it fails); `pendingMailboxRooms` true when a mailbox without a room and without a connection is left for `prepareStock`, `pendingChannels` when a mailbox with a room is no channel of `dms` yet (filter `channelToAdopt`, phase `channel` of `prepareStock`); see [hooks.md](hooks.md#setup) |

- `prepareStock` brings what earlier versions stored into the rooms, as `placeWork` and
  `followMailbox` would have, in the phases `folders` (open received mails stored under a
  localized or prefixed drafts or trash folder, `Entwürfe`, `INBOX.Drafts`, `INBOX/Drafts`,
  `Papierkorb`, `INBOX.Trash` and the like, get `Drafts` or `Trash`; they freeze like every
  folder), `mailboxRooms` (mailboxes without a room get one: linked to
  the room `createMailbox` made with it, or a new room below `mail`, moved there with `from` the
  room it lay in, never a work room; then adopted as channels),
  `channel` (mailboxes without `dms:Channel`, filter `withoutChannel`, become channels of `dms`
  through `dms:adoptChannel` with their room and ingest rooms; connection mailboxes adopted by
  earlier versions with two ingest rooms get `mail-private` alone, by the same call; a channel
  whose move to another room is not through yet (`formerRooms`) is adopted again with its room, so
  that `dms` goes on with the move, within the call's time budget: when `dms` has pages of the move
  left after progress, the call ends before that mailbox and `next` begins with it again; a mailbox
  whose move is left half done counts in `moving`, not in `done`, and documents the budget left
  unaligned are named in `alignLeft` (ids); what a call leaves of a move, `alignLeft` included,
  is finished by `dms:upgradeStock` (steps `movedDocuments` and `movedChannels`) or by
  `dms:alignRooms` with those ids, as an answer with `more` and only `alignLeft` left does not go
  on when called again; those without a room are skipped and counted), `mailboxes` (mailboxes the depositing drone reaches into
  `mail-work/imap-proposal`), `deniedMailboxes` (from 0.23.0: mailboxes the drone may not deposit
  in, filter `notDepositable`, out of `mail-work/imap-proposal`; from 0.25.1 `done` counts only a
  mailbox taken out, one that does not lie there counts in `passed`, so a run again is empty; so do
  the placing phases `mailboxes`, `smtp` and `deposits` for an object already in place), `rooms` (mails into the room of their mailbox and out of `mail`; those
  of connection mailboxes into their room and `mail-private`; at most 50 mails per call; the
  loose `dms` objects of their attachments follow them, see interfaces), `smtp` (mails in
  `reportable` into their work room), `ways` (`way` on deposits from their `access`), `depositRights` (from 0.23.0: queued deposits of
  mailboxes that may not be deposited in end as after `endDeposits`; `{phase, done, skipped,
  passed, failed, protected?, firstFailure?, next}`, a deposit the kernel refuses, such as one the drone holds
  locked, counts in `failed` and is tried again by the next run; from 0.26.1 a deposit of a mailbox
  the caller reads but `may` refuses to write because of a protection against writing counts in
  `protected`, answered only when above 0, instead of `skipped`) and `deposits`
  (queued deposits into the work room of their way), and last `recheck` (for each mail of
  `recheckStock` without a re-check: an open mail gets `mail:RecheckOrder`, a frozen one a
  `mail:Recheck`; a mail with one is passed over). The inbox and archive work of earlier versions
  becomes orders through `upgradeStock` and `convertStock`, not here. It handles at most `limit` objects of one
  phase per call. It never touches readers. Running it again changes nothing.
- Cursors of the stock runs: `prepareStock`, `freezeStock` and `upgradeStock` page through the
  stock as the carrier, so their position may be an object the caller cannot read. Such a
  cursor (`next`, `inbox.next`) is handed out sealed: `s1.` and the cursor encrypted and
  authenticated with a key of the tenant only the module reads (`mail:CursorKey`, made in the
  module room by the lifecycle hook `setup`; when that could not, or on a kernel that has not run
  it yet, by the first sealed cursor, a dry run or count included). Give it back as it is, to the same run and
  parameter; it does not show the object it names. A cursor naming no object (`"channel:"`) or
  one the caller reads is handed out as it is. A cursor given back is taken when it is sealed for
  this run and parameter, or plain and naming no object or one the caller reads; any other (sealed
  for another run or parameter, changed, or plain with an id the caller cannot read, whether that
  object exists or the id is made up) is `mail.bad_params` (`param` `after` or `inboxAfter`), so a made-up cursor cannot
  be used to look between objects the caller cannot read. A run begun before this version whose
  cursor names such an object starts again without `after`: the runs change nothing twice. The answers name no
  other object the caller cannot read either: `firstFailure` and the parameters of an error a run
  ends with leave such an object out, `alignLeft` names only documents the caller reads (the
  others counted in `alignLeftOthers`, also for `linkMailboxRoom`), an error a run ends with loses
  every parameter value or key naming such an object (also inside lists and objects, and the id
  of a `<phase>:<id>`), an object id in a text (description, hint) becomes `(hidden)`, and the
  description is then a neutral one, and the count of
  `freezeStock` puts a set of rooms whose first mail the caller does not read under `others`. So
  a mailbox administrator who reads only some mailboxes can run them; the counts (`skipped`)
  still cover the whole stock.
- Known limitation: attachments stored by earlier versions keep their own placement in the room
  they were created in, besides following their mail. The kernel's view does not show which
  placements of an object are its own, and a remove of a placement that is not would abort the
  order, so the module leaves them. A mail moved out of that room then still has attachments that
  lie there too, and whoever reads that room (for example a `mail:reader` assigned without a room,
  for `mail`) still reads them, also after the mail moved into a mailbox room or `mail-private`.
- Room alignment of `dms` (`dms:alignRooms`): after moving a mail, the loose objects of its
  attachments (page images, unpacked parts) follow it, as described under interfaces.

## Errors

Each error carries `error_id`, `description`, `params`, `hint` and `status`. Go by `error_id`;
the status groups them.

**`firstFailure`** of `upgradeStock` (`inbox`), `freezeStock` and `freezeReady` names the first
item a run passed over, as `{<key>, error, params?}` (`<key>` `id` or `mail`, `error` the kernel's
error id). It shows nothing the caller may not see: an item the caller cannot read is given as
`{<key>: null, error}`, without `params`; for one it can read, `params` keeps only `art`,
`current`, `expected`, `expires`, `field`, `limit`, `mode` and `op_index` of the kernel's
parameters, each only with a string, number or boolean value, and `id` when the caller can read
that object. The account holding a lock
(`holder`), and other objects of the error (`part`, `objects`), never show; `params` is left out
when nothing is left. `firstFailure` of `prepareStock` names its mailbox the same way: `mailbox`
is `null` when the caller cannot read it. The cursors of these runs (`next`, `inbox.next`) are
sealed when they name an object the caller cannot read, `alignLeft` names only documents it
reads, and an error a run ends with leaves out parameters naming objects it cannot read (see
*Cursors of the stock runs* under Rooms).

| Error | Status | When |
|---|---|---|
| `mail.bad_params` | 400 | a parameter is missing, of the wrong form, or an address cannot be used (`params.address`) |
| `mail.bad_direction` | 400 | from 0.27.0: `direction` of `import` or `addSource` is not `in` or `out` |
| `mail.bad_folder_use` | 400 | from 0.27.0: `folderUse` of `import` or `addSource` is none of `inbox`, `sent`, `drafts`, `trash`, `junk`, `archives`, `all`, `templates`, `outbox` |
| `mail.bad_origin` | 400 | from 0.27.0: `origin` of `import` or `addSource` is not 1 to 200 printable characters (missing at `addSource`) |
| `mail.bad_base64` | 400 | `base64` is not base64 |
| `mail.no_random` | 503 | `setup` or a stock run: the system's random source failed while the key of the sealed cursors was made; call again later |
| `mail.no_cursor_key` | 503 | a stock run: the key of the sealed cursors was made but cannot be read; call again later |
| `mail.unparsable` | 400 | a message the module built itself cannot be read back (not from `import`, which stores such a mail uncut) |
| `mail.too_many_parts` | 400 | over the limit of parts, attachments or forwarded objects |
| `mail.too_many_items` | 400 | `sendRendered`: more than 50 items or more than 2 097 152 bytes |
| `mail.item_too_large` | 400 | `sendRendered`: one item larger than 2 097 152 bytes (error of that item) |
| `mail.no_recipient` | 400 | no usable address in `to`, `cc`, `bcc`; from `sendJob` with `params.attempt` and `params.final: true` |
| `mail.no_sender` | 400 | no mailbox, or the mailbox has no sender address; from `sendJob` with `params.attempt` and `params.final: true` |
| `mail.compose_failed` | 400 | the message builder refused (`params.kind`: `Missing`, `Template`, `Content`, `Asset`, `Limit`, `Field`) |
| `mail.remote_image` | 400 | a remote image in a mail with a letterhead |
| `mail.bad_letterhead` | 400 | the letterhead cannot be read or used: also a series that is no letterhead, has no edition in force or is retired (`checkLetterheadSeries`) |
| `mail.bad_send_rate` | 400 | `sendRate` not a whole number from 1 to 600 |
| `mail.bad_send_window` | 400 | `sendWindow` not a whole number from 1 to 1000 |
| `mail.bad_bounce_wait` | 400 | `bounceWait` not a whole number from 1 to 365 |
| `mail.kernel_too_old` | 400 | the kernel cannot do what the operation needs, for example it reports no `_version` of a mailbox (`createConnectionMailbox` when it repairs or takes over a mailbox, `sendRendered`); `import` of an uncut mail when the kernel reports no `sha256` of the stored original, so that the duplicate check of stage 1 cannot run |
| `mail.upload` | 400 | a host without upload handles (not the shipped component) |
| `mail.unknown_operation` | 400 | no such operation |
| `mail.order_result` | 400 | the kernel did not report a created object |
| `mail.no_room` | 400 | a room of the module is not known (the module was not synced) |
| `mail.no_call` | 400 | a host that offers no calls of other modules' operations (not raised by the shipped component) |
| `mail.duplicate` | 409 | the same mail (or campaign key) is already in the room; `params.existing` (only the id) |
| `mail.mailbox_exists` | 409 | a mailbox with this server and account exists; `params.existing` |
| `mail.not_a_draft` | 409 | the mail is neither a draft nor failed; a letterhead linked to a non-draft |
| `mail.not_clonable` | 409 | a clone (`clonedFrom`) of a mail that is no ordinary draft, or of an attachment of one: `params.id` (the source), `params.reason` (`frozen`, `received`, `sent`, `held`, `campaign`, `deposit`, `original`, `built`, `unreadable`) |
| `mail.not_queued` | 409 | a report, job or `cancelSend` for a mail that is not queued |
| `mail.not_waiting` | 409 | a report for an object that no longer waits or does not lie in the work room |
| `mail.not_cut` | 409 | `reply` or `forward` on a mail still waiting for the cutting drone |
| `mail.cut_failed` | 409 | a report for a mail whose cut has failed for good (`retryCut` opens it again) |
| `mail.cut_out_of_order` | 409 | a group of `cutMail` that is not the next one |
| `mail.cut_stale_round` | 409 | a report of an earlier round of the cut |
| `mail.recheck_failed` | 409 | a job or report for a re-check that failed under an earlier version |
| `mail.report_to_kernel` | 409 | `failCut` with `failed` or `retry`: report the failed attempt to the kernel (`fail` on `mail:CutRecord`); `recordAttempt` with `not_sent` after 20 repeats in a row: report the attempt as `retry` and to the kernel (`fail` on `mail:SendOrder`) |
| `mail.cut_blocked` | 409 | `failCut` with `restart` while a live reference of another module points at a part stored so far, which the restart would delete: `params.blocked` (`[{type, field}]`, the kinds of reference the module's carrier can read, no ids), `params.count` (the parts held), `params.hidden` (`true` when the kernel holds back a holder the carrier cannot read: a task or a person's own setting), `params.hiddenSettings` (`true` when one of those is a person's own setting). Every restart of rendered parts answering `hidden` with an empty `blocked` means `dms` is older than 0.7.0-alpha.20 (the hint says so). A `lock.held` of the kernel (someone holds the holder of a weak link locked, a renderer its record of the document, say) is passed on as it is and is passing: report the restart again later. Not counted: the module's own references (released by the delete) and weak references, which the kernel never names (the records `dms` keeps of a document, `dms:RenderRecord.document`, `dms:UnpackRecord.document`, `dms:Image.of`, `dms:Document.containerOf`, weak from `dms` 0.7.0-alpha.20). Nothing is written, the cut record stays as it is. Release the reference, then restart again |
| `mail.too_many_restarts` | 409 | `failCut` with `restart` after three restarts without a finished cut: report the failed attempt to the kernel |
| `mail.ambiguous_mailbox` | 409 | the object points to more than one target at an end that holds one (`params` `{id, end}`): within one order the kernel checks the number of targets only when the order ends, so `send`, `cancelSend`, `withdrawSending`, `resolveUnclear`, `depositPreview`, `deposit`, `addSource` and `retryCut` refuse a mail that points to two mailboxes in the middle of it. End that order first, then call again |
| `mail.not_sent` | 409 | `recordDeliveryEvent` for a mail that was not sent |
| `mail.room_unknown` | 409 | `recordDeliveryEvent` for a frozen mail whose room cannot be told (the event has no place) |
| `mail.no_progress` | 409 | `addTnefParts` with `partial` and no new part and no new body: report that attempt with the kernel's `fail` on `mail:TnefOrder` |
| `mail.imported` | 409 | an order to send attached to a received mail (one carrying `mail:Imported`): forward it, or make a new draft of it (`checkSending`) |
| `mail.deposit_queued` | 409 | `send` of a draft queued for the drafts folder |
| `mail.content_changed` | 409 | the original changed since the job |
| `mail.header_mismatch` | 409 | `compose` with `original`: the first `From` address, `To` or `Cc` of the original do not match the mailbox and the parameters, or it has a `Bcc` header (`params` `{header, expected, got}`); or one of `From`, `Sender`, `To`, `Cc`, `Bcc`, `Date`, `Message-ID` occurs more than once (`params` `{header, count}`) |
| `mail.attachment_changed` | 409 | `sendRendered`: an attachment's content or media type is not the `sha256` or `mediaType` given; `params` `{attachment, expected: {sha256, mediaType}, found: {sha256, mediaType}}` |
| `mail.room_shared` | 409 | another mailbox lies in the room |
| `mail.own_mailbox_unseated` | 409 | `createOwnMailbox`: an own mailbox of an earlier version with the same address (its room below `mail-private`), which the caller reads, has nobody on its seat `owner` yet (between the upgrade to 0.22 and the operator's seating); `params`: `mailbox`, `room`, `account`, `hint` (ask the operator to seat the mailbox's owner) |
| `mail.room_kind` | 422 | the room a mailbox points to is not of the room kind `mail:mailbox` (a room made before 0.22 that the upgrade did not give the kind); `params`: `room`, `kind` |
| `mail.deposit_busy` | 409 | the draft has a queued or deposited deposit |
| `mail.preview_stale` | 409 | fingerprint, confirmation age (7 days), target or connection sign-in changed |
| `mail.not_confirmed` | 409 | `deposit` before `confirmDeposit` |
| `mail.not_deposit_queued` | 409 | a deposit report or `beginDeposit` for a deposit that is not queued (for one reported `unclear`, any report but `deposited`) |
| `mail.connection_not_ready` | 409 | the mailbox connection is not connected |
| `mail.campaign_not_released` | 409 | the mailing has a `status` other than `approved` (without `status` no approval is asked; `compose` with `original` never asks it), does not name the caller, is a mailing of another mailbox, or cannot be read |
| `mail.campaign_cancelled` | 409 | `sendRendered` into a cancelled campaign, or `send` of a failed mail of one; `sendJob` for a queued mail of one (the drone drops it without a report) |
| `mail.campaign_in_use` | 409 | `deleteCampaign` while open (neither frozen nor cancelled) mails of the campaign are left (sent ones until they are frozen); `params.open`, `params.sent`, `params.failed`, `params.until` (end of the last waiting period; still always `null`, although sent mails now wait for bounces before they freeze), `params.more` |
| `mail.campaign_paused` | 409 | `sendJob` for a mail of a paused campaign; the drone releases its lock and reports nothing (no attempt counted). For a mail queued by an earlier version: `sent` with `retry` and `errorId: "mail.campaign_paused"` (or an `error` starting with it) (it leaves the window, no attempt counted), `params.retryAfter` |
| `mail.campaign_busy` | 409 | the campaign was created by another call at the same moment; call again |
| `mail.not_a_mailbox` | 404 | no mailbox the caller can read |
| `mail.not_a_mail` | 404 | no mail the caller can read (or, for `send` and deposits, may write) |
| `mail.not_dispatcher` | 404 | the caller of `sent` cannot read the mail or may not report on it (no `mail:Report` in the work room); the caller of `sendJob`, `beginAttempt` or `recordAttempt` has no `write` on the mail's order |
| `mail.stale_attempt` | 409 | `beginAttempt` or `recordAttempt` under another number than the attempt the order waits for (`params.expected`) |
| `mail.send_started` | 409 | `withdrawSending` while the drone began an attempt |
| `mail.send_unclear` | 409 | `withdrawSending` while the last attempt was unclear (the mail may have gone out): decide with `resolveUnclear` |
| `mail.failure_open` | 409 | `withdrawSending` while the kernel's failure of the order hangs |
| `mail.not_unclear` | 409 | `resolveUnclear` for a mail whose sending is not unclear |
| `mail.already_sent` | 409 | an order attached to a mail that was sent (`checkSending`) |
| `mail.send_log_missing` | 422 | an order detached without an outcome in the send log (`checkSending`) |
| `mail.not_readable` | 404 | a document given to `compose` or `sendRendered` cannot be read |
| `mail.not_archiver` | 404 | the caller may not lock the archive order or the open archive PDF (no `write@mail:ArchiveOrder` or `write@mail:ArchivePdf`) |
| `mail.not_mailbox_admin` | 404 | the caller of `linkMailboxRoom` or `retryCut` may not write the mailbox (from 0.26.1 `room.protected` instead where a protection against writing is why, to a caller who reads the mailbox, for `retryCut` the mail as well) |
| `mail.room_unreadable` | 404 | the caller of `linkMailboxRoom` cannot read the room the mailbox lies in |
| `mail.not_tnef_worker` | 404 | the caller may not lock the TNEF attachment's order (`write@mail:TnefOrder`) |
| `mail.not_depositor` | 404 | the caller is not the depositing drone (no `mail:Report` in the work room; `depositJob`: cannot read the deposit; `beginDeposit`: no right to lock it, `write@mail:Deposit`) |
| `mail.not_importer` | 404 | the caller of `import` reads the mailbox but may not deliver into it (`dms:mayIngest`, or for a mailbox not adopted yet create mails and attachments at it); the caller of `attachArchivePdf` or `addSource` may not create mails at the mail |
| `dms.channel_paused` | 409 | `import` into a mailbox whose channel is `paused` (class `wait`) |
| `dms.channel_retired` | 409 | `import` into a mailbox whose channel is `retired` (class `stop`) |
| `mail.mailbox_retired` | 409 | `send`, `sendRendered` or `sendJob` from a mailbox whose channel is `retired` |
| `rights.denied` | 404 | the caller of `createConnectionMailbox` may not read the connection or create a mailbox in its room; the caller of `createOwnMailbox` lacks `create@mail:OwnMailbox` at `mail` (profile `mailboxUser`) |
| `mail.connection_unavailable` | 404 | the mailbox connection cannot be read |
| `mail.connection_unplaced` | 422 | `createConnectionMailbox`: the connection lies in no room of its own or in more than one (`placements` with `origin` `own`; an explicit `place` counts as well); `params` `{connection, hint}`. Class `stop`: calling again does not help until the connection lies in exactly one room of its own |
| `mail.forward_unreadable` | 404 | an object to forward cannot be read or holds no file |
| `mail.not_sender` | 404 | the caller may not send from the mailbox (`create@mail:SendRight` at its room), or may not create mails in its room |
| `mail.not_campaign_dispatcher` | 404 | the caller of `cancelCampaign` is not the dispatcher and neither the mailing nor its campaign is cancelled; the caller of `pauseCampaign`, `resumeCampaign` or `deleteCampaign` is neither the dispatcher nor a sender of the mailbox (for `cancelCampaign` and `deleteCampaign` nor the mailing module's carrier, `create@mail:CampaignWrite` at the mailbox's room) |
| `mail.not_cutter` | 404 | the caller of `cutMail` or `failCut` may not write the mail's `mail:CutRecord`, or the caller of `recheckJob` or `recheckMail` the `mail:RecheckOrder` or `mail:Recheck` (not the cutting drone, profile `mail:cutter`) |
| `mail.too_large` | 422 | over 16 MiB where no upload of any size is taken (`base64` in `import`, a draft or attachment to send) |
| `mail.no_content` | 422 | an object without content where one is needed (also `recheckJob` for a mail without an original); carries `params.final: true`: the same call never succeeds, report the attempt as final |
| `mail.cut_incomplete` | 422 | the last group of `cutMail`: the stored parts do not match `totals` |
| `mail.cut_too_large` | 422 | the texts of one `cutMail` report are larger than 32 MiB |
| `mail.part_mismatch` | 422 | a part of `cutMail` differs from its declared `size` or `sha256` |
| `mail.not_a_pdf` | 422 | the upload is not a PDF |
| `mail.no_room_of_its_own` | 422 | the room was not made with the mailbox (nor by the module after it), or is the module room; or a second room linked beside the one the mailbox points to |
| `mail.too_many_mailboxes` | 422 | more than 5000 mailboxes: the room check cannot finish |
| `mail.no_attach` | 422 | `mail:Mailbox` attached to an existing object |
| `mail.not_tnef` | 422 | not a TNEF attachment of a mail (also one that points to more than one mail) |
| `mail.tnef_fields` | 422 | the TNEF state or parts changed by someone who may not write the mail |
| `mail.attachment_fixed` | 422 | an attachment unlinked from its mail, or linked to another mail while it has one |
| `mail.no_drafts_folder` | 422 | no drafts folder recorded at the mailbox |
| `mail.folder_mismatch` | 422 | `draftsFolderFound` with another folder than `draftsFolder` |
| `mail.deposit_fixed` | 422 | a deposit written or relinked outside the operations |
| `mail.connection_mismatch` | 422 | the connection's address differs from the mailbox account |
| `mail.mailbox_access` | 422 | a connection mailbox without `access` `davmail` or with `credentialRef` |
| `mail.mailbox_outside_module` | (not raised) | only in `firstFailure` of the phase `mailboxRooms` of `prepareStock`: a mailbox outside `mail` (`reason` `outside_module_room`) |
| `mail.would_be_refused` | (not raised) | only in `firstFailure` of `freezeStock {dryRun: true}`: a mail a run would pass over because the carrier lacks a right (`firstFailure.params.art`, and `firstFailure.params.id` when the caller can read that object) |
| `mail.channel_not_adoptable` | (not raised) | only in `firstFailure` of the phases `mailboxRooms` and `channel` of `prepareStock`: a mailbox `dms:adoptChannel` would refuse (`reason`) |
| `mail.connection_fixed` | 422 | `connection` written by someone other than the module |
| `mail.module_only` | 422 | an attribute only the module writes (also `queueSeq` of a mailbox, `waitsFor`, `archive`); a change of a protected mail beyond its folder, flags and attachable types (a received or sent mail until it is frozen, a campaign mail for anyone but the mailing module's carrier, a mail with an order to send or uncut), with its attachments and nested mails; deleting a received or sent mail; a write to an order, an archive task, `mail:Imported`, a delivery event or a source; a schedule operation called by anyone but the carrier |
| `mail.cannot_freeze` | 422 | `import` into a room in which the module's carrier may not freeze (in every folder); in `recordAttempt` and `sent` only a warning (the report is recorded, the mail stays open) |
| `mail.not_failed` | 409 | `retryCut` for a cut that has not failed |
| `mail.bad_archive_ref` | 422 | an archive PDF with both or neither of `source` and `mail` |
| `mail.no_smtp` | 422 | `send` or `sendRendered` from a mailbox without `smtpServer`; from `sendJob` with `params.attempt` and `params.final: true` |
| `mail.no_deposit_way` | 422 | `deposit` of a deposit no way module deposits (for example `access` `graph`); from 0.23.0 also `depositPreview`, `deposit` and `beginDeposit` for a mailbox with `access` `imap-oauth`, or an IMAP password without `depositWithPassword: true` (`reason` `oauth` or `password`) |
| `mail.bad_parent` | 422 | `createMailbox` with a `parent` outside `mail` |
| `room.protected` | 403 | from 0.23.0 (kernel 0.13.0-beta.6; from 0.24.0 with kernel 0.13.0-beta.7 403 on every path, through module operations and for `fail` under a protection as well): where the module's own check of a right refused a caller who reads the object, and the object is write-protected (its `protectedBy`, from 0.24.0: none of its own placements lies outside a protected area) or a room of the object (for `import` and `addSource` the room the mailbox's mails go to, for `linkMailboxRoom` the rooms the mailbox lies in, the module's work rooms left out, and the room it points to, for `retryCut` as for `linkMailboxRoom` (from 0.26.1, to a caller who reads the mail and its mailbox), for `createMailbox` the `parent`, for a report of a drone its work room) is protected against writing; `params` `{room, art, id, hint}` (`room` the protecting room, `art` as the kernel names it; not the kernel's `type`, `op_index`); for a room of the module's own the protection is read as the carrier when the caller cannot ask about it; transient: report again later, never redo the work outside (see [interfaces.md](interfaces.md#what-an-importer-does-with-each-answer-of-import)) |

Kernel errors pass through unchanged, for example `rights.denied`, `object.not_found`,
`room.unknown`, `upload.not_found`, `upload.consumed`, `integrity.not_unique`, `version.changed`,
`lock.held`. Since kernel 0.13.0-alpha.2 an object the caller cannot read is `object.not_found`
before any other check of an order (also where `rights.denied`, `type.already_attached` or
`park.write_reserved` came before), and a refusal at a room the caller cannot read is
`room.unknown`.

## Planned

Not built yet: spam handling. Built: `import` records the first origin of a mail in `mail:Imported`
(`importedVia`), further origins are `mail:Source` objects added by `addSource`.
