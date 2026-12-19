# Changelog

## 0.15.0 (unreleased)

- `createOwnMailbox`: a person holding `mailboxUser` makes a mailbox of their own, without a
  connection or stored credentials (`server` and `access` `client`), and gets `mail:reader` and
  `mail:importer` at its room. A client on the person's computer brings in its mails with `import`.
  The assignments are made by a new carrier `owner`, which holds `grant` and only the rights of
  those two profiles; the operation runs only for a person (`humanOnly`).
- Own mailboxes lie elsewhere than mailboxes of connections. A connection's mailbox lies in its
  room below the connection's room and in `mail-private` as well; its mails come from a drone
  that holds its rights at `mail-private`. An own mailbox lies only in its room, below
  `mail-private`. It stays private: no profile of a person names `mail-private`, so a clerk of
  `mail` does not read it. And the person, who holds `importer` only at that room, can import:
  the right to create beside an object is asked in every room the object lies in, so a second
  room (`mail-private` itself) would refuse the person's `import`. Drones and workers still reach
  it through their rights at `mail-private`.
- `sendRendered`: an attachment may be given as `{document, sha256?, mediaType?}`; a content or
  media type other than given is refused with `mail.attachment_changed` (409) and the call writes
  nothing. `fromName` with control characters is refused (`mail.bad_params`) instead of cleaned.
- Cutting: `import` refuses an uncut mail (`mail.kernel_too_old`) when the kernel reports no
  `sha256` of the stored original, instead of storing it without the duplicate check of stage 1.
  `cutMail` refuses a MIME path given twice in one report, or a part at the path of a nested
  mail stored before (`mail.bad_params`); ends a text an earlier round stored that group 1 of
  this round leaves out; and the last group reads the texts as the module's carrier, so the key
  does not depend on what the drone reads.
- Views: the mail node no longer shows `cutStatus` and `cutRound`. They are attributes of the part
  type `mail:CutRecord`, which a path at `mail:Mail` cannot name; the kernel's model refuses such
  an aspect when the catalog is loaded (`aspect.unknown_name`), so 0.14.0 does not load. The
  filters over `mail:CutRecord` show the state of a cut.
- `addSource` takes the origin `client`.
- New crate `mail-read` (`ops/read`): the reading of originals, shared with drones, with limits of
  its own (`parse_limited`) and a streaming reader (`read_streaming`).
- The interface notes say what an importer does with each answer of `import`.
