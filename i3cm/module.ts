import type { CarrierDef, FilterDef, OperationDef, ProfileDef } from "@i3cm/lib";

/** The mail module. Mails and attachments are documents of `dms`, so it requires that module. Not mandatory. */
export const module = { name: "mail", requires: ["base", "dms"] };
export const rooms: string[] = ["mail"];

// Every right on mails names `dms:Document` as well: a right on `mail:Mail` does not cover the
// inherited document part of a mail. The write rights of `dispatcher` and `keeper` are the
// exception: `sent` changes only attributes of `mail:Mail` itself.
export const profiles: ProfileDef[] = [
  /** Reads all mailboxes, mails and attachments below the module room. */
  { name: "reader", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" } ] },
  /** Reads the mails of the mailboxes that name the account or one of its groups in `readers`. */
  { name: "mailboxReader", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "root", when: "readers = %me" },
    // attachments follow their mail (@inheritsRights), so they need no rule of their own
    { sign: "+", art: ["read"], types: ["mail:Mail", "dms:Document"], room: "root", when: "mailbox.readers = %me" } ] },
  /** For importers: reads and creates mails; changes and deletes nothing. */
  { name: "importer", includes: ["mail:reader"], rights: [
    { sign: "+", art: ["create"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" } ] },
  /** Works with mails: also changes, moves and deletes them. */
  { name: "clerk", includes: ["mail:importer"],
    selfService: "clerks read every mail below the module room anyway; relinking a mail or attachment opens nothing to themselves", rights: [
    { sign: "+", art: ["write", "delete", "place", "remove"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" } ] },
  /** Manages mailboxes and names their readers; may call `createMailbox`. */
  { name: "mailboxAdmin",
    selfService: "naming the readers of a mailbox is the task of this administering profile", rights: [
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Mailbox"], room: "mail" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** For modules that only send from a mailbox (`compose`): reads mailboxes, nothing else. */
  { name: "mailboxUser", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "mail" } ] },
  /**
   * For the sending drone: reads mailboxes, mails and attachments, and may write only mails queued for sending
   * (filter `needsSend`), which is what `sent` asks before it records the drone's report.
   */
  { name: "dispatcher",
    selfService: "the sending drone ends the queue entry of a mail it sent; that it then may no longer write the mail is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" },
    { sign: "+", art: ["write"], types: ["mail:Mail"], room: "mail", when: "@needsSend" } ] },
  /**
   * Only for the carrier `system`: creates the room of a new mailbox and moves the mailbox into it;
   * records the sending drone's report on a mail (`sent`).
   */
  { name: "keeper", rights: [
    { sign: "+", art: ["read", "write"], types: ["mail:Mail"], room: "mail" },
    { sign: "+", art: ["create"], types: ["base:Room"], room: "mail" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "root" },
    { sign: "+", art: ["read", "remove", "place"], types: ["mail:Mailbox"], room: "mail" } ] },
];

export const carriers: CarrierDef[] = [ { name: "system", profiles: ["keeper"] } ];

/**
 * The work list of the sending drone. `needsSend`: mails queued by `send`; it serves events and is
 * the condition of the `dispatcher` write right. `readyToSend`: those of them whose wait after a
 * `retry` is over; the drone takes mails by lock from it (it uses `now()`, so it serves no events
 * and is polled).
 */
export const filters: Record<string, FilterDef> = {
  needsSend: { type: "mail:Mail", where: "sendStatus = 'queued'" },
  readyToSend: { type: "mail:Mail", where: "@needsSend and (retryAfter.empty() or retryAfter <= now())" },
};

/**
 * Code in `ops/` (WebAssembly component), in the caller's identity (`createMailbox` and `sent` write
 * one step as carrier `system`):
 * - `import {mailbox | room, upload | base64, stripped?, parts?, filename?, receivedAt?, folder?, flags?}`
 *   stores an RFC 822
 *   original as a mail with header data, texts, attachments and nested mails in one order; a mail
 *   already in the same room is refused (`mail.duplicate`, or `integrity.not_unique` from the kernel
 *   when two imports of it run at the same time), one in another room is linked as `duplicateOf`;
 * - `createMailbox {name, server, account, credentialRef?, description?, readers?, parent?, smtpServer?,
 *   smtpSecurity?, smtpAccount?, smtpCredentialRef?, appendSent?}` creates
 *   the mailbox and (as carrier `system`) its room below `parent` or the module room `mail`;
 * - `reply {id}` returns a reply draft (recipients, subject, In-Reply-To, References, start of the
 *   body, RFC 822 text, warnings); it writes nothing;
 * - `compose {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, inReplyTo?, references?, attachments?}`
 *   builds a finished message as `send` does and stores nothing: `{eml, rcpt, from, messageId,
 *   contentHash}`; attachments are `{document}` (an object with content the caller may read) or
 *   upload handles; for modules that send their own letters through the drone;
 * - `draft {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, answering?, attachments?}` stores a draft
 *   (`sendStatus` `draft`, folder `Drafts`) in the room of the mailbox, its text as `md`, attachments
 *   from upload handles `[{upload, filename?, mediaType}]`; it needs the rights of `importer`;
 * - `send {id}` builds the final RFC 822 message of a draft (or of a mail whose sending failed),
 *   stores it as the content with its key, texts and a new Message-ID and queues it (`queued`,
 *   folder `Sent`, `recipients` fixed as the envelope, earlier sending state cleared); Bcc stays
 *   out of the message; it needs the rights of `clerk`;
 * - `sendJob {id}` gives the sending drone a queued mail: `{eml, rcpt, mailbox, messageId, copy?}`
 *   (the stored message as base64, the envelope recipients as `send` fixed them, `copy` when the mailbox has `appendSent`);
 *   it reads only;
 * - `sent {id, status, error?, smtpResponse?, at?}` records the drone's report (`sent` or `done`, `failed`, or
 *   `retry` to keep the mail queued) as carrier `system`, after checking that the caller may write
 *   the queued mail (profile `dispatcher`; `clerk` may as well), expecting the version it checked.
 *
 * Errors carry an HTTP `status` (400, 404, 409 or 422).
 */
export const operations: OperationDef[] = [
  { name: "import" },
  { name: "createMailbox", impersonates: ["system"] },
  { name: "reply" },
  { name: "compose" },
  { name: "draft" },
  { name: "send" },
  { name: "sendJob" },
  { name: "sent", impersonates: ["system"] },
];
