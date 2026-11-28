import { aspect } from "@i3cm/lib";

/** An attachment below its mail: the file under its own name, its Markdown, and what it concerns. */
const attachmentNode = {
  attributes: { file: "_content.filename", title: "title" },
  files: { "{_content.filename}": "_content", "text.md": "_texts.md" },
  tabs: { concerns: { path: "concerns" } },
};

/**
 * A mail with its files, attachments and nested mails, the same in every view. `mail.md` links images
 * to `attachments/<file>/<file>`, so the attachments are a folder of sub nodes next to it.
 */
const mailNode = {
  attributes: { sender: "sender", from: "from", subject: "title", received: "receivedAt", folder: "folder", attachmentCount: "attachments.count()" },
  subNodes: {
    attachments: { path: "attachments", folder: true, dropType: "mail:MailAttachment" }, // files copied in become attachments
    embedded: { path: "embedded", folder: true },
  },
  // mail.md shows md, else the plain text; writing it always writes md, never the plain text
  files: { "mail.eml": "_content", "mail.md": ["_texts.md", "_texts.txt"], "body.html": "_texts.html", "body.txt": "_texts.txt" },
  tabs: { attachments: { path: "attachments", columns: { file: "_content.filename", added: "_createdAt" } } },
};

const nodes = { "mail:Mail": mailNode, "mail:MailAttachment": attachmentNode };

/** Mail filing: one folder per day of receipt, then one entry per mail. */
export const mailbox = aspect("mailbox", {
  entry: { type: "mail:Mail", where: "carrier.empty()", groupBy: ["receivedAt.toString().substring(0, 10)"] },
  nodes,
});

/** Mails by recipient: a mail with several recipients appears under each of them (the mail exists once). */
export const recipients = aspect("recipients", {
  entry: { type: "mail:Mail", where: "carrier.empty()", groupBy: ["recipients"] },
  nodes,
});

/** Mails with attachments, one folder per day of receipt. */
export const withAttachments = aspect("withAttachments", {
  entry: { type: "mail:Mail", where: "carrier.empty() and attachments.exists()", groupBy: ["receivedAt.toString().substring(0, 10)"] },
  nodes,
});

/** Mails by IMAP folder, then by day, as in a mail program. */
export const folders = aspect("folders", {
  entry: { type: "mail:Mail", where: "carrier.empty()", groupBy: ["folder", "receivedAt.toString().substring(0, 10)"] },
  nodes,
});
