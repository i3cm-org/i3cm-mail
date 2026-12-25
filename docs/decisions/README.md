# Architecture decisions

Decisions that shape the mail module, in the format of MADR (Markdown Architectural Decision
Records). Each record states its context, the decision, the alternatives considered and the
consequences. A record is never rewritten in substance: a later decision supersedes it and the
old record points to its successor. Decisions of the kernel are in the kernel's documentation and
are not repeated here.

New records start from [the template](0000-template.md).

| Record | Decision | Status |
|---|---|---|
| [0001](0001-original-kept-verbatim.md) | The original message is kept verbatim; header data and texts are derived from it | accepted |
| [0002](0002-mails-and-attachments-are-documents.md) | Mails and attachments are documents of `dms`; attachments are parts of their mail | accepted |
| [0003](0003-the-module-never-talks-to-mail-servers.md) | The module never talks to mail servers; drones and workers do, through jobs and reports | accepted |
| [0004](0004-duplicates-by-content-hash-per-room.md) | Duplicates are found by a content hash, per room | accepted, amended by 0010 |
| [0005](0005-one-room-per-mailbox.md) | Each mailbox has a room of its own, and its readers read that room | accepted, amended by 0010 |
| [0006](0006-send-through-a-window-with-module-only-queue-states.md) | Mails are sent through a queue with a send window; queue states are written only by the module | accepted |
| [0007](0007-reports-written-as-the-carrier.md) | Reports of drones and workers are checked against the caller and written as the carrier | accepted, amended by 0010 |
| [0008](0008-one-message-builder.md) | Every outgoing message is built in one place, from Markdown, optionally in a letterhead | accepted, amended by 0013 |
| [0009](0009-deposit-only-what-was-confirmed.md) | A draft is deposited only as the exact bytes an account confirmed | accepted |
| [0010](0010-freeze-mails-with-kernel-0-12.md) | Mails freeze on import and when sent; the module becomes mandatory | accepted |
| [0011](0011-links-to-a-frozen-mail-lie-at-the-other-object.md) | Links to a frozen mail lie at the other object; the module never writes `concerns` | accepted |
| [0012](0012-large-mails-are-cut-by-a-drone.md) | Mails the module cannot read are stored uncut and cut by a drone | accepted |
| [0013](0013-letterheads-are-template-series.md) | Letterheads are template series of `tpl`, marked by a part type of the module | accepted |
