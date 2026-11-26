# i3cm-mail

Mail module for [i3cm](https://github.com/i3cm-org/i3cm-base), namespace `mail:`.

It stores e-mails as objects: the original message as `.eml`, sender, recipients,
subject, time of receipt and the body as Markdown and HTML. Every attachment is a
document of the `dms` module, so it is searchable and can be attached to other
objects. Views file mails by day, by recipient and with their attachments.

Mails enter through the API, the tools or the FUSE file system. The module does not
fetch mail itself.

Status: concept and specification in progress.

License: Apache-2.0, see [LICENSE](LICENSE).
