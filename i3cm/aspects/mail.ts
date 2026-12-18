import { aspect } from "@i3cm/lib";

/**
 * An attachment below its mail: the file under its own name, its Markdown, and what it concerns. At
 * a frozen mail `concerns` is fixed; the tab shows what was set before the mail froze.
 */
const attachmentNode = {
  attributes: { file: "_content.filename", title: "title" },
  files: { "{_content.filename}": "_content", "text.md": "_texts.md" },
  tabs: { concerns: { path: "concerns" } },
};

/**
 * A mail with its files, attachments and nested mails, the same in every view. `mail.md` links images
 * to `attachments/<file>/<file>`, so the attachments are a folder of sub nodes next to it. The tab
 * `attachments` lists them with file name and date added. An archive PDF stored by an earlier version
 * is the direct sub node `archive`; archive PDFs stored beside the frozen mail are the folder
 * `archiveCopies`. `waitsFor` shows `tnef` while the mail waits for the TNEF worker before it freezes; `cutRound`
 * (of its `mail:CutRecord`) shows that a mail is being cut by the cutting drone, `cutStatus`
 * `failed` when its cutting failed.
 * A file dropped into `attachments` becomes an attachment only at a mail that is not frozen.
 */
const mailNode = {
  attributes: { sender: "sender", from: "from", subject: "title", received: "receivedAt", folder: "folder", attachmentCount: "attachments.count()", waitsFor: "waitsFor", cutStatus: "cutStatus", cutRound: "cutRound" },
  subNodes: {
    attachments: { path: "attachments", folder: true, dropType: "mail:MailAttachment" }, // files copied in become attachments
    embedded: { path: "embedded", folder: true },
    archive: { path: "archivePdf" }, // the archive PDF stored by an earlier version, a part of the mail
    archiveCopies: { path: "archiveCopies", folder: true }, // archive PDFs stored beside the frozen mail (`source`)
  },
  // mail.md shows md, else the plain text; writing it always writes md, never the plain text
  files: { "mail.eml": "_content", "mail.md": ["_texts.md", "_texts.txt"], "body.html": "_texts.html", "body.txt": "_texts.txt" },
  tabs: { attachments: { path: "attachments", columns: { file: "_content.filename", added: "_createdAt" } } },
};

/** The archive PDF of a mail: the file under its own name, and what made it (tool, its version, pages, PDF/A level). */
const archiveNode = {
  attributes: { tool: "tool", toolVersion: "toolVersion", pages: "pages", pdfA: "pdfA" },
  files: { "{_content.filename}": "_content" },
};

const nodes = { "mail:Mail": mailNode, "mail:MailAttachment": attachmentNode, "mail:ArchivePdf": archiveNode };

/**
 * Mail filing: one folder per day of receipt, then one entry per mail; a day shows its mails as a table.
 * Like every view of the module it lists only mails that are not nested in another mail.
 */
export const mailbox = aspect("mailbox", {
  entry: {
    type: "mail:Mail", where: "carrier.empty()", groupBy: ["receivedAt.toString().substring(0, 10)"],
    groupTabs: [{ mails: { columns: { from: "from", subject: "subject", received: "receivedAt", attachments: "attachments.count()" } } }],
  },
  nodes,
});

/**
 * Mails by recipient: a mail with several recipients appears under each of them (the mail exists once).
 * A recipient may have very many mails, so its table has only columns of the mail itself, which sort
 * in the database.
 */
export const recipients = aspect("recipients", {
  entry: {
    type: "mail:Mail", where: "carrier.empty()", groupBy: ["recipients"],
    groupTabs: [{ mails: { columns: { from: "from", subject: "subject", received: "receivedAt" } } }],
  },
  nodes,
});

/** Mails with attachments, one folder per day of receipt; a day shows its mails as a table. */
export const withAttachments = aspect("withAttachments", {
  entry: {
    type: "mail:Mail", where: "carrier.empty() and attachments.exists()", groupBy: ["receivedAt.toString().substring(0, 10)"],
    groupTabs: [{ mails: { columns: { from: "from", subject: "subject", received: "receivedAt", attachments: "attachments.count()" } } }],
  },
  nodes,
});

/**
 * Mails by IMAP folder, then by day of receipt, as in a mail program; a folder shows all its mails as a
 * list (no columns), a day shows its mails as a table.
 */
export const folders = aspect("folders", {
  entry: {
    type: "mail:Mail", where: "carrier.empty()", groupBy: ["folder", "receivedAt.toString().substring(0, 10)"],
    groupTabs: [{ mails: {} }, { mails: { columns: { from: "from", subject: "subject", received: "receivedAt", attachments: "attachments.count()" } } }],
  },
  nodes,
});
