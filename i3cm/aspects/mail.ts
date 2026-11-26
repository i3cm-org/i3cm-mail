import { aspect } from "@i3cm/lib";

/** Mail filing: one folder per day of receipt, then one entry per mail with its files and attachments. */
export const mailbox = aspect("mailbox", {
  entry: { type: "mail:Mail", groupBy: ["receivedAt.toString().substring(0, 10)"] },
  nodes: {
    "mail:Mail": {
      attributes: { sender: "sender", subject: "subject", received: "receivedAt", attachmentCount: "attachments.count()" },
      subNodes: { attachments: { path: "attachments", folder: true, dropType: "mail:MailAttachment" } }, // files copied in become attachments
      files: { "mail.eml": "_content", "mail.md": "_texts.markdown", "body.html": "_texts.html" },
      tabs: { attachments: { path: "attachments", columns: { file: "filename", added: "_createdAt" } } },
    },
    "mail:MailAttachment": {
      attributes: { file: "filename", title: "title" },
      files: { "{filename}": "_content", "text.txt": "_texts.plain" },
      tabs: { concerns: { path: "concerns" } },
    },
  },
});

/** Mails by recipient: a mail with several recipients appears under each of them (the mail exists once). */
export const recipients = aspect("recipients", {
  entry: { type: "mail:Mail", groupBy: ["recipients"] },
  nodes: {
    "mail:Mail": {
      attributes: { sender: "sender", subject: "subject", received: "receivedAt" },
      files: { "mail.eml": "_content", "mail.md": "_texts.markdown" },
      tabs: { attachments: { path: "attachments" } }, // no columns: shown as a list
    },
  },
});

/** Mails with attachments, one folder per day of receipt; the attachments are listed below each mail. */
export const withAttachments = aspect("withAttachments", {
  entry: { type: "mail:Mail", where: "attachments.exists()", groupBy: ["receivedAt.toString().substring(0, 10)"] },
  nodes: {
    "mail:Mail": {
      attributes: { sender: "sender", subject: "subject", received: "receivedAt", attachmentCount: "attachments.count()" },
      subNodes: { attachments: { path: "attachments", folder: true } },
      files: { "mail.eml": "_content" },
      tabs: { attachments: { path: "attachments", columns: { file: "filename", added: "_createdAt" } } },
    },
    "mail:MailAttachment": {
      attributes: { file: "filename", title: "title" },
      files: { "{filename}": "_content", "text.txt": "_texts.plain" },
      tabs: { concerns: { path: "concerns" } },
    },
  },
});
