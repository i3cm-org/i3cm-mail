# Operations

Every operation is called as `POST /v1/modules/mail/ops/<op>` with a JSON body and runs in the
caller's identity: everything it reads or writes is checked against the caller's rights, and
what the caller cannot read does not exist for it. Operations marked **as system** write some
steps as the module's carrier `system` (profile `keeper`), always after their own check of the
caller. Hooks are operations too; they are described in [hooks.md](hooks.md).

`?` marks an optional parameter. Ids are object ids. Upload handles (`upl_…`) are completed uploads
of the caller (`POST /v1/uploads`); a handle used as content is used up. One read of content or of
an upload is at most 16 MiB.

## Mailboxes

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `createMailbox` (as system) | `name`, `server`, `account`, `credentialRef?`, `description?`, `readers?` (ids, at most 200), `parent?` (room id; default the module room `mail`), `smtpServer?`, `smtpSecurity?`, `smtpAccount?`, `smtpCredentialRef?`, `sendFrom?`, `appendSent?` | create on `mail:Mailbox` (profile `mailboxAdmin`); a mailbox with the same `server` and `account` that the caller reads is refused | `{mailbox, room}`: a room named like the mailbox below `parent`, the mailbox in it and pointing to it |
| `linkMailboxRoom` (as system) | `id` (a mailbox created before module 0.7) | write on the mailbox | `{mailbox, room}`: the mailbox points to the room it lies in; an earlier link is ended |
| `createConnectionMailbox` (as system) | `connection` (id of a mailbox connection) | the caller reads the connection, which is connected and has an address; the caller may create deposits in the new mailbox's room (profile `depositor`) | `{mailbox, room, created: true, reader}`; `{mailbox, created: false}` for the existing one; `{mailbox, created: false, adopted: true}` when a mailbox of the same address was taken over |
| `checkMailboxRoom` | `id` | the caller reads the mailbox | `{}`; also a hook, see [hooks.md](hooks.md#checkmailboxroom) |

## Import

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `import` | `mailbox` or `room` (one of them); `upload` or `base64` (one of them; the original); `stripped?` and `parts?` for mails over 16 MiB; `filename?` (default `mail.eml`), `receivedAt?` (RFC 3339), `folder?`, `flags?` (strings, at most 500) | create on `mail:Mail`, `mail:MailAttachment` and `dms:Document` in the target room (profile `importer`); the caller reads the mailbox | `{mail, attachments, embedded, duplicateOf, warnings}` |

- Mails over 16 MiB: `upload` is the complete original (stored, not read), `stripped` a copy with
  the large bodies left empty (parsed), `parts` `[{part, upload, size, sha256}]` the decoded large
  parts by MIME path (as IMAP `BODYSTRUCTURE`), at most 100. Delete the stripped upload afterwards.
- A message without `Received` and `Date` needs `receivedAt` (`mail.no_date`).
- Limits: 100 objects and 20 nested mails per import, nesting depth 3, fewer than 400 MIME parts.
- Duplicates: the same key in the same room is `mail.duplicate` (`params.existing` names the
  stored mail); two imports at the same moment may give the kernel's `409 integrity.not_unique`;
  treat it as a duplicate. In another room the new mail gets `duplicateOf`.
- Warnings: `mail.cid_unresolved`, `mail.html_not_rendered`, `mail.depth_exceeded`.

## Drafts and messages

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `draft` | `mailbox`, `to?`, `cc?`, `bcc?` (plain addresses, at least one, at most 100 together), `replyTo?`, `fromName?`, `subject?`, `markdown?`, `answering?` (id of the mail answered), `attachments?` (`[{upload, filename?, mediaType}]`, at most 50) | reads the mailbox; the rights of `importer` | `{mail, attachments}`: a draft in the mailbox room, folder `Drafts` |
| `reply` | `id` (a mail) | reads the mail | `{to, subject, inReplyTo, references, markdown, eml, warnings}`; writes nothing |
| `forward` | `id` (a mail), `to?`, `cc?`, `bcc?` (at least one), `mailbox?` (default the mail's), `subjectPrefix?` (default `Fwd: `, at most 20 characters), `additionalText?` (`{md}`, `{txt}` or `{html}`), `asAttachment?` (default false) | reads the mail and each attachment forwarded; the rights `draft` needs | `{mail, forwarded}`: a new draft |
| `compose` | `mailbox`, `to?`, `cc?`, `bcc?` (at least one, at most 100 together), `replyTo?`, `fromName?`, `subject?`, `markdown?`, `inReplyTo?`, `references?`, `attachments?` (`[{document, filename?}]` or `[{upload, filename?, mediaType}]`, at most 50) | reads the mailbox (profile `mailboxUser` is enough) and each document | `{eml, rcpt, from, messageId, contentHash}`; stores nothing |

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
| `send` (as system) | `id` (a draft, or a mail whose sending failed) | write on the mail (profile `clerk`); each object in `forwarded` is read in the caller's identity | `{mail, messageId, contentHash, sendStatus: "queued", inWindow, warnings}` |
| `sendRendered` (as system) | `mailbox`, `replyTo?`, `fromName?`, `headers?` (`[[name, value]]`, at most 20; at most 5 more per item), `campaign?` (id of a mailing), `attachments?` (document ids, at most 50), `items` (at most 50 of `{key?, to, cc?, bcc?, subject, headers?, parts: {text, html?, images?}}`) | reads the mailbox; may create `mail:Mail` beside it; with `campaign`, the mailing is `approved` and names the caller as `dispatcher` | `{results}`: per item `{id, messageId}`, `{id, messageId, existing: true, sendStatus}` or `{error}` |
| `cancelCampaign` (as system) | `mailbox`, `campaign` | may create `mail:Mail` beside the mailbox; and is the mailing's `dispatcher`, or the mailing is `cancelled` | `{cancelled, more}`; at most 50 mails per call, repeat while `more` |
| `sendJob` | `id` (a queued mail) | reads the mail | `{eml, rcpt, mailbox, messageId, sendRate, copy?}`; reads only |
| `sent` (as system) | `id`, `status` (`sent` or `done`, `failed`, `retry`), `error?`, `smtpResponse?`, `at?` (RFC 3339) | reads the mail and may write it (profile `dispatcher` while it is `reportable`; `clerk` as well); writes expecting the version checked | `{mail, sendStatus, sendAttempts}` |

- `send` builds the message as described in [architecture.md](../architecture.md#send), checks the
  recipients again (at most 100), fixes `recipients` as the envelope and queues the mail. A failed
  mail of `sendRendered` is queued again unchanged. Attachments and forwarded objects together:
  at most 50. Message size: at most 16 MiB.
- `sendRendered` checks and builds every item first; an item that fails gets `{error}` and is left
  out. All other mails are then created in one order; a refusal of the kernel fails the whole
  call. Item `key`: printable ASCII without quotes, at most 200 characters, required with
  `campaign`. An item over 2 097 152 bytes (base64 lengths of text, HTML, images and the call's
  attachments) is `mail.item_too_large`; all items together over that size fail the call with
  `mail.too_many_items`. Item images: `{cid, filename, mediaType, data}` (base64), at most 100, no
  SVG.
- `sent`: `retry` keeps the mail queued and sets `retryAfter` 1, 5, 15, then 60 minutes ahead;
  `sent` sets `sentAt` and removes the letterhead reference; `failed` ends the sending (`send` again
  builds a new message). A mail cancelled while the drone held it takes only `sent`.

## Deposit

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `depositPreview` (as system) | `id` (a draft) | write on the draft; over a connection, reads the connection | `{mail, deposit, mailbox, server, account, access, folder, from, replyTo, to, cc, bcc, subject, attachments, size, messageId, fingerprint, letterheadName, warnings}` |
| `confirmDeposit` (as system) | `id` (the draft), `fingerprint` | write on the draft (a person's or an agent's account); over a connection, reads it and it is still on the previewed sign-in | `{mail, deposit, depositStatus: "confirmed", confirmedBy, confirmedAt}` |
| `deposit` (as system) | `id` (the draft), `fingerprint` | write on the draft; confirmed within 7 days; mailbox target unchanged | `{mail, deposit, depositStatus: "queued"}` |
| `depositJob` | `id` (a queued deposit) | reads the deposit | `{eml, target, mailbox, depositId, messageId, flags, fingerprint}` (plus `confirmedBy`, `confirmedAt`); reads only |
| `deposited` (as system) | `id` (the deposit), `status` (`deposited`, `retry`, `failed`), `folder` (required for `deposited`), `uid?`, `uidValidity?`, `error?` (`{class, code}`), `retryAfter?` (seconds), `at?` | write on the queued deposit (profile `depositor`) | `{deposit, depositStatus, depositAttempts, folderMismatch}` |
| `draftsFolderFound` (as system) | `mailbox`, `name`, `uidValidity` | reads the mailbox; may create deposits in its room (profile `depositor`) | `{mailbox, draftsFolderName, draftsUidValidity, draftsResolvedAt}` |

- The preview needs the drafts folder recorded at the mailbox. A mailbox with `connection` needs
  `access` `davmail` and no `credentialRef`.
- `deposited`: `retry` waits 1, 5, 15, then 60 minutes (or the drone's `retryAfter` when longer, at
  most a day); from the 8th report the deposit fails. A `retry` of error class `pending` uses up no
  attempt for 30 minutes. A folder or UIDVALIDITY other than the target's makes it `failed` and
  clears the recorded folder at the mailbox.

## Archive PDF and TNEF

| Operation | Parameters | Rights checked | Result |
|---|---|---|---|
| `archiveJob` | `id` (a mail) | reads the mail | `{worker: "archive-pdf", task: {}, inputs: [{name: "eml", object, sha256}]}`; reads only |
| `storeArchivePdf` (as system) | `id`, `status: "done"`, `upload` (the PDF), `mediaType?`, `filename?` (default `archive.pdf`), `sha256?` (from the job), `tool?`, `toolVersion?`, `pdfA?`, `pages?`, `warnings?`, `metrics?`, `note?` (ignored) | write on the mail (profile `archiver` while the mail waits; `clerk` as well) | `{mail, archivePdf, replaced}` |
| `failArchivePdf` (as system) | `id`, `status` (`failed`, `retry`), `errorId?`, `description?`, `error?`, `hint?` (ignored) | the mail still waits; write on it | `{mail, archiveTries, waiting}` |
| `tnefJob` (as system) | `id` (a TNEF attachment) | reads the attachment | `{worker: "tnef", task: {}, inputs: [{name: "tnef", object, sha256}]}`; reads only |
| `addTnefParts` (as system) | `id`, `status: "done"`, `sha256`, `outcome` (`ok`, `partial`, `skipped`), `parts` (at most 100 of `{upload, filename, mediaType?, size?, sha256}`), `body?` (`{md}`), `note?`, `toolVersion?` (ignored) | write on the attachment (profile `tnefReader` while it waits; whoever writes the mail as well) | `{id, mail, parts, skipped, outcome, bodyToMail, rearchive, dropped}` |
| `failTnef` (as system) | `id`, `status` (`failed`, `retry`), `errorId?`, `description?`, `error?`, `hint?` (ignored) | as `addTnefParts` | `{id, tnefTries, waiting}` |

- `storeArchivePdf` checks that the upload starts with `%PDF-`, replaces an earlier archive PDF,
  sets `archivePdfAt` and clears the tries. The carrier assigns the caller's upload, which needs
  kernel 0.11.1 or later (`mail.kernel_too_old` otherwise; the worker then releases the mail without
  a report).
- `failArchivePdf` and `failTnef`: `retry` waits 1 minute after the first try and 5 after the
  second; `failed` or the third try ends the tries.
- `addTnefParts` skips a part with the same file name and SHA-256 as one already there; a mail gets
  parts only up to 100 attachments in all (the rest counted in `dropped`). `body.md` becomes the text
  of the TNEF attachment, and of the mail when it has no body. When the mail had an archive PDF and
  gains parts, it is archived again (`rearchive`).
- Reports write expecting the version they checked: of two workers reporting the same object, the
  second gets `version.changed`. `lock.held`, `version.changed` and `order.retry` are not tries.

## Errors

Each error carries `error_id`, `description`, `params`, `hint` and `status`. Go by `error_id`;
the status groups them.

| Error | Status | When |
|---|---|---|
| `mail.bad_params` | 400 | a parameter is missing, of the wrong form, or an address cannot be used (`params.address`) |
| `mail.bad_base64` | 400 | `base64` is not base64 |
| `mail.unparsable` | 400 | the message cannot be read |
| `mail.no_date` | 400 | no `Received`, no `Date` and no `receivedAt` |
| `mail.too_many_parts` | 400 | over the limit of parts, attachments or forwarded objects |
| `mail.too_many_items` | 400 | `sendRendered`: more than 50 items or more than 2 097 152 bytes |
| `mail.item_too_large` | 400 | `sendRendered`: one item larger than 2 097 152 bytes (error of that item) |
| `mail.no_recipient` | 400 | no usable address in `to`, `cc`, `bcc` |
| `mail.no_sender` | 400 | no mailbox, or the mailbox has no sender address |
| `mail.compose_failed` | 400 | the message builder refused (`params.kind`: `Missing`, `Template`, `Content`, `Asset`, `Limit`, `Field`) |
| `mail.remote_image` | 400 | a remote image in a mail with a letterhead |
| `mail.bad_letterhead` | 400 | the letterhead cannot be read or used |
| `mail.bad_send_rate` | 400 | `sendRate` not a whole number from 1 to 600 |
| `mail.bad_send_window` | 400 | `sendWindow` not a whole number from 1 to 1000 |
| `mail.kernel_too_old` | 400 | the kernel cannot do what the operation needs |
| `mail.upload` | 400 | a host without upload handles (not the shipped component) |
| `mail.unknown_operation` | 400 | no such operation |
| `mail.order_result` | 400 | the kernel did not report a created object |
| `mail.duplicate` | 409 | the same mail (or campaign key) is already in the room; `params.existing` |
| `mail.mailbox_exists` | 409 | a mailbox with this server and account exists; `params.existing` |
| `mail.not_a_draft` | 409 | the mail is neither a draft nor failed; a letterhead linked to a non-draft |
| `mail.not_queued` | 409 | a report or job for a mail that is not queued |
| `mail.not_waiting` | 409 | a report for a mail or attachment that no longer waits |
| `mail.content_changed` | 409 | the original changed since the job |
| `mail.room_shared` | 409 | another mailbox lies in the room |
| `mail.deposit_busy` | 409 | the draft has a queued or deposited deposit |
| `mail.preview_stale` | 409 | fingerprint, confirmation age (7 days), target or connection sign-in changed |
| `mail.not_confirmed` | 409 | `deposit` before `confirmDeposit` |
| `mail.not_deposit_queued` | 409 | a deposit report for a deposit that is not queued |
| `mail.connection_not_ready` | 409 | the mailbox connection is not connected |
| `mail.campaign_not_released` | 409 | the mailing is not approved, does not name the caller, or cannot be read |
| `mail.not_a_mailbox` | 404 | no mailbox the caller can read |
| `mail.not_a_mail` | 404 | no mail the caller can read (or, for `send` and deposits, may write) |
| `mail.not_dispatcher` | 404 | the caller of `sent` cannot read or may not write the queued mail |
| `mail.not_readable` | 404 | a document given to `compose` or `sendRendered` cannot be read |
| `mail.not_archiver` | 404 | the caller may not write the mail it reports on |
| `mail.not_mailbox_admin` | 404 | the caller of `linkMailboxRoom` may not write the mailbox |
| `mail.not_tnef_worker` | 404 | the caller may not write the TNEF attachment |
| `mail.not_depositor` | 404 | the caller is not the depositing drone |
| `mail.connection_unavailable` | 404 | the mailbox connection cannot be read |
| `mail.forward_unreadable` | 404 | an object to forward cannot be read or holds no file |
| `mail.not_sender` | 404 | the caller may not create mails in the mailbox's room |
| `mail.not_campaign_dispatcher` | 404 | the caller of `cancelCampaign` is not the dispatcher and the mailing is not cancelled |
| `mail.too_large` | 422 | over 16 MiB |
| `mail.no_content` | 422 | an object without content where one is needed |
| `mail.not_a_pdf` | 422 | the upload is not a PDF |
| `mail.no_room_of_its_own` | 422 | the room was not made with the mailbox, or is the module room |
| `mail.too_many_mailboxes` | 422 | more than 5000 mailboxes: the room check cannot finish |
| `mail.no_attach` | 422 | `mail:Mailbox` attached to an existing object |
| `mail.not_tnef` | 422 | not a TNEF attachment of a mail |
| `mail.tnef_fields` | 422 | the TNEF state or parts changed by someone who may not write the mail |
| `mail.attachment_fixed` | 422 | an attachment unlinked from its mail |
| `mail.no_drafts_folder` | 422 | no drafts folder recorded at the mailbox |
| `mail.folder_mismatch` | 422 | `draftsFolderFound` with another folder than `draftsFolder` |
| `mail.deposit_fixed` | 422 | a deposit written or relinked outside the operations |
| `mail.connection_mismatch` | 422 | the connection's address differs from the mailbox account |
| `mail.mailbox_access` | 422 | a connection mailbox without `access` `davmail` or with `credentialRef` |
| `mail.connection_fixed` | 422 | `connection` written by someone other than the module |
| `mail.module_only` | 422 | an attribute only the module writes, or a change of a queued mail |

Kernel errors pass through unchanged, for example `rights.denied`, `upload.not_found`,
`upload.consumed`, `integrity.not_unique`, `version.changed`, `lock.held`.

## Planned (kernel 0.12)

Not built yet: `cancelSend {id}` (a queued mail back to `failed`), `retryArchive {id}`,
`freezeStock {limit?, after?}`, and an operation appending an origin to a mail's `sources`;
`import` answering `frozen` and `waiting`; new errors such as `mail.no_smtp`, `mail.bad_parent`,
`mail.cannot_freeze`, `mail.not_frozen`, `mail.deposit_queued`, `mail.no_deposit_way`. The job
operations of the archiving worker will take a task or a mail as `id`.
