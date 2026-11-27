import type { OperationDef, ProfileDef } from "@i3cm/lib";

/** The mail module. Attachments are documents of `dms`, so it requires that module. Not mandatory. */
export const module = { name: "mail", requires: ["base", "dms"] };
export const rooms: string[] = ["mail"];
export const profiles: ProfileDef[] = [
  { name: "reader", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mail", "mail:MailAttachment"], room: "root" } ] },
  { name: "clerk", includes: ["mail:reader"], rights: [
    { sign: "+", art: ["write", "create", "delete"], types: ["mail:Mail", "mail:MailAttachment"], room: "root" },
    { sign: "+", art: ["place", "remove"], types: ["mail:Mail", "mail:MailAttachment"], room: "root" } ] },
];

/**
 * Code in `ops/` (WebAssembly component). Both run in the caller's identity:
 * - `import {room, base64, filename?, receivedAt?}` stores an RFC 822 original as a mail with its
 *   header data, texts and attachments in one order (a known Message-ID is reported, not stored again);
 * - `reply {id}` returns a reply draft (recipient, subject, In-Reply-To, RFC 822 text); it writes nothing.
 */
export const operations: OperationDef[] = [ { name: "import" }, { name: "reply" } ];
