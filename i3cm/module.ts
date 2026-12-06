import type { CarrierDef, FilterDef, HookDef, OperationDef, ProfileDef } from "@i3cm/lib";

/** The mail module. Mails and attachments are documents of `dms`, so it requires that module. Not mandatory. */
export const module = { name: "mail", requires: ["base", "dms"] };
export const rooms: string[] = ["mail"];

// Every right on mails names `dms:Document` as well: a right on `mail:Mail` does not cover the
// inherited document part of a mail. The write rights of `dispatcher`, `archiver`, `tnefReader`
// and `keeper` on `mail:Mail` are the exception: `sent`, `storeArchivePdf` and `failArchivePdf`
// change only attributes of `mail:Mail` itself, and `tnefReader` writes only attributes of
// `mail:MailAttachment` (through `addTnefParts` and `failTnef`); `keeper` names `dms:Document` for
// the parts and texts of TNEF attachments.
export const profiles: ProfileDef[] = [
  /** Reads all mailboxes, mails and attachments below the module room. */
  { name: "reader", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document", "mail:Deposit"], room: "mail" } ] },
  /**
   * Reads what lies in the room of a mailbox that names the account or one of its groups in
   * `readers`: the mailbox, its mails, attachments and archive PDFs, and objects of other modules
   * put there. A mail moved out of the room is no longer read this way.
   */
  { name: "mailboxReader", rights: [
    { sign: "+", art: ["read"], types: ["*"], room: "root", when: "_room.roomMailbox.readers = %me" },
    // mailboxes created before they pointed to their room (until `linkMailboxRoom`): by the
    // mailbox reference as before; attachments follow their mail (@inheritsRights)
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "root", when: "readers = %me and room.empty()" },
    { sign: "+", art: ["read"], types: ["mail:Mail", "dms:Document"], room: "root", when: "mailbox.readers = %me and mailbox.room.empty()" } ] },
  /** For importers: reads and creates mails; changes and deletes nothing. */
  { name: "importer", includes: ["mail:reader"], rights: [
    { sign: "+", art: ["create"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" } ] },
  /** Works with mails: also changes, moves and deletes them. */
  { name: "clerk", includes: ["mail:importer"],
    selfService: "clerks read every mail below the module room anyway; relinking a mail or attachment opens nothing to themselves", rights: [
    { sign: "+", art: ["write", "delete", "place", "remove"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" },
    // the archive PDF comes from the worker: a clerk has no right of its own to create or write it,
    // only to delete it and to move it with its mail (the write right on a mail still reaches its
    // archive PDF through @inheritsRights)
    { sign: "+", art: ["delete", "place", "remove"], types: ["mail:ArchivePdf"], room: "mail" },
    // a deposit is made, confirmed and queued only through the operations; deleting one cancels it
    { sign: "+", art: ["delete"], types: ["mail:Deposit"], room: "mail" },
    // letterheads frame the drafts a clerk sends or deposits
    { sign: "+", art: ["read"], types: ["mail:Letterhead", "mail:LetterheadFile"], room: "mail" } ] },
  /** Manages mailboxes and names their readers; may call `createMailbox` and `linkMailboxRoom`. */
  { name: "mailboxAdmin",
    selfService: "naming the readers of a mailbox is the task of this administering profile", rights: [
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Mailbox"], room: "mail" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** For modules that only build messages from a mailbox (`compose`): reads mailboxes and letterheads, nothing else. */
  { name: "mailboxUser", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Letterhead", "mail:LetterheadFile"], room: "mail" } ] },
  /** Writes letterheads and their files (`checkLetterhead` checks each frame, and refuses SVG files). */
  { name: "letterheadEditor", rights: [
    { sign: "+", art: ["read", "create", "write", "delete", "place", "remove"], types: ["mail:Letterhead", "mail:LetterheadFile"], room: "mail" } ] },
  /**
   * For the sending drone: reads mailboxes, mails and attachments, and may write only mails queued for sending
   * (filter `reportable`: `needsSend`, or cancelled from the window), which is what `sent` asks before it records the drone's report.
   */
  { name: "dispatcher",
    selfService: "the sending drone ends the queue entry of a mail it sent; that it then may no longer write the mail is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" },
    { sign: "+", art: ["write"], types: ["mail:Mail"], room: "mail", when: "@reportable" } ] },
  /**
   * For the archiving worker: reads mailboxes and mails with their attachments and archive PDFs, and may write
   * only mails waiting for their archive (filter `needsArchivePdf`), which is what `storeArchivePdf`
   * and `failArchivePdf` ask before they write as carrier `system`. It is a plain write right: the
   * worker could also change such a mail directly, so give the profile only to the worker.
   */
  { name: "archiver",
    selfService: "the archiving worker ends the waiting of a mail it archived; that it then may no longer write the mail is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "mail:ArchivePdf", "dms:Document"], room: "mail" },
    { sign: "+", art: ["write"], types: ["mail:Mail"], room: "mail", when: "@needsArchivePdf" } ] },
  /**
   * For the TNEF unpacking worker (`winmail.dat`): reads mailboxes and mails with their attachments,
   * and may write only TNEF attachments waiting to be unpacked (filter `tnefOpen`), which is what
   * `addTnefParts` and `failTnef` ask before they write as carrier `system`. It is a plain write
   * right: the hook `checkAttachment` keeps the worker from changing the unpacking state or moving
   * the attachment to another mail or linking parts to it, but it could still change `inline` and
   * `contentId` of a waiting TNEF attachment, so give the profile only to the worker.
   */
  { name: "tnefReader",
    selfService: "the unpacking worker ends the waiting of a TNEF attachment it unpacked; that it then may no longer write it is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" },
    { sign: "+", art: ["write"], types: ["mail:MailAttachment"], room: "mail", when: "@tnefOpen" } ] },
  /**
   * For the drone that deposits drafts in the drafts folder of a mailbox: reads deposits and
   * mailboxes (not mails or attachments: a deposit holds the finished message) and writes a queued
   * deposit (`deposited`). It writes no mailbox: `draftsFolderFound` records the folder as the
   * carrier and knows the drone by its `create` right on deposits, which nothing else uses (deposits
   * are created by the carrier); a write right on mailboxes would let it name itself a reader.
   */
  { name: "depositor",
    selfService: "the depositing drone ends the queue entry of a draft it deposited; that it then may no longer write it is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Deposit"], room: "mail" },
    // the rooms of the mailboxes (named as they are): `createConnectionMailbox` asks at the new
    // mailbox's room whether the caller may create deposits, and an unreadable room answers no
    { sign: "+", art: ["read"], types: ["base:Room"], room: "mail" },
    { sign: "+", art: ["write"], types: ["mail:Deposit"], room: "mail", when: "@needsDeposit" },
    { sign: "+", art: ["create"], types: ["mail:Deposit"], room: "mail" } ] },
  /**
   * Only for the carrier `system`: creates the room of a new mailbox, moves the mailbox into it and
   * points the mailbox to it (also for `linkMailboxRoom`);
   * records the sending drone's report on a mail (`sent`); stores and replaces archive PDFs and
   * records the archiving worker's reports on a mail (`storeArchivePdf`, `failArchivePdf`).
   */
  { name: "keeper",
    selfService: "only the carrier system holds this profile; module code writes with it after its own checks", rights: [
    // create: the mails of `sendRendered`, after the caller was found to create mails in the room
    { sign: "+", art: ["read", "create", "write"], types: ["mail:Mail"], room: "mail" },
    { sign: "+", art: ["read", "create", "delete"], types: ["mail:ArchivePdf"], room: "mail" },
    // a sent mail no longer points to its letterhead (`sent`); a letterhead referenced by a draft
    // the caller cannot read is found as the carrier
    { sign: "+", art: ["read", "write"], types: ["mail:Letterhead"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:LetterheadFile"], room: "mail" },
    // the parts of a TNEF attachment (addTnefParts), its unpacking state, and the RTF body as text of
    // the attachment or the mail (texts and content belong to the document part)
    { sign: "+", art: ["read", "create", "write"], types: ["mail:MailAttachment", "dms:Document"], room: "mail" },
    // write: for kernels that require write at both ends to link a room (linkMailboxRoom)
    { sign: "+", art: ["create", "write"], types: ["base:Room"], room: "mail" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "root" },
    // create: the mailbox of a mailbox connection (createConnectionMailbox)
    { sign: "+", art: ["read", "create", "write", "remove", "place"], types: ["mail:Mailbox"], room: "mail" },
    // the room checks see every mailbox in the room tree, also outside the module room
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "root" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Deposit"], room: "mail" },
    // `createConnectionMailbox` reads the creator's account before making it a reader
    { sign: "+", art: ["read"], types: ["base:Carrier", "base:PersonAccount"], room: "root" } ] },
];

export const carriers: CarrierDef[] = [ { name: "system", profiles: ["keeper"] } ];

/**
 * The work list of the sending drone. `needsSend`: mails queued by `send` or `sendRendered` that are
 * in the send window of their mailbox (`inWindow`; mails queued before the window have none and
 * count as in it); it serves events and is
 * the condition of the `dispatcher` write right. `readyToSend`: those of them whose wait after a
 * `retry` is over; the drone takes mails by lock from it (it uses `now()`, so it serves no events
 * and is polled).
 */
export const filters: Record<string, FilterDef> = {
  needsSend: { type: "mail:Mail", where: "sendStatus = 'queued' and (inWindow.empty() or inWindow = true)" },
  /** What the drone may report on: mails in `needsSend`, and mails of the window cancelled while it may have held them (`cancelCampaign`). */
  reportable: { type: "mail:Mail", where: "@needsSend or (sendStatus = 'cancelled' and (inWindow.empty() or inWindow = true))" },
  readyToSend: { type: "mail:Mail", where: "@needsSend and (retryAfter.empty() or retryAfter <= now())" },
  /**
   * The work list of the archiving worker: received or sent mails with their original (the key
   * `contentHash` marks a mail of its own, not one nested in another) that have no archive PDF yet
   * and fewer than three failed tries; not the mails of a mailing (`prerendered`). It serves events; `readyToArchive` is the same without
   * mails still waiting after a `retry`, polled for locks.
   */
  needsArchivePdf: { type: "mail:Mail", where: "contentHash.exists() and _content.exists() and archivePdfAt.empty() and (sendStatus.empty() or sendStatus = 'sent') and (archiveTries.empty() or archiveTries < 3) and (prerendered.empty() or prerendered = false)" },
  readyToArchive: { type: "mail:Mail", where: "@needsArchivePdf and (archiveRetryAfter.empty() or archiveRetryAfter <= now())" },
  /**
   * TNEF attachments (`winmail.dat`) waiting for the unpacking worker: by media type, or sent as
   * `application/octet-stream` under the name `winmail.dat`; not yet unpacked, or only in part,
   * fewer than three failed tries, and not a TNEF part of a TNEF part (depth 2). It serves events
   * (no path over references); `tnefOpen` adds that the mail is received or sent (not a draft,
   * queued or failed one), and is what the worker may write. `readyForTnef` (polled) is `tnefOpen` without the ones waiting after a
   * `retry` report.
   */
  needsTnef: { type: "mail:MailAttachment", where: "(_content.mediaType = 'application/ms-tnef' or _content.mediaType = 'application/vnd.ms-tnef' or _content.mediaType = 'application/x-tnef' or (_content.mediaType = 'application/octet-stream' and (title = 'winmail.dat' or title = 'WINMAIL.DAT' or title = 'Winmail.dat'))) and (tnefStatus.empty() or tnefStatus = 'partial') and (tnefTries.empty() or tnefTries < 3) and (tnefDepth.empty() or tnefDepth < 2)" },
  tnefOpen: { type: "mail:MailAttachment", where: "@needsTnef and (mail.sendStatus.empty() or mail.sendStatus = 'sent')" },
  readyForTnef: { type: "mail:MailAttachment", where: "@tnefOpen and (tnefRetryAfter.empty() or tnefRetryAfter <= now())" },
  /**
   * The work list of the depositing drone. `needsDeposit`: deposits queued by `deposit`; it serves
   * events and is the condition of the `depositor` write right. `readyToDeposit`: those whose wait
   * after a `retry` is over (polled, taken by lock); `readyToDepositImap` only those reached over
   * IMAP (`imap-password`, `imap-oauth`, `davmail`). `mailboxesWithoutDraftsFolder`: IMAP mailboxes
   * whose drafts folder the drone has not recorded yet.
   */
  needsDeposit: { type: "mail:Deposit", where: "depositStatus = 'queued'" },
  readyToDeposit: { type: "mail:Deposit", where: "@needsDeposit and (retryAfter.empty() or retryAfter <= now())" },
  readyToDepositImap: { type: "mail:Deposit", where: "@readyToDeposit and (access = 'imap-password' or access = 'imap-oauth' or access = 'davmail')" },
  mailboxesWithoutDraftsFolder: { type: "mail:Mailbox", where: "draftsFolderName.empty() and (access.empty() or access = 'imap-password' or access = 'imap-oauth' or access = 'davmail')" },
};

/**
 * Code in `ops/` (WebAssembly component), in the caller's identity (`createMailbox`, `linkMailboxRoom`, `sent`,
 * `storeArchivePdf` and `failArchivePdf` write one step as carrier `system`):
 * - `import {mailbox | room, upload | base64, stripped?, parts?, filename?, receivedAt?, folder?, flags?}`
 *   stores an RFC 822
 *   original as a mail with header data, texts, attachments and nested mails in one order; a mail
 *   already in the same room is refused (`mail.duplicate`, or `integrity.not_unique` from the kernel
 *   when two imports of it run at the same time), one in another room is linked as `duplicateOf`;
 * - `createMailbox {name, server, account, credentialRef?, description?, readers?, parent?, smtpServer?,
 *   smtpSecurity?, smtpAccount?, smtpCredentialRef?, sendFrom?, appendSent?}` creates
 *   the mailbox and (as carrier `system`) its room below `parent` or the module room `mail`, and
 *   points the mailbox to that room;
 * - `linkMailboxRoom {id}` points a mailbox created before 0.7 to the room `createMailbox` made
 *   with it (as carrier `system` after checking that the caller may write the mailbox, ending an
 *   earlier link; the room is checked as `system`: made with the mailbox, no other mailbox in it or
 *   linked to it); until then its readers read its mails through the mailbox reference;
 * - `checkMailboxRoom` (hook, on the end state of every order that creates a mailbox, or links
 *   one at `room` or unlinks it there): as carrier `system`, the mailbox must lie in the room it
 *   points to and that room must pass the checks of `linkMailboxRoom`, otherwise the order is refused
 *   (`mail.no_room_of_its_own`, `mail.room_shared`), however the link was made; a mailbox outside
 *   the room tree (where `system` cannot read it) may not be linked at all, nor may a mailbox be
 *   linked to a room whose room object `system` cannot read; attaching
 *   `mail:Mailbox` to an existing object is refused (`mail.no_attach`); before a mailbox is
 *   created or updated, a `sendRate` below 1 or not a whole number is refused (`mail.bad_send_rate`), and a
 *   `sendFrom` that is not an address (`mail.bad_params`);
 * - `reply {id}` returns a reply draft (recipients, subject, In-Reply-To, References, start of the
 *   body, RFC 822 text from the sender address of the mail's mailbox, warnings); it writes nothing;
 * - `compose {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, inReplyTo?, references?, attachments?}`
 *   builds a finished message as `send` does and stores nothing: `{eml, rcpt, from, messageId,
 *   contentHash}`; attachments are `{document}` (an object with content the caller may read) or
 *   upload handles; for modules that send their own letters through the drone;
 * - `draft {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, answering?, attachments?}` stores a draft
 *   (`sendStatus` `draft`, folder `Drafts`) in the room of the mailbox, its text as `md`, attachments
 *   from upload handles `[{upload, filename?, mediaType}]`; it needs the rights of `importer`;
 * - `forward {id, to?, cc?, bcc?, mailbox?, subjectPrefix?, additionalText?, asAttachment?}` makes a
 *   draft forwarding a mail: new text, the original quoted below its header, its attachments named
 *   in `forwarded` (the same objects), images of the original quoted as their alternative text;
 *   with `asAttachment` the original itself goes along as the file `<subject>.eml`; it needs the
 *   rights `draft` needs; `checkForwarded` (hook) lets the writer
 *   of `forwarded` name only objects with a file that it reads;
 * - `send {id}` builds the final RFC 822 message of a draft (or of a mail whose sending failed),
 *   stores it as the content with its key, texts and a new Message-ID and queues it (`queued`,
 *   folder `Sent`, `recipients` fixed as the envelope, earlier sending state cleared); Bcc stays
 *   out of the message; a draft's `letterhead` frames the message and its name is kept in
 *   `letterheadName` (the reference goes when the drone reports the mail sent); a failed mail of
 *   `sendRendered` is queued again unchanged; it returns the builder's `warnings`; the caller must
 *   be allowed to write the mail (`mail.not_a_mail` otherwise; rights of `clerk`), the module then
 *   writes as carrier `system`;
 * - every message is built in one place: the `md` text as Markdown becomes a text and an HTML part
 *   (`multipart/alternative`); without a letterhead images stay links, with one they are embedded
 *   from its files and a remote image is `mail.remote_image`; any other refusal of the builder is
 *   `mail.compose_failed`; `checkLetterhead` (hook) refuses a letterhead whose frame cannot be used
 *   (`mail.bad_letterhead`);
 * - `sendRendered {mailbox, replyTo?, fromName?, headers?, campaign?, attachments?, items}` queues
 *   up to 50 mails rendered elsewhere (`items: [{key?, to, cc?, bcc?, subject, parts: {text, html?,
 *   images?}}]`) in the room of the mailbox, one result per item (`{id}`, `{id, existing}` for a
 *   key queued before, or `{error}` for an item that cannot be built); the caller must be allowed
 *   to create mails in the mailbox's room, the mails are written as carrier `system` in one order
 *   (a refusal of the kernel fails the call); with `campaign` the mailing (read in the caller's
 *   identity) must be approved with the caller as its dispatcher (`mail.campaign_not_released`);
 * - `checkMail` (hook): `campaign`, `campaignKey`, `campaignSlot`, `prerendered`, `inWindow` and
 *   `queueMailbox`, `queuedAt` and `retryAfter` of a mail are written only by the module
 *   (`mail.module_only`; a value written back unchanged passes), so is a `sendStatus` that sets or
 *   ends `cancelled` or `queued`; while a mail is queued, its recipients, sender, subject, content
 *   and `txt`/`html` texts are fixed (it cannot be withdrawn by editing); only a draft gets a
 *   letterhead (`mail.not_a_draft`);
 * - `cancelCampaign {mailbox, campaign}`: the queued mails of a campaign from the mailbox become
 *   `cancelled`, 50 per call (`{cancelled, more}`: call again while `more`); the caller must be
 *   allowed to create mails beside the mailbox and be the mailing's dispatcher, or the mailing
 *   (read as carrier `system`) must be `cancelled`;
 * - waiting mails of a campaign move into the send window only while its mailing is `approved`;
 * - `fillWindow` (hook): after `sendWindow` of a mailbox is written, the oldest waiting mails of the
 *   mailbox take the free places;
 * - `sendJob {id}` gives the sending drone a queued mail: `{eml, rcpt, mailbox, messageId, sendRate, copy?}`
 *   (the stored message as base64, the envelope recipients as `send` fixed them, the mails per
 *   minute of the mailbox (default 30), `copy` when the mailbox has `appendSent`);
 *   it reads only;
 * - `sent {id, status, error?, smtpResponse?, at?}` records the drone's report (`sent` or `done`, `failed`, or
 *   `retry` to keep the mail queued) as carrier `system`, after checking that the caller may write
 *   the queued mail (profile `dispatcher`; `clerk` may as well), expecting the version it checked;
 *   `sent` and `failed` clear `retryAfter`, `sent` also an earlier `sendError` and `smtpResponse`;
 * - `archiveJob {id}` gives the archiving worker its job: `{worker: "archive-pdf", task, inputs:
 *   [{name: "eml", object, sha256}]}`; it reads only;
 * - `storeArchivePdf {id, status: "done", upload, mediaType?, filename?, tool?, toolVersion?, pdfA?,
 *   pages?, warnings?, metrics?, sha256?}` stores the worker's PDF as the mail's `mail:ArchivePdf` (an earlier
 *   one is replaced) and sets `archivePdfAt`, as carrier `system` after checking that the caller may
 *   write the waiting mail (profile `archiver`; `clerk` may as well); of `metrics` only `pages` is used, when `pages` is missing; `note` is ignored; with `sha256` (from
 *   the job) a PDF of an original that has changed since is refused; the carrier assigns the worker's
 *   upload itself, which uses it up (the handle must come unchanged; kernel 0.11.1 or later, else
 *   `mail.kernel_too_old`);
 * - `failArchivePdf {id, status: "failed" | "retry", errorId?, description?, error?, hint?}` counts a
 *   failed try of the worker and keeps its error, as carrier `system` after the same check; `retry`
 *   lets the mail wait 1 minute after the first try and 5 minutes after the second, `failed` and
 *   the third try end the tries; `hint` is ignored;
 * - `tnefJob {id}` gives the TNEF unpacking worker its job: `{worker: "tnef", task, inputs: [{name:
 *   "tnef", object, sha256}]}` for a TNEF attachment; it reads only;
 * - `addTnefParts {id, status: "done", sha256, outcome, parts: [{upload, filename, mediaType?, size?,
 *   sha256}], body?: {md}, note?, toolVersion?}` stores the unpacked files as attachments of the
 *   same mail (`fromTnef` names the TNEF attachment, `tnefDepth` how deep they lie), skipping a
 *   part with the same file name and sha256 that is there already (a name taken by another part
 *   gets `_2`, `_3`); a mail gets parts only up to 100 attachments in all, parts beyond are counted
 *   in `dropped` and end the unpacking; `body.md` (the RTF body as
 *   Markdown) goes to the TNEF attachment, and to the mail when it has no body of its own;
 *   `outcome` (`ok`, `partial` or `skipped`) is kept in `tnefStatus`, `note` in `tnefNote`;
 *   `toolVersion` is ignored; as carrier `system` after checking that the caller may write the waiting TNEF
 *   attachment (profile `tnefReader`), refused when its content changed since the job
 *   (`mail.content_changed`); at most 100 parts per call;
 * - `failTnef {id, status: "failed" | "retry", errorId?, description?, error?, hint?}` counts a
 *   failed try of the unpacking worker like `failArchivePdf`.
 *
 * - `createConnectionMailbox {connection}` makes the mailbox of a mailbox connection for the
 *   depositing drone (it must be allowed to create deposits in the mailbox's room): the connection
 *   must be readable for the caller, `verbunden` and have an address; as carrier `system` the
 *   mailbox (`access` `davmail`, `server` `postzugang`, `account` the address, `connection`) and its
 *   room below the module room, its creator as reader; at most one per connection
 *   (`{mailbox, created: false}` for an existing one); a mailbox of the same address whose
 *   connection the caller no longer reads is taken over (`adopted: true`); `connection` at a
 *   mailbox is written only by the carrier (`checkMailboxRoom`, `mail.connection_fixed`).
 *
 * Errors carry an HTTP `status` (400, 404, 409 or 422; `mail.kernel_too_old` is 400).
 */
export const operations: OperationDef[] = [
  { name: "import" },
  { name: "createMailbox", impersonates: ["system"] },
  { name: "linkMailboxRoom", impersonates: ["system"] },
  { name: "checkMailboxRoom", impersonates: ["system"] },
  { name: "reply" },
  { name: "compose" },
  { name: "draft" },
  { name: "forward" },
  // runs in the identity of the order: the writer must read what forwarded names
  { name: "checkForwarded" },
  // reads a draft's letterhead reference as the carrier
  { name: "send", impersonates: ["system"] },
  { name: "sendJob" },
  // writes the mails as the carrier, after its own checks
  { name: "sendRendered", impersonates: ["system"] },
  { name: "sent", impersonates: ["system"] },
  { name: "archiveJob" },
  { name: "storeArchivePdf", impersonates: ["system"] },
  { name: "failArchivePdf", impersonates: ["system"] },
  { name: "tnefJob", impersonates: ["system"] },
  { name: "addTnefParts", impersonates: ["system"] },
  { name: "failTnef", impersonates: ["system"] },
  { name: "checkAttachment", impersonates: ["system"] },
  { name: "depositPreview", impersonates: ["system"] },
  { name: "confirmDeposit", impersonates: ["system"] },
  { name: "deposit", impersonates: ["system"] },
  { name: "depositJob" },
  { name: "deposited", impersonates: ["system"] },
  { name: "draftsFolderFound", impersonates: ["system"] },
  { name: "createConnectionMailbox", impersonates: ["system"] },
  { name: "checkDeposit", impersonates: ["system"] },
  { name: "checkLetterhead" },
  // knows the module's own writes by the carrier
  { name: "checkMail", impersonates: ["system"] },
  // reads the queued mails of a campaign and cancels them as the carrier, after its own checks
  { name: "cancelCampaign", impersonates: ["system"] },
  // fills a mailbox's send window as the carrier
  { name: "fillWindow", impersonates: ["system"] },
];

/** Whoever writes a mailbox could link it to any room they read; its readers would then read that room. */
export const hooks: HookDef[] = [
  { type: "mail:Mailbox", on: "create", phase: "before", op: "checkMailboxRoom" },
  { type: "mail:Mailbox", on: "create", phase: "commit", op: "checkMailboxRoom" },
  // only the module binds a mailbox to a mailbox connection
  { type: "mail:Mailbox", on: "update", phase: "before", op: "checkMailboxRoom" },
  // a changed sendWindow fills the window again
  { type: "mail:Mailbox", on: "update", phase: "after", op: "fillWindow" },
  { type: "mail:Mailbox", on: "link", end: "room", phase: "commit", op: "checkMailboxRoom" },
  { type: "mail:Mailbox", on: "unlink", end: "room", phase: "commit", op: "checkMailboxRoom" },
  { type: "mail:Mail", on: "create", phase: "before", op: "checkForwarded" },
  { type: "mail:Mail", on: "update", phase: "before", op: "checkForwarded" },
  // attributes only sendRendered writes; a letterhead only for drafts
  { type: "mail:Mail", on: "create", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "update", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "content", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "text", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "link", end: "letterhead", phase: "commit", op: "checkMail" },
  // a letterhead must be able to frame a mail
  { type: "mail:Letterhead", on: "create", phase: "before", op: "checkLetterhead" },
  { type: "mail:Letterhead", on: "update", phase: "before", op: "checkLetterhead" },
  // no SVG files: the builder does not rasterize them
  { type: "mail:LetterheadFile", on: "create", phase: "before", op: "checkLetterhead" },
  { type: "mail:LetterheadFile", on: "update", phase: "before", op: "checkLetterhead" },
  { type: "mail:LetterheadFile", on: "content", phase: "before", op: "checkLetterhead" },
  { type: "mail:MailAttachment", on: "update", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "unlink", end: "mail", phase: "commit", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "link", end: "fromTnef", phase: "commit", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "unlink", end: "fromTnef", phase: "commit", op: "checkAttachment" },
  // only the module writes deposits, and a deposit stays with the mail it was made for
  { type: "mail:Deposit", on: "create", phase: "before", op: "checkDeposit" },
  { type: "mail:Deposit", on: "update", phase: "before", op: "checkDeposit" },
  { type: "mail:Deposit", on: "link", end: "mail", phase: "commit", op: "checkDeposit" },
  { type: "mail:Deposit", on: "unlink", end: "mail", phase: "commit", op: "checkDeposit" },
];
