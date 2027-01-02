# Documentation of the mail module

`mail` is a module of i3cm (namespace `mail:`). It stores e-mails as documents of the `dms` module:
the original message verbatim as `.eml`, the header data as attributes, and the texts of the body.
Every attachment, inline images included, is a document of its own. The module also writes drafts,
builds messages and queues them for sending, puts drafts into the drafts folder of a mailbox, and
hands mails to workers that make an archive PDF or unpack `winmail.dat` attachments.

The module itself never connects to a mail server. Separate programs do that: an importer calls
`mail:import`, a sending drone takes queued mails and reports back, a depositing drone appends
confirmed drafts over IMAP, and workers make archive PDFs and unpack TNEF attachments. The module
hands out their jobs and records their reports.

This documentation describes module version 0.26.0 on kernel 0.13.0-beta.7, with the way module
`mail-smtp` of the sending drone, packed and attached to each release. Work not built yet (spam
handling, full-text search) is marked **Planned** and collected in
[architecture.md](architecture.md#planned).

## Where to start

| You want to | Read |
|---|---|
| Understand how mails are stored, sent and protected | [architecture.md](architecture.md), then [decisions/](decisions/README.md) for why |
| Look up a type and its attributes | [developer/types.md](developer/types.md) |
| Call an operation (parameters, rights, result, errors) | [developer/ops.md](developer/ops.md) |
| Know what the module refuses on ordinary writes | [developer/hooks.md](developer/hooks.md) |
| Build a drone, worker or module that works with mail | [developer/interfaces.md](developer/interfaces.md) |
| Install the module on an instance | [operator/README.md](operator/README.md) |
| Set up mailboxes, readers and rights in a tenant | [tenant-admin/README.md](tenant-admin/README.md) |
| Read and write mails in the browser | [user/README.md](user/README.md) |

## All pages

- [architecture.md](architecture.md): types, rooms, storage, the import, draft, reply, forward,
  send and deposit paths, the send window and campaigns, the guard hooks, errors, and planned work.
- Developer guide
  - [developer/types.md](developer/types.md): every type and attribute, filters, views.
  - [developer/ops.md](developer/ops.md): every operation, with the error table.
  - [developer/hooks.md](developer/hooks.md): the hooks and what they refuse.
  - [developer/interfaces.md](developer/interfaces.md): contracts with `dms`, drones, workers,
    a mailing module and a mailbox connection module.
- [operator/README.md](operator/README.md): requirements, installing, drones and workers,
  mailbox fields for fetching, sending and depositing.
- [tenant-admin/README.md](tenant-admin/README.md): profiles, readers, who may send, mailbox setup,
  the upgrade from module 0.12.
- [user/README.md](user/README.md): the work page Mail: reading, searching, replying, forwarding,
  writing and sending mails in the browser.
- [decisions/README.md](decisions/README.md): design decisions of the module.

The kernel's own documentation explains objects, rooms, profiles, orders, uploads, drones and
workers; this documentation uses its terms.
