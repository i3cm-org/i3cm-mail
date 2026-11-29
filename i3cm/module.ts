import type { CarrierDef, OperationDef, ProfileDef } from "@i3cm/lib";

/** The mail module. Mails and attachments are documents of `dms`, so it requires that module. Not mandatory. */
export const module = { name: "mail", requires: ["base", "dms"] };
export const rooms: string[] = ["mail"];

// Every right on mails names `dms:Document` as well: a right on `mail:Mail` does not cover the
// inherited document part of a mail.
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
  /** Only for the carrier `system`: creates the room of a new mailbox and moves the mailbox into it. */
  { name: "keeper", rights: [
    { sign: "+", art: ["create"], types: ["base:Room"], room: "mail" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "root" },
    { sign: "+", art: ["read", "remove", "place"], types: ["mail:Mailbox"], room: "mail" } ] },
];

export const carriers: CarrierDef[] = [ { name: "system", profiles: ["keeper"] } ];

/**
 * Code in `ops/` (WebAssembly component), in the caller's identity:
 * - `import {mailbox | room, upload | base64, stripped?, parts?, filename?, receivedAt?, folder?, flags?}`
 *   stores an RFC 822
 *   original as a mail with header data, texts, attachments and nested mails in one order; a mail
 *   already in the same room is refused (`mail.duplicate`, or `integrity.not_unique` from the kernel
 *   when two imports of it run at the same time), one in another room is linked as `duplicateOf`;
 * - `createMailbox {name, server, account, credentialRef?, description?, readers?, parent?}` creates
 *   the mailbox and (as carrier `system`) its room below `parent` or the module room `mail`;
 * - `reply {id}` returns a reply draft (recipients, subject, In-Reply-To, References, start of the
 *   body, RFC 822 text, warnings); it writes nothing.
 *
 * Errors carry an HTTP `status` (400, 404, 409 or 422).
 */
export const operations: OperationDef[] = [
  { name: "import" },
  { name: "createMailbox", impersonates: ["system"] },
  { name: "reply" },
];
