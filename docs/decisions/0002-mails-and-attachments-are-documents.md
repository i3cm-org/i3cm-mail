# 0002 — Mails and attachments are documents of `dms`; attachments are parts of their mail

- Status: accepted
- Date: 2026-11-26

## Context

An invoice that arrives by mail is a document like a scanned one: it must be found, read, related
to a business case and given texts. A separate kind of file for mail would split every function of
the document module in two.

## Decision

1. `mail:Mail` and `mail:MailAttachment` extend `dms:Document`; the module requires `dms`.
2. Every attachment, inline images included, is an object of its own with its file and texts.
3. An attachment is a part of its mail (`@partOf @inheritsRights`): it is deleted with the mail
   and read and written with the rights on the mail.
4. A mail attached to a mail becomes a mail of its own, a part of its carrier.
5. The archive PDF is a part of the mail but not a document, so document workers leave it alone.

## Alternatives considered

- **Attachments only inside the original:** nothing could be searched, related or converted.
- **Attachments as independent documents:** rights and deletion would drift apart from the mail.

## Consequences

Search, texts, `concerns` and workers of `dms` work on mails and attachments without code in
`mail`. Every profile that grants rights on mails must also name `dms:Document`, because a right
on the subtype does not cover the inherited document part.
