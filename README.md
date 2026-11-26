# i3cm-mail

Mail module for [i3cm](https://github.com/i3cm-org/i3cm-base), namespace `mail:`.

It stores e-mails as objects: the original message as `.eml`, sender, recipients,
subject, time of receipt and the body as Markdown and HTML. Every attachment is a
document of the `dms` module, so it is searchable and can be attached to other
objects. Views file mails by day, by recipient and with their attachments.

Mails enter through the API, the tools or the FUSE file system. The module does not
fetch mail itself.

## Layout

```
i3cm/
  module.ts            module "mail", requires base and dms; profiles reader and clerk
  index.ts             re-exports the types (import from "@i3cm/mail")
  types/mail.ts        Mail, MailAttachment (a dms Document that is part of its mail)
  aspects/mail.ts      views: mailbox (by day), recipients, withAttachments
  i18n/{de,en}.ftl     display texts
  ui/mail.html         templates for the UI frame
```

Check against the kernel with its type compiler:

```sh
node tools/typecat/typecat.mjs types --module <path>/i3cm-dms --module <path>/i3cm-mail
```

Status: declarative part in progress; concept and specification in progress.

License: Apache-2.0, see [LICENSE](LICENSE).
