# Changelog

## 0.27.0 (2027-01-02)

The direction of a mail, and what importers say about the folder and themselves. `minKernel` stays
0.13.0-beta.7; the WIT world is unchanged. Run `upgradeStock` once after the upgrade.

- **Direction of a mail:** `mail:Mail` has `direction` (`in` received, `out` sent or written here,
  indexed) and `directionBy` (`importer`, `module`, `heuristic`), both written only by the module
  (`checkMail`; a create in a writer's identity may carry only `out` by `module`, what `draft`
  gives). Every mail the module writes (draft, reply, forward, send, `compose` with `original`,
  `sendRendered`, campaigns) is `out` by `module`.
- **`import` and `addSource` take `direction`** (`in` or `out`, else `mail.bad_direction`, 400),
  given only when the importer knows it for certain; without it the module guesses (`heuristic`):
  the folder's special-use marker, then the folder's name (the mailbox's drafts folder, else the
  common names of sent and drafts folders, case-insensitive, with any hierarchy prefix), then the
  sender against the mailbox's addresses (`out` only when none of them is among `To`, `Cc` or
  `Delivered-To`: a mail sent to oneself is received). An importer's value replaces a guessed one;
  one that contradicts an importer's or the module's value changes nothing and is recorded at the
  new `mail:Source` (`direction`, `directionConflict: true`), without an error. A mail stored uncut
  is guessed again when it is cut; nested mails are guessed from their own header.
- **`folderUse`** at `import` and `addSource`: the folder's special-use marker (`inbox`, `sent`,
  `drafts`, `trash`, `junk`, `archives`, `all`, `templates`, `outbox`, else `mail.bad_folder_use`),
  kept at the mail (`@indexed folderUse`), free like `folder`. A mail with it keeps its real folder
  name: `prepareStock` renames localized drafts and trash folders only of mails without it
  (filter `localFolder`).
- **`origin` is free text:** at `import` and `addSource` 1 to 200 printable characters, the
  importer's name and version (recommended `Thunderbird 153.9.0 / i3cm-thunderbird 0.1.96`), else
  `mail.bad_origin`; `import`, `imap`, `client` (and `send`, `deposit` at sources) keep their
  meaning. `mail:Source.origin` is a string now. No right, filter or branch depends on it. Until
  0.26.1 `import` took an unknown `origin` as `import` silently.
- **`addSource`:** a source is a place: account (without case) and path tell it apart, not the
  origin, so the same mail brought by the fetching drone and then by a mail program from the same
  folder makes no new source (either order, also a new program version). `account` is optional
  (the account of the mail's mailbox). At a mail not frozen it fills in a missing `folder`
  (new parameter) and `folderUse` and gives or guesses the direction; present values are never
  overwritten. The answer adds `direction` and `directionConflict`.
- **Stock:** `upgradeStock` gives every open mail without a direction one (`direction: {done,
  passed, protected, frozen, next}`, cursor `directionAfter`); frozen mails are counted in
  `direction.frozen` and keep none. `upgradeSending` counts such mails as stock work left.
- **Work page:** the list has a column Direction (received, sent, direction unknown), the reading
  view names it, and the choice Show keeps all, received or sent mails among those read. Sources
  show the importer's origin as written, the words of earlier versions by name. The page Mail
  stock follows `directionAfter`.
- **`freezeReady`:** archive orders count toward the page of 50 as freezes do: a run stops once
  frozen and ordered mails together reach 50 (`more: true`), so a page of mails that all need
  their archive PDF no longer writes past it within the time budget. (`freezeStock` is bounded by
  its `limit` already.)
- **Transactions:** an end answered with `order.retry` is tried again only while more than 5 s of
  the 10 s of module code are left, as a retry may wait that long for the lock again; otherwise the
  item is rolled back and left for the next run.

## 0.26.1 (2027-01-02)

A bugfix release. `minKernel` stays 0.13.0-beta.7; the WIT world and the types are unchanged.

- **`room.protected` at the last three places:** `retryCut` answers the kernel's `room.protected`
  (403, the protecting room in `params.room`) instead of `mail.not_mailbox_admin` when `may`
  refused the mailbox write because of a protection against writing (the mailbox write-protected,
  or a protected room it lies in or points to), as the other operations do since 0.25.x, but only
  to a caller who reads the mail and the mailbox; anyone else gets the refusal as before. The
  phase `depositRights` of `prepareStock` counts such a deposit in `protected` instead of
  `skipped` (the field is new there and answered only when above 0, so the answer keeps its
  shape otherwise); the phase `movedMailboxes` now also counts a mailbox that is not
  write-protected itself but whose room is, and in both phases only for a caller who reads the
  mailbox.
- **Work page: an open form closes** when another mail or another mailbox is chosen. A save under
  way is waited for first (a saved form has closed; a late answer of an earlier opening of the
  form is dropped), and a form with changes not saved yet asks (the browser's confirm, or the
  page's `ask`); "no" keeps the form and what was typed, and the page stays where it was. A reply
  whose answer comes after the mail was left opens no form, and a mail still being read does not
  replace the one a form was just opened for.
- **Work page: list and count calls share a limit of four.** The counts of the mailboxes, the list
  of the mailbox chosen (its count, its ids and its batches of mails) and the mail read share four
  places; before, the counts ran four at a time beside the list. The form, Reply and the actions
  call beside them. A list or a mail left gives up its calls, and a call without an answer within
  90 s gives up its place (with a translated message). While the page waits to leave a form (a
  save, the question), further clicks are ignored, so only one question comes.
- **Tests:** the test data are English (names, greetings, invoices, folders); German or other
  non-ASCII content stays only where a test needs it (encoded headers, file names compared without
  case, the localized drafts and trash folders the module knows), with a comment saying why.

## 0.26.0 (2027-01-02)

The work page Mail. `minKernel` stays 0.13.0-beta.7; the WIT world, the types and the operations
are unchanged.

- **Work page Mail** (`#p=mail`, the page `main` at the level `work`, icon `ui/icons/mail.svg`),
  listed for whoever holds `mail:reader`, `mail:seatReader` or `mail:mailboxUser` (directly or
  through a profile that includes one of them). It shows the mailboxes the caller reads with the
  number of mails linked to each that the caller reads (`mails.count()`, four at a time, after the
  mailboxes are shown; a limit of the kernel: up to 1000 are counted, from kernel 0.13.0-beta.9 the
  full count, so the page shows "1000+" there), and the mails of the one chosen from its end `mails` (paged with
  `I3cm-Next`, the search slot `q`, the mails that are no part of another mail). The end lists its
  links oldest first, so the page lists the ids to the end (from the count less 2,000 where the
  count is exact, else from the start; further back where fewer come), reads only the last 2,000,
  four batches at a time, and sorts them newest first; new mails and new drafts are always in the
  list. A larger mailbox says "Showing the 2000 most recent of N mails" (without "of N" when the
  count is "1000+"), a search "the 2000 most recent mails found", and "Load more" reads the 2,000
  before them. The columns: date, from or to, subject, attachments and state (draft, being sent, sending
  failed and waiting, unclear, sent, failed, received, frozen). A mail shows its header, its
  Markdown text through the frame's sanitizer with images as their text, or its plain text (the
  HTML text is never read), its attachments as links to their documents, its sources and the line
  of a protecting room; a text that cannot be read is a failure shown there, not "no text".
  Reply and Reply to all (`reply`, which names who wrote and quotes no text, then `draft` with
  `answering`; Reply to all adds the plain addresses of To and Cc as Cc, without the mailbox's own
  `smtpAccount`, `sendFrom` and `account`, and names the entries left out), Forward (`forward`),
  New mail (`draft`) and Edit draft (one order: recipients, `recipients`, subject and `title`, and
  the text `dms:md` only when it changed, against the version read; after a conflict "Read the
  draft again" takes the newer value of every field one did not change, keeps one's own changes
  and names the fields changed on both sides; addresses that are no plain address, as the module
  takes one, are refused before the call) go through the form `<mail-compose>`; Send (`send`) and
  Take the sending back (`withdrawSending`) are the frame's `<base-action>`, built once per mail;
  their answer and its warnings stay under the mail after its state changed. A forward draft lists
  what `forwarded` sends along, and the column Attachments counts it. Without a mailbox the page leads to My mailbox. Refusals stay in the
  page, `room.protected` with the line of the protecting room.
- **Keys of repeated calls:** the operation form and the page calls with a kept key
  (`RetryKeys`) follow the frame's rule: the key (and a secret) stay for the same values after no
  answer, after 409 `idempotency.in_progress` and after a gateway's 502, 503 or 504 without an
  error id; every other answer, a 503 with an error id (`tenant.syncing`) too, spends the key, and
  changed values get a new one; the dry run keeps a key of its own.
- **Documentation:** `docs/user/README.md` describes the page; the operator documentation and the
  README list it with who sees it.

## 0.25.1 (2027-01-02)

Fixes on 0.25.0. `minKernel` stays 0.13.0-beta.7; the WIT world and the operations are unchanged.

- **`linkMailboxRoom` under a protection of the mailbox's room.** A mailbox that deposits with
  the password also lies in the work room `mail-work/imap-proposal`: it carries no `protectedBy`
  when its room is protected, yet the kernel refuses a caller whose right lies only inside the
  protected room. Such a caller, when it reads the mailbox, now gets `room.protected` (403, the
  protecting room in `params.room`) instead of `mail.not_mailbox_admin`; one who cannot read the
  mailbox gets the refusal as before. The page Mailboxes shows the line of the protecting room
  when `protectedBy` is set, and otherwise, where `_may` says the caller may not write the
  mailbox and a room of it is protected, the note "Writing only through an unprotected room of the
  mailbox". The rooms asked are those the mailbox lies in (without the work rooms) and the room it
  points to, only after `may` said no.
- **`createMailbox` with a protected `parent`** answers `room.protected` to a caller who reads
  the room, instead of `rights.denied`.
- **`addSource` under a protection** answers `room.protected` (403) to a reader of the mailbox,
  by the rule of `import`, instead of `mail.not_importer`. It also compares `path` as `import`
  cleans a filename (NFC, no path, no leading dots or spaces, at most 200 bytes), so an importer's
  own provenance recorded without a folder is found again and no extra source is made; what it
  stores is unchanged, so earlier sources stay valid. The filename form counts only for a mail
  imported without a folder, so a further folder (`INBOX/Archive` to a mail from `Archive`) is
  still recorded. `params.id` of the refusal is the mail given: a reader of the mailbox learns that
  the mailbox is protected, nothing about other mails.
- **`prepareStock`, phase `deniedMailboxes`,** counts `done` only for a mailbox it takes out of the
  work room; one that does not lie there counts in `passed`, so a second run is empty. The
  placing phases `mailboxes`, `smtp` and `deposits` count an object already in place as `passed`.
- **Pages:** the operation form gives the focus back to the button that sent, and after a
  refusal without a field to the failure line; Mail stock keeps its buttons, status line and
  answers across calls, so a focused "Stop" keeps the focus and an opened list stays open;
  Mailboxes keeps the focus on a switch or "Save" when the detail is drawn anew and wires the
  form for a new mailbox before it is put into the page (it no longer asks the frame for `api`);
  My mailbox reads the client mailboxes page by page instead of at most 500; the style of the
  pages stands once in the code; a stock call or the switch order sent again after a network
  failure keeps its `Idempotency-Key`. The operation form, and these calls, treat 409
  `idempotency.in_progress` (the same sending still running at the server) as a network failure:
  the key stays for the same values and the secret stays filled; every other answer, also
  `idempotency.conflict`, spends the key. The dry run, with its own key, alike.
- **Documentation:** `integrity.not_unique` is no answer of `import` since 0.13 (two imports of
  the same mail at the same moment are both stored); the nesting depth is no limit of the
  module's own reading; in the classes of the importers' answers the transient kernel ids
  `order.aborted`, `order.retry`, `tenant.busy`, `version.changed` and `idempotency.in_progress`
  are `retry`, and `module.upgrade_pending` and `lock.held` are `wait`, never `skip` for good; an
  `upgradeStock` queue whose cursor is left out begins again.

## 0.25.0 (2027-01-02)

Pages for the browser frame of kernel 0.13.0-beta.7. `minKernel` stays 0.13.0-beta.7; the WIT
world and the operations are unchanged.

- **Mailboxes** (module administration, for whoever may write mailboxes): a list of the
  mailboxes with search (name, access, server and account, `fetch`, `depositWithPassword`, a
  mailbox connection, write protection), "New mailbox" with every parameter of `createMailbox`, and
  at a mailbox the two switches (one update against the version read; a conflict keeps the
  switches), the line of the protecting room, "Link to its room" (`linkMailboxRoom`, called on with
  its cursor while a move needs more) and the seats of its room.
- **Mail stock** (module administration): `prepareStock`, `upgradeStock` and `freezeStock` (with a
  dry run) called again with the cursors of their answers (`next`, for `upgradeStock` also
  `inbox.next` and `flags.next`) until none is left, by "Continue" or by themselves with "Stop";
  each answer and the totals are shown, with the first failure. An answer `busy: true`, or a
  cursor named again without work done in between (the call that makes the room of letterheads
  names its cursor again and goes on), makes the automatic run wait with the cursor kept, for
  "Continue". A dry run is marked as one; starting a run again stops the one under way.
- **Letterheads** (module administration): the letterheads of earlier versions and whether
  `prepareStock` brought each over to `tpl`, with the way to `tpl`. The profile `mailboxAdmin`
  now reads `mail:Letterhead` for it.
- **My mailbox** (own settings, for whoever may make an own mailbox): whether the person has an
  own mailbox, and `createOwnMailbox`.
- **An operation form and a principal picker of the module** (`<mail-operation-form>`,
  `<mail-principal-picker>`) following the interface of the frame's to come, meant to be exchanged
  by the tag once the frame brings them (not yet tried against them): fields from a schema (a field
  without `kind` is text, an unknown kind is an error of the schema, `form.bad_schema`), only set
  fields sent and text as written, numbers as decimals only and dates as real `YYYY-MM-DD`,
  `values` read as raw values without secrets, a new `Idempotency-Key` per sending (kept for a
  repeat after a network failure; a dry run has keys of its own and always sends its parameter
  true), an `ask` that may answer a Promise, secrets set as a property only and emptied after an
  answer of the server to a real sending, after success or `reset()` the values set last and the
  defaults again, `form.no_api` without `api` and the event `i3cm-operation-form` when connected
  without it, refusals at their field and the line of a protecting room; the picker gives `chosen`
  (`{id, label, kind}`), chooses the first hit on Enter and never sends the form with it. While
  the question before sending is open the form is locked and sends the body asked about; another
  `operation` asks the frame for its texts again. The picker says `resolved` when names of preset
  ids were read, fires `change` only when the value changed, treats hits as stale while a newer
  search is on its way, and on its own asks the frame for `api` (`picker.no_api` without it).
- The CI runs the checks of the page declaration and the component tests with Node against the
  frame of the kernel checkout.
- The refusal of `createConnectionMailbox` no longer names the connection's owner and drone; the
  documentation says that the connection's module gives its caller the right. The first origin of
  a mail, which `import` records in `mail:Imported`, is listed as built.

## 0.24.0 (2027-01-02)

Follows kernel 0.13.0-beta.7: stricter room protection, `protectedBy` on objects, a room kind
given later outside the lifecycle hook and the hook's `report`. Built against kernel
0.13.0-beta.7; **`minKernel` rises to 0.13.0-beta.7**, with the new kernel features
`room-kind-later`, `object-protected-by` and `hook-report` in `kernelFeatures`. The WIT world is
unchanged.

- **Only own placements lift a protection.** From kernel 0.13.0-beta.7 an object none of whose own
  placements lies outside a protected area is write-protected, also when its whole or a placement
  rule puts it into an unprotected room (an attachment through its mail), and it is not placed or
  moved elsewhere. Where the module's own check of a right refuses, it now answers `room.protected`
  with the object's `protectedBy`; for an object that is not write-protected but refuses a caller
  whose rights lie only inside a protected area it reads the protection of the object's rooms, as
  before.
- **`room.protected` is 403 on every path.** Through module operations and for a failed attempt
  reported without a lock (`fail`) the kernel answers 403 now, no longer 400 or 404. At an object a
  drone holds work on it is a fault of operation (a room was protected while work was open): report
  again later; the sending drone keeps its journal after the SMTP server accepted a mail.
- **The runs over the stock pass over what a protection keeps them from writing.** `prepareStock`,
  `freezeReady`, `freezeStock`, `convertStock`, `upgradeStock`, the inbox upgrade and the passes of
  `linkMailboxRoom` pass over write-protected objects and operations into, out of or on protected
  rooms, count them (`protected`; moves of mails in `left` with the reason `protected`; `freezeStock`
  in `skippedFor.protected`), move their cursor on and take them up again once the protection is
  lifted, without failing and without a log line per run. A freeze the kernel refuses with
  `room.protected` because a part lies in a protected area counts the same. A moved mailbox keeps
  its `movedFrom` while a mail is left for a protection. `convertStock` reads on over pages of
  passed mails only (at most 10 per run). The phase `seats` leaves a protected room as it is
  (`refused.protected`).
- **`prepareStock` gives the rooms `setup` passed over their kind.** A mailbox room the lifecycle
  hook passed over because it was protected gets the room kind in the new phase `roomKinds` of
  `prepareStock` (after `channel`, before `seats`) once the protection is lifted, as the module's
  carrier, for mailboxes the caller may write and rooms the carrier made itself (kernel feature
  `room-kind-later`). A room still protected is counted in `protected`, one someone else made in
  `notOwn`. Cursors of earlier versions go on where they were.
- **`setup` reports what it passed over.** The last section of the lifecycle hook answers
  `report: {protectedRooms, hint?}` (kernel feature `hook-report`), the rooms passed over for a
  protection in all sections (counted in `state.protectedRooms`) and that `prepareStock` gives them
  their kind; the kernel logs it (`lifecycle hook report`) and, for a sync run as a job, names it
  in the job's report (`modules`).
- **Mailbox switch `fetch`.** A mailbox administrator holds a mailbox back from fetching with
  `fetch: false`; missing or `true` means fetching. `createMailbox` takes it. The new filter
  `fetching` lists the mailboxes a fetching drone is to fetch: `fetch` not `false`, no mailbox
  connection, no person's own mailbox (`access` `client`). The switch takes effect once the
  fetching drone reads that filter; it has no effect on mailboxes of a mailbox connection or with
  `access` `client`. `import` does not refuse a mailbox with `fetch: false`: mails of a fetch under
  way still arrive.
- **`may` under a protection.** From kernel 0.13.0-beta.7 `may` answers `false` for a
  write-protected object. Where a run finds no right, it asks for the protection and counts such
  an object as `protected`, not as `skipped` or `notWritable` (`roomKinds`, `rooms` and the other
  phases over mails of a mailbox, `movedMailboxes`, `freezeStock`, `freezeReady`). The stock runs
  (`freezeStock`, `upgradeStock`, the phase `letterheads`) still refuse a caller who may write
  none of the mailboxes, also when a protection is the reason: lift the protection first.
  `linkMailboxRoom` answers `room.protected` for a write-protected mailbox instead of
  `mail.not_mailbox_admin`. The phase `recheck` also passes over open mails with a re-check order.
- **Known limit under a protection.** The runs pass over what they can check beforehand
  (`protectedBy` of an object, the protection of a room). What they cannot check is the work of
  `dms` on the loose objects of documents (page images, unpacked parts) when it aligns rooms or
  moves a channel's documents: should `dms` refuse one for a protection, the call fails and the run
  answers the same cursor again. Lift the protection, then run again.
- **The phase `recheck` of `prepareStock` moves on over a large stock.** It paged through
  `recheckCandidate`, whose `_content.size` lies on no index: on a stock of a million mails each
  call got one candidate and then ran out of time. It now pages through the new filter
  `recheckScan` (every top mail, 200 per page), takes the candidates by the size the page names and
  reads on over pages without any (at most 25 per call, within the time budget). A cursor
  `recheck:<id>` of an earlier version goes on after that mail.
- **A run stops at `order.aborted`.** Should a run over many items meet `order.aborted` (the
  database aborted the call's order; nothing written after it lasts), it ends with its `next` as
  for a busy kernel instead of counting every further item as refused.

## 0.23.1 (2026-12-31)

A fix release. Built against kernel 0.13.0-beta.6; `minKernel` stays 0.13.0-beta.6.

- **Fixed: an upgrade under a protected room no longer hangs.** The lifecycle hook `setup` gives
  the rooms of mailboxes made before 0.22 the room kind in one order per section. A room protected
  against writing refused that update with `room.protected`, the whole section failed, and the
  tenant waited with `module.upgrade_pending`. The hook now reads the protection of each room as
  its carrier and passes over a protected one (or one whose protection cannot be read): it is
  counted in the new answer field `protectedRooms` and logged, and the cursor moves on; until the
  room has its kind the phase `seats` of `prepareStock` refuses it with the reason `room`.
  Lift the protection of mailbox rooms before the upgrade. A room skipped because it was protected gets its kind with a later module version, which catches up in `prepareStock` once the kernel allows it (kernel 0.13.0-beta.7). The key of the sealed cursors in a protected module room was already
  asked for first and is passed over (`cursorKey: {error}`).

## 0.23.0 (2026-12-31)

Follows kernel 0.13.0-beta.6: rooms protected against writing, deactivated accounts that take no
seat, and deadlines for the requests of module transactions. Built against kernel
0.13.0-beta.6; **`minKernel` rises to 0.13.0-beta.6**, with the new kernel feature
`host-room-protection` in `kernelFeatures`.

- **`room.protected` reaches the caller.** Kernel 0.13.0-beta.6 protects rooms against writing
  (403 `room.protected`), and `may` answers `false` there. The module asks `may` before it
  writes, so under a protection `import` answered `mail.not_importer`, `send`
  `mail.not_a_mail`, and the drones' reports `mail.not_dispatcher`, `mail.not_depositor` and the
  like. Where such a check refuses a caller who reads the object, the module now reads the
  protection of the object's rooms (`room-protection`, WIT `i3cm:module@0.13.0` of kernel
  0.13.0-beta.6; the protection of a work room as the module's carrier) and answers the kernel's
  `room.protected` instead: `import`, `send`, `cancelSend`, `sent`, `beginAttempt`,
  `recordAttempt`, `withdrawSending`, `beginDeposit`, `deposited`, `storeArchivePdf`,
  `attachArchivePdf`, `addTnefParts`, `cutMail`, `failCut` and the re-check reports. A caller
  who does not read the object gets the module's refusal as before. `room.protected` is
  transient: report again later, never redo the work outside. A drone that loses its journal
  while a report waits for a protection, and reports the attempt `unclear` at last, may make an
  order with `resendIfUnclear` send twice.
- **Deactivated accounts are not seated.** Kernel 0.13.0-beta.6 refuses to seat a deactivated
  account (`seat.holder_invalid`, reason `deactivated`), which would abort the whole call.
  `createMailbox` returns such a reader in `readers.notSeated`; the phase `seats` of
  `prepareStock` keeps the old assignment of such a holder and counts it in `refused` (`holder`),
  as other holders that cannot be seated.
- **`upgradeStock` is faster in the phase `imported`.** It wrote each mail in a transaction of
  its own (about seven mails a call); it now writes up to ten in one. A bundle the kernel refuses
  is written again mail by mail, as before; `tx.too_many` and `server.busy` stop the call before
  the bundle. The answer and the cursor keep their form: an `inboxAfter` of 0.22 goes on the same.
  `freezeStock` still writes each mail in a transaction of its own (each expects the version it
  read).
- **A request that runs into the deadline ends the run.** Since kernel 0.13.0-beta.6 a write of a
  module transaction that waits for a row lock is cancelled at the deadline of the module code
  (`module.timeout`) instead of after 5 s. The runs that write each item in a transaction of its
  own (`freezeReady`, `freezeStock`, `convertStock`, `upgradeStock`, the letterhead phases) now stop
  there as for a busy kernel and answer with their `next`, instead of passing over the item.
- **Depositing with a password needs a switch; OAuth is not deposited in.** The new mailbox
  attribute `depositWithPassword` (boolean, off when missing; `createMailbox` takes it) decides
  whether drafts are deposited with the mailbox's IMAP password (`access` `imap-password` or
  none). Without it, and always for `access` `imap-oauth`, `depositPreview`, `deposit` and
  `beginDeposit` answer `mail.no_deposit_way` (`reason` `password` or `oauth`; the hint names the
  switch), and the filter `reachedOverImap` leaves the mailbox out of the drone's work room.
  DavMail and mailboxes of a mailbox connection are deposited in as before. The switch is a safe
  default only; it says nothing about which servers a password may go to. **Mailboxes reached with
  an IMAP password stop depositing until a mailbox administrator sets the switch.** Queued
  deposits of a mailbox that may no longer be deposited in are ended by the module: `failed` with
  `depositError` `{class: "target", code: "mail.no_deposit_way"}`, or `unclear` when an append was
  begun; right after an update that writes `access`, `depositWithPassword` or `connection` (new
  hook `endDeposits`, in the order of the update, at most 20; a deposit the drone holds locked
  refuses the update with `lock.held`), and otherwise by the new phases `deniedMailboxes` (the mailbox
  out of the work room) and `depositRights` of `prepareStock`.
- **Upgrade with the depositing drone stopped.** The switch can be set only after the upgrade:
  stop the depositing drone, upgrade, set the switches, run `prepareStock`, start the drone.
  Otherwise queued deposits of password mailboxes end `failed`. `depositJob` hands out no job for a
  mailbox that may not be deposited in (unless an append was begun, so that the drone searches).
- **`room.protected` for drones and clerks assigned without a room.** The protection of a room of
  the module's own (below `mail`, `mail-private`) is read as the carrier when the caller reads the
  object but cannot ask about its room, so the fetching drone and a clerk assigned at `mail` get
  `room.protected`, not `mail.not_importer` or `mail.not_a_mail`. For a mailbox of a mailbox
  connection `import` also asks `mail-private`, where its mails are created. A drone that does not
  read the object it reports on gets the module's refusal (no probing whether an id lies in a work
  room).
- **Deposits.** A late `deposited` for an unclear deposit that froze with its mail is refused with
  `mail.not_deposit_queued` (`frozen: true`) instead of the kernel's `object.frozen`. A repeated
  report (`repeated: true`) answers `folderMismatch` from the stored values against the target
  (it always said `false`). `beginDeposit` writes `begun.at` to the millisecond; the echo is
  compared as an instant, so a note in whole seconds of 0.22.4 still matches. A `retry` or
  `failed` after `unclear` stays `mail.not_deposit_queued` (now documented).
- **Duplicates.** Stage 2 at the end of a cut links a twin in the same room even when the cutting
  drone does not read it (without naming it): the mail cannot hold the key beside its twin, so
  without the link it kept no record of it. The filter by the caller's reading is documented: a
  later reader may find a duplicate without `duplicateOf`, but with its key.
- Docs: the table of answers for importers names `room.protected`,
  `mail.connection_unavailable` and `mail.connection_unplaced`; the lock waits follow kernel
  0.13.0-beta.6; an upgrade note for 0.23.

## 0.22.5 (2026-12-30)

A small fix release. Built against kernel 0.13.0-beta.5; `minKernel` stays 0.13.0-beta.5.

- **Security: `duplicateOf` names only an original the caller reads.** An `import` into a mailbox
  that stored the mail uncut searched originals in other rooms as the module's carrier and named
  the first one found in its answer, whether or not the caller could read it. The answer now names
  and links only an original the caller reads; when it reads none, the answer carries `null` and
  no `duplicateOf` link is written. Stage 2 at the end of a cut (`cutMail`) does the same for the
  cutting drone.
- **Fixed: the room of a connection's mailbox.** `createConnectionMailbox` put the mailbox's room
  below the first room the connection lies in, which could be a person's task folder. It now uses
  the room of the connection's own placement (`origin` `own`). A connection with no room of its
  own, or with more than one, is refused with the new error `mail.connection_unplaced` (422,
  class `stop`).
- **Fixed: `addSource` after a retried import.** When an importer lost the answer to an import and
  tried again, it got `mail.duplicate` for its own mail and recorded the same provenance again as
  a source. `addSource` now writes nothing (`created: false`, `source: null`) when origin, account
  and path equal the mail's own `mail:Imported` values (`importedVia` `import`, `imap` or
  `client`; `stock` and `recheck` never match), both sides cleaned alike and the account compared
  without case. An absent `path` is not guessed: the importer gives the same folder it gave at the
  import (without one, the filename). The `mail.bad_params` text of `origin` names `client`.
- Docs: `mail.cannot_freeze` is checked on every import, `Trash` and `Drafts` included; an
  unreadable connection is `mail.connection_unavailable`; an unknown `origin` of `import` is taken
  as `import`; the ingest rooms of a connection mailbox are only `mail-private`.

## 0.22.4 (2026-12-30)

Depositing a draft no longer repeats an append blindly: with a drone that follows the contract,
an append that began is never repeated without first searching for it. Built against kernel 0.13.0-beta.5; `minKernel` stays
0.13.0-beta.5.

- **Fixed: a lost `deposited` report could put a second copy into the drafts folder.** The drone
  searched the folder for `X-I3cm-Deposit-Id` before appending; when the report of an append was
  lost and the person had meanwhile sent or moved the draft, the next holder did not find it and
  appended it again. Now the drone notes right before its `APPEND` that it begins
  (**`beginDeposit {id}`**, recorded as `begun: {at}` at the deposit, written expecting the
  version read and with the locks the call presents: a deposit locked by a lock the call does not
  present is refused with `lock.held`; repeated, it writes nothing and answers
  `repeated: true`). `depositJob` hands the note to the next holder as `begun`; that holder
  searches and never appends.
- **New deposit status `unclear`.** `deposited` takes `status: "unclear"`: an append was begun and
  the drone cannot tell whether the draft lies in the folder. The deposit ends (it leaves
  `needsDeposit`, `readyToDeposit` and the work room) and a person decides with a new
  `depositPreview`. A late `deposited` for an unclear deposit is still taken. A differing
  `uidValidity` forgets the recorded drafts folder, as for `failed`. The same `unclear` or
  `deposited` report again answers `repeated: true` and writes nothing.
- **`deposited` takes `written` (boolean) with `retry`, and `begun` (the echoed time of the
  reporter's own note).** `failed`, and a `retry` with `written: false`, clear `begun` only when
  they echo its time (compared as a point in time): only the holder that wrote the note can say
  nothing was written. Without the echo a `retry` counts as a plain `retry` and a `failed` ends
  `unclear`. A `retry` without `written` keeps `begun`, and a deposit whose attempts run out while
  `begun` is set ends `unclear` instead of `failed`. A folder or UIDVALIDITY mismatch while
  `begun` is set, or on a late `deposited`, ends `unclear` (the note kept), not `failed`.
- `freezeStock` makes a queued deposit with `begun` `unclear` instead of `failed`.
- mail does not enforce `beginDeposit`: a drone that never calls it is served as before. **Upgrade
  mail before the depositing drone:** a drone that calls `beginDeposit` needs mail 0.22.4.
- Docs: the `sendJob` answer in the README matches the operations reference; `mail.no_sender`
  from `sendJob` is described as what it is (a mail of no mailbox); decision 0003 notes that job
  operations may write.

## 0.22.3 (2026-12-30)

A mailbox without an SMTP server sends nothing, on every way. Built against kernel 0.13.0-beta.5;
`minKernel` stays 0.13.0-beta.5.

- **`sendRendered` refuses a mailbox without `smtpServer`** (`mail.no_smtp`, as `send` does), and
  queues nothing. Until now it queued such mails and left the choice of a server to the drone.
- **`sendJob` gives no job without the mailbox's `smtpServer`.** A mail queued before the server
  was removed (or queued by an earlier `sendRendered`) is refused with `mail.no_smtp`, final for
  the mail: the refusal carries `params.attempt` and `params.final: true`, and the drone reports
  the attempt `failed` and `final`, as for `mail.no_recipient`. Set the server and send the mail
  again. A mail of a paused or cancelled campaign keeps its answer. A mail whose earlier attempt
  was begun and never reported may have gone out: `sendJob` records that attempt `unclear` (never
  resent) and answers `{state: "unclear", send: false}`; a person decides.

## 0.22.2 (2026-12-30)

Moves the people of earlier versions onto the seats of the mailbox rooms, and names those seats
after roles. Built against kernel 0.13.0-beta.5; `minKernel` stays 0.13.0-beta.5.

- **Seats renamed: their names now name roles.** The seats of the room kind `mail:mailbox` are
  `informed` (Informed / Informierte, was `reader`), `handler` (Handlers / Bearbeiter, was
  `drafter`), `responsible` (Responsible / Verantwortliche, was `sender`) and `owner` (unchanged).
  The rights behind them are unchanged: the seats carry the same profiles `seatReader`,
  `seatDrafter`, `seatSender` and `seatOwner`. The profiles `mail:reader`, `mail:drafter`,
  `mail:sender` and the mail attribute `sender` keep their names. `readers` of a mailbox is derived
  from the four new seats (`@seat`); `createMailbox {readers}` seats on `informed`, and its answer
  names `"seat": "informed"`. Callers that name a seat (`/v1/rooms/{room}/seats/{seat}/holders`)
  use the new names. The pre-releases 0.22.0-alpha.1 and 0.22.1 are no upgrade source: this
  version has no migration for rooms they set up. Holders they seated on `reader`, `drafter` or
  `sender` stay on those seats only as far as the kernel keeps a seat the module no longer
  declares; such holders no longer count in `readers`. Upgrade from 0.21 or earlier.
- **`prepareStock` has a new phase `seats`** (after `channel`, before the mailboxes and mails),
  meant for the tenant administrator: per mailbox room, in pages within the call's budget (at
  most 25 rooms and 90 operations per call, all writes of a call in one transaction, so they
  succeed or fail together; a room the call
  does not finish is taken up again by the next one), each assignment of `mail:reader`,
  `mail:drafter` or `mail:sender` there has its holder seated on `informed`, `handler` or
  `responsible` and then ends; at an own mailbox (`server` `client`, below `mail-private`) whose
  seat `owner` nobody holds, the one account holding the assignments `createOwnMailbox` of an
  earlier version made there is seated on `owner`, and those assignments end (while the owner is
  not clear or cannot be seated, they stay as they are). Seating and ending of a room happen in
  one order in the caller's name, so a holder keeps reading the mailbox throughout; the
  caller needs `grant` on memberships and assignments at the room and the seat's rights there
  (the tenant administrator has them). What would refuse that order is asked first and left as
  it is, counted in `refused` by reason (`grant`, `rights`, `holder`, `mask`, `profileRooms`,
  `owner_unknown`, `room`, `more`), the first in `firstRefusal` (its mailbox only when the caller
  reads it). The counts are of rooms; rooms where the caller may not grant and sees nothing to
  move count in `unchecked` (not examined, not done). Holders already seated are not seated again, and a second run changes nothing. This
  replaces the manual steps of the upgrade to 0.22 (operator guide); the backed-up `readers`
  remain a decision of the operator. New named filter `withRoom`.
- **`freezeReady` keeps its position when the kernel is busy.** A failure of its first query
  sent the schedule back to the start whatever the cause. Only the kernel's refusal of the query
  itself (`query.bad_after` and the other `query.*` errors) does so now; a busy kernel or a
  timeout fails the run and keeps the stored position for the next one.
- **Docs.** The operator guide names `mail-smtp` as the signed release asset it is since 0.22.1.
  `skippedFor.waiting` of `freezeStock` is never set since 0.22.1 (an uncut mail is passed over as
  not due); the key stays, always 0.
  From kernel 0.13.0-beta.6 an object has at most one whole: the developer and tenant-admin
  guides say that an attachment or mail is already part of its mail, so filing it into a `dms`
  archive takes a reference (such as `concerns`) or a clone, not `container` (mail never sets it).

## 0.22.1 (2026-12-30)

Fixes the stock runs and the schedule `freezeReady` on large tenants. Built against kernel
0.13.0-beta.5, as was 0.22.0-alpha.1; `minKernel` stays 0.13.0-beta.5.

- **Stock runs page through cheap filters.** The kernel tests an attribute of an attached type
  (`mail:SendLog`, `mail:Imported`, `mail:CutRecord`) in a filter with a subquery per mail. On a
  tenant with about 100 000 mails the first call of `upgradeStock` ran in the database for more
  than five minutes (the filter `importedStock` over `outcome`), and the schedule `freezeReady`
  ran past its time (`readyToFreeze` over `importedAt`, `outcome`, `bounceUntil`, `bouncedAll`).
  The module's runs now page through new filters over the mail's own data and check the rest per
  mail from the page the kernel answers, passing over the candidates that do not match, within the
  call's budget. A stock run hands out its cursor (`next`) past them, so the next call goes on
  behind them; the schedule `freezeReady` keeps where it stopped and goes on from there in its
  next run (see below):
  - `freezeReady` and `freezeStock` (runs, dry runs and `count`) page through `freezeCandidate`,
    which leaves out `_freezable` as well: the kernel tests it with a recursive query over the
    parts per mail (some 20 ms per mail on a tenant with 100 000 mails, and with all mails frozen
    but few the planner ran it for every mail). The work types and open failures on the mail
    itself are checked from the page; a mail held open by anything else (a part or a type of
    another module, or a failure the module cannot read) is passed over when the kernel refuses its
    freeze (`object.no_freeze`). A dry run and `count` cannot ask the kernel that and count such a
    mail as one to freeze, and a mail whose archive PDF is wanted may get its archive order while
    it is still held open that way;
  - the phase `imported` of `upgradeStock` pages through `importedCandidate`;
  - the phase `recheck` of `prepareStock` pages through `recheckCandidate` and passes over the
    uncut mails;
  - the phase `rooms` of `prepareStock` reads on past pages whose mails all lie in place (up to
    40 pages per call within its budget), instead of answering one page of 50 per call.
  Apart from the two cases named above, what each run does to a mail is unchanged.
- **`freezeReady` goes on where it stopped.** Candidates that are not due (sent mails in their
  wait for bounces, mails with work left, mails the kernel refuses to freeze) now lie in the pages
  the schedule reads; starting every run at the head of the filter, a few thousand of them could
  use up its budget before it reached a due mail. A run now keeps the id of the last candidate it
  looked at in the tenant's `mail:CursorKey` (new attribute `freezeAfter`; the module's carrier may
  now write that object) and the next run begins after it. A run that reaches the end goes on from
  the start, up to the first candidate it has already looked at; a position the kernel no longer
  takes sends it back to the start. The filters `readyToFreeze`, `importedStock` and
  `recheckStock` stay as they were for other readers, as do the public lists `imported`,
  `created`, `sent`, `sendFailed` and `bounced`, which are slow on a large tenant when they
  match few mails (see the operator guide).
- **Unknown parameters are refused.** `upgradeStock` and `prepareStock` refuse a parameter they do
  not know with `mail.bad_params` naming it (`params.param`), as `freezeStock` did; a misspelt
  cursor no longer starts every call from the beginning.
- **A tenant without mailboxes and mails.** `upgradeStock` and `freezeStock` answer a caller who
  may create mailboxes at once with nothing done and `next` null, instead of
  `mail.not_mailbox_admin` or `rights.denied`, when the tenant has no mailbox and no mail. Mails
  without a mailbox (imported into a room) are a stock of their own: with any mail the runs refuse
  such a caller as before.
- **The way module `mail-smtp` is released.** The release workflow packs `ways/mail-smtp` with the
  kernel's `pack.mjs`, signs it with the same key as `mail` and attaches
  `mail-smtp-<version>.tar.gz`, `.tar.gz.sig` and `.json` to the release of the tag. It is not
  uploaded to the module registry.
- Version 0.22.1 for `mail`, `mail-smtp` and `mail-imap`.

## 0.22.0-alpha.1 (2026-12-29)

Built against kernel 0.13.0-beta.5 of `i3cm-base` (the WIT `i3cm:module@0.13.0` with
`seat-holders`, `seats-of` and `may-caller`; the component imports `seat-holders` and
`seats-of`). **Requires kernel 0.13.0-beta.5 or later** (`minKernel`) with the features
`room-kinds`, `seats` and `query-room` (named in `kernelFeatures`; a kernel without them refuses
the module at load), and `dms` 0.7.0-alpha.22 or later as before.

- **`minKernel` rises to 0.13.0-beta.5**, the first kernel release with room kinds and seats. The
  module's hooks rely on what it brings beyond them: the hook parameters `new` (links the kernel
  makes for a new object) and `deletedWith` (parts deleted with a whole of another module), seat
  groups that end with their room, and the end of a reference with a maximum checked at each
  link. These come with the version, not with a feature; the features the module names are
  `room-kinds`, `seats` and `query-room` (see below). CI checks the types with the typecat of that
  kernel, at the tag v0.13.0-beta.5.

- **Mailbox rooms are of the room kind `mail:mailbox`.** The module declares one room kind
  (`roomKinds` in `module.ts`): it serves `mail:Mailbox` over `room`, is a folder that shows only
  mails, and has four seats: `reader`, `drafter` and `sender` (filled by whoever may grant
  memberships at the room and holds the seat's rights there) and `owner` (one account, the person
  whose own mailbox it is). The seats give the new flat profiles `seatReader`, `seatDrafter`,
  `seatSender` and `seatOwner`, the rights of `reader`, `drafter`, `sender` and `importer` at the
  mailbox's room. `createMailbox`, `createOwnMailbox`, `createConnectionMailbox` and
  `prepareStock` create every new mailbox room with the kind and `base:Folder`. The profiles
  `reader`, `importer`, `drafter`, `sender` and `clerk` stay unchanged for direct assignments.
- **`readers` is derived (interface break).** `mail:Mailbox.readers` is now
  `@seat("mailbox", ["reader", "drafter", "sender", "owner"])`: the kernel writes it from the
  holders of the four seats, and nobody else may write it (`attribute.derived`). `mailboxAdmin`
  no longer reads `base:Carrier` for naming readers. Whoever wants a reader seats them
  (`POST /v1/rooms/{room}/seats/reader/holders`). The stored names of earlier versions are
  overwritten when the kernel first derives the field; save them before the upgrade if they are
  still needed.
- **`createMailbox {readers}` seats the readers in the caller's name** on the seat `reader`, when
  the caller may grant memberships at the new room and read the new mailbox; only groups and the
  accounts of persons and drones the caller reads as such (no seat groups, no other agent
  accounts) are seated: the module judges them in the caller's view, in whose name the seats are
  ordered. An agent a person invited cannot hold a seat, and the record that tells such an agent
  lies where the caller may not read it, so a refused seat would abort the whole call: every
  agent account but a drone's is left to the seats of the room. The others come back in `readers.notSeated` (with
  `seat`, `kind`, `room` and a hint) and are stored nowhere; the answer adds `seated`. The kernel
  still checks the limits of granting on the seat's profile and may refuse the whole call
  (`grant.beyond_own`).
- **`createOwnMailbox` seats the owner.** The carrier `owner` seats the calling person on `owner`
  of the new room (`ownerGrant` now grants `base:GroupMembership` at `mail-private`, not
  `base:Assignment`, and reads accounts and groups, `base:Carrier`, at the root room: the kernel
  seats no holder the seating identity cannot read); no assignments of `mail:reader` and `mail:importer` are made any more. The
  person's own mailbox is the one at whose room the person itself holds `owner` (`seats-of`, not
  through a group): a mere reader of someone's own mailbox no longer finds it as theirs. The answer
  names `seated` instead of `assigned`.
- **The room of a deleted mailbox goes with it, unless something is in the way.** Kernel
  0.13.0-beta.5 ends a room's seat groups, their memberships and assignments with the room, so
  the hook `dropMailboxRoom` (after the delete of a mailbox) deletes the room as the carrier, in
  the same order. A refused delete would abort that whole order, the delete of the mailbox
  included: the kernel has no savepoints, and the room cannot go in a transaction of its own (its
  delete ends memberships, which no transaction writes). So the hook writes the delete only after
  every check that can refuse it, and otherwise leaves the room as it is and lets the mailbox go:
  the room must be of the kind `mail:mailbox` with no other live mailbox pointing to it (else
  `kind`, `in_use`); the carrier must be allowed to delete it (`rights`); only the room's own seat
  groups, their assignments and memberships may lie there, since ending any other group,
  assignment or membership (a direct assignment of `mail:reader` from before the seats, a
  membership in a group of another room) needs the right to grant it, which the kernel's trial
  does not ask and the carrier does not hold (`grants`; read with `query` and the filter key
  `room`, kernel feature `query-room`, now in `kernelFeatures`; `grants_unknown` where the carrier
  cannot read them, in rooms outside `mail` and `mail-private`, or when there are too many to
  read); and the kernel's trial (`blockers`) must find nothing in the way (live references,
  objects left in the room, locks, frozen objects; `not_empty`, `referenced` or the trial's error
  id, such as `grant.reserved` when an agent a person invited deleted the mailbox). A room left standing keeps its seats and their holders. The new last phase
  `leftRooms` of `prepareStock` lists such rooms (`rooms`, `reason`, `roomsOthers`, and `reasons`:
  for each room named, the code above as the module finds it at that call, or `clear` when nothing
  stands in the way any more), and
  whoever may grant there ends what is in the way, unseats the holders and deletes the room. The
  carrier `system` holds `create` and `read` on `base:Room` and `base:Folder` at the root room,
  `delete` on them only at `mail` and `mail-private`, and reads `base:Group`, `base:Assignment`
  and `base:GroupMembership` there. It no longer reads accounts and groups (`base:Carrier`) at the
  root room: the readers are seated in the caller's name and `readers` is derived by the kernel.
- **`createOwnMailbox` does not make a second mailbox for an address.** When an own mailbox of
  an earlier version with the same address exists (its room below `mail-private`; a shared
  mailbox below `mail` does not count) that the caller reads and whose seat `owner` nobody holds
  yet (between the upgrade and the operator's seating), the call is refused with the
  new error `mail.own_mailbox_unseated` (naming the mailbox and its room; the hint asks the operator to
  seat the mailbox's owner); the operator seats the person on `owner`, then the call finds the
  mailbox.
- **`checkMailboxRoom` requires the kind.** A mailbox may point only to a room of the kind
  `mail:mailbox` (new error `mail.room_kind`, 422). `linkMailboxRoom` therefore refuses a room
  made before the kind that the upgrade did not give one; `prepareStock` gives such a mailbox a
  new room instead of linking the old one. This concerns mailboxes from before 0.7 that never
  pointed to a room: the upgrade gives only the rooms mailboxes point to the kind. Their mails
  move to the new room, and direct assignments at the old room (`mail:reader` and the like) no
  longer reach them: the operator seats the readers at the new room.
- **The upgrade gives existing mailbox rooms the kind.** The lifecycle hook `setup` works through
  the mailboxes whose room has no kind (filter `roomWithoutKind`), at most 50 per section, and
  sets `{"base:Room": {"kind": "mail:mailbox"}}` on each room (the kernel lets only a lifecycle
  hook do that; it makes the room a folder and keeps its id, placements, assignments and mails).
  It answers `more: true` with `state` only after progress, so the upgrade cannot loop. Nobody is
  seated and no assignment ends: existing assignments of `mail:reader`, `mail:drafter` and
  `mail:sender` keep working; moving them onto seats is a manual step (see the operator guide).
- **Drafters on a seat cannot move protected mails either.** The kernel runs no hooks on `place`
  and `remove` yet, so `seatDrafter` carries the same block as `drafter` (and `seatSender`
  includes it, as `sender` includes `drafter`); this is interim until the kernel has such hooks.
- The WIT copy names the kernel branch commit it was taken from; its content is that of
  0.13.0-beta.5 except `get-with`, which the module does not import.

- **One target where an end holds one, also in the middle of an order.** The required kernel
  checks the number of targets of an end at each link; kernels before 0.13.0-beta.5 checked it
  only when an order ended, so within an order (or a transaction) an end of cardinality one could
  hold two targets for a while. As a defence beside the kernel's check, the module no longer acts
  on the first of two: `send`, `cancelSend`, `withdrawSending`, `resolveUnclear`, `depositPreview`, `deposit`,
  `addSource` and `retryCut` refuse a mail that points to two mailboxes with the new error
  `mail.ambiguous_mailbox` (409, `params` `{id, end}`; `addSource` and `retryCut` ask the rights at
  every mailbox first); `tnefJob` and `addTnefParts` refuse an attachment of two mails
  (`mail.not_tnef`); `freezeStock` and `prepareStock` skip such mails and count them in `skipped`.
  `checkAttachment` refuses linking an attachment to another mail while it has one
  (`mail.attachment_fixed`), and `checkMailboxRoom` now also runs before a link at
  `mail:Mailbox.room` and refuses a second room beside the one a mailbox points to
  (`mail.no_room_of_its_own`); the module's own moves unlink first and act as its carrier. The
  approval of a mailing counts only when the mailing points to exactly one mailbox, the one sent
  from (`mail.campaign_not_released`).
- **Moving a draft to another mailbox with unlink, then link.** The kernel checks the end
  `mailbox` at each `link`, so moving a draft takes one `link` with `"replace": true`, or an
  `unlink` followed by the `link` in one order. The second way failed for a drafter: `followMailbox`
  ran after the unlink, took the draft out of its mailbox's room and put it into `mail`, which a
  drafter does not read, so the `link` that followed did not find it (`object.not_found`), and an
  unlink alone lost the draft for its drafter. `followMailbox` now runs only after a `link`: it
  puts the mail into the new mailbox's room and takes it out of `mail` and `mail-private` (unless
  its mailbox is a connection's) as before, and a `link` naming an existing mail by its id (also
  with `replace: true`) takes it out of the rooms of other mailboxes as well (of the kind
  `mail:mailbox`, or that a mailbox points to). A mail created and linked in one order (named by
  its local name) and a clone keep the rooms they were created in. An unlink moves nothing: a
  mail without a mailbox stays where it lies, so a draft unlinked alone stays readable in the
  room of its former mailbox (before, it fell back to `mail` or `mail-private`). The hook
  registration for `unlink` at `mailbox` is gone. See "Moving a draft to another mailbox" in the
  hooks guide.
- **Guards for the links the kernel makes, and for part links.** With kernel 0.13.0-beta.5 the
  links of `create` with `sameWholeAs` and of clones fire link hooks before the new object exists:
  `checkAttachment` now guards the mail such a new attachment is linked to (`other`), so a new
  attachment of a protected mail is refused (`mail.module_only`); drafts and their clones pass.
  Because deleting a whole deletes its parts without their delete hooks, an existing object the
  module keeps (a protected mail, an object pointing to one, or one carrying a module-only type) is
  no longer linked as a part over `mail:Mail.carrier`, `mail:MailAttachment.mail` or
  `mail:LetterheadFile.letterhead` by anyone but the module, and `mail:Deposit.mail` and
  `mail:ArchivePdf.mail` get `before` link hooks that only the module passes.
- **The hooks go by `new`.** For a link the kernel makes for a new object, the `before` link hooks
  take the end that does not exist yet from the kernel's hook parameter `new` (`"id"` or
  `"other"`) instead of trying to read the ends: `checkAttachment` guards the mail of a new
  attachment when `new` is `"id"`, and `checkMail` (at `carrier`) and `checkLetterhead` (at
  `letterhead`) do not ask whether a new end is an object the module keeps. Explicit links carry
  no `new` and are judged as before.
- **Mails and attachments deleted with a whole of another module are guarded.** The kernel runs
  the module's `delete` hooks for a part deleted with a whole it hangs at over a foreign reference
  (`deletedWith`; of `dms`, `tasks`, a kernel folder). `checkMail`, `checkAttachment` and
  `checkModuleOnly` judge such a delete as one of the part itself: a received, sent, held or queued
  mail, an attachment of one and a module record with a `delete` hook refuse the delete of the whole
  (`mail:Deposit` and `mail:ArchivePdf` have none and go with it, as a drafter may delete them)
  (`mail.module_only`; the kernel answers `delete.part_refused` where the caller cannot read the
  part), while drafts and their attachments go. `checkAttachment` now also guards such an
  attachment when the caller cannot read it, and `releaseReferences` releases the module's
  references to it. The module's own cascades run no hooks and are unchanged.
- **Every hook operation is `hookOnly` (interface change).** `checkMail`, `checkAttachment`,
  `checkMailboxRoom`, `checkDeposit`, `checkForwarded`, `checkLetterhead` and `fillWindow` now run
  only as hooks, like the module's other hook operations; a request or a call from module code is
  refused by the kernel with `module.hook_only` (400). Called directly with hook parameters of
  one's own, `checkMail` and `checkAttachment` answered a protected mail or attachment the caller
  cannot read with `mail.module_only` and an unknown id with `{}`, and so told that the object
  exists and is protected. `checkMailboxRoom` is no longer an operation to call on its own; the
  same checks still run on every order that creates, links or unlinks a mailbox. Hook calls are
  unchanged.
- **Refusals of kernel 0.13.0-beta.5.** The runs that write each item in a transaction of its
  own (`freezeReady`, `convertStock`, `freezeStock`, the upgrade of the stock) try an item once
  more when the kernel answers `delete.parts_changed` or `link.replace_changed`, which are safe to
  send again; any other refusal still passes the item over. The generic `create.link_refused`,
  `clone.link_refused`, `delete.part_refused`, `link.replace_refused` and `unlink.refused` reach
  the caller unchanged. No query of the module (code or user interface) compares an attribute
  named `room` in the short form, which the kernel now reads as the filter by placement; the
  module sends no `link` with `replace: true`, and its unlinks by end with a `target`
  (`releaseReferences`, `deleteCampaign`) name what the carrier reads.
- The hooks guide no longer says that the links a clone takes over run no link hooks: from kernel
  0.13.0-beta.5 they do, so `followMailbox` runs for a clone's link at `mailbox` beside
  `settleClone`; whichever runs second finds the mail in place.

## 0.21.0-alpha.1 (2026-12-28)

Built against kernel 0.13.0-beta.3 of `i3cm-base`; the module world `i3cm:module@0.13.0` is
unchanged since 0.13.0-beta.2. **Requires kernel 0.13.0-beta.3 or later** (`minKernel`) and, as
0.20.0-alpha.1, `dms` 0.7.0-alpha.22 or later.

- **`minKernel` rises to 0.13.0-beta.3.** That kernel moves an object when the caller holds
  `place` and `remove` on one original type of it, and every other type, facets included, goes
  along. The module's own moves run as its carrier, which holds both on its own types, so the
  move of a mailbox's mails keeps working. The module reads objects its order deleted as on
  0.13.0-beta.2 and uses neither `@movesWithHost` nor reserved grants.
- **`drafter` blocks moving protected mails.** Up to now a drafter could not move a mail placed
  for sending, sent, failed or received, because it held no `place` or `remove` on
  `mail:SendOrder`, `mail:SendLog` or `mail:Imported` and earlier kernels asked for the right on
  every type. On 0.13.0-beta.3 the right on `mail:Mail` alone would move such a mail, so the
  profile now blocks `place` and `remove` on those types (and on `mail:SendOrderFailure`) in the
  module room. Plain drafts stay movable. The same gap exists for 0.20.0-alpha.1 run on kernel
  0.13.0-beta.3: upgrade the module together with the kernel.
- `linkMailboxRoom` names a mail it may not take out of a room (for example because of a block or a lock)
  as `not_removable`; a mail carrying a type of another module stays `type_outside_module_room`,
  as before (documentation corrected).
- The WIT copy names the kernel tag v0.13.0-beta.3 (same content); CI checks the types with the
  typecat of that tag.

## 0.20.0-alpha.1 (2026-12-26)

Built against kernel 0.13.0-beta.2 of `i3cm-base`, as 0.19.1-alpha.1. **Requires `dms`
0.7.0-alpha.22 or later**: `dms:alignRooms` with `from` for the module whose subtype of
`dms:Document` the document is.

- **The mails follow their mailbox into another room.** `dms` moves only the documents linked to
  a channel when the channel's room changes; mails and attachments are documents of the module's
  own types and never are, so `linkMailboxRoom` moved the mailbox and its channel and left the
  mails, attachments and their parts and images in the old room. Now the module moves them
  itself: each mail still in a room the mailbox lay in before is placed in the mailbox's room and
  removed from the old one in one order, its attachments, nested mails, archive PDF and deposit
  lose their own placements there, and what points to the mail without being its part (its
  sources, delivery events and re-check, archive PDFs made from it) is placed in the mailbox's
  room and removed from the old one. Then `dms:alignRooms {id, from, room}` is called for the mail
  and for each of its attachments and nested mails (the walk of `dms` does not reach them),
  following `next` unchanged until no `more`; a mail that left more than 16 rooms (at most 64 per
  move, the rest in the next pass) is aligned once per group of 16.
- **New attribute `mail:Mailbox.movedFrom`** (written only by the module, `mail.module_only`
  otherwise): `linkMailboxRoom` keeps there the rooms the mailbox's channel lay in, and only
  those rooms are left; a mail placed in another room on purpose stays. While it is set, a pass
  aligns mails already in place again, so a pass begun anew finds what a lost state left; a pass
  through to the end empties it. For mailboxes moved by earlier versions (no `movedFrom`) a room
  counts when the mail lies there by a placement of its own, the module's carrier made the room
  and no mailbox points to it now. The mailbox's own room is never one it left, and a room that is
  gone or that the carrier cannot read is left out.
- `linkMailboxRoom` reads the mails page by page at the mailbox's end `mails` with `ends` (a
  view names at most 100 objects per end; other ends the kernel lists only in part are read the
  same way), within a time budget. The kernel leaves out ids the carrier cannot read after it
  took a page, so a short page is no end: only an empty page ends the reading. A pass that goes on
  looks for the last mail it handled near its position; when it is not found there (mails
  unlinked meanwhile), the pass begins again at the start, which aligns the mails in place once
  more but passes over none. A large mail (more than 250 parts and images of `dms` at the mail,
  its attachments and nested mails together, or such an end the kernel lists only in part) is
  moved only as the first work of a call, which ends after its order; its alignment follows in
  the next call. A large mail held back that way goes first in the next call, without the
  channel's move before it. A `next` of a pass into another room (the mailbox was linked again)
  is not taken up: the pass begins anew. A chain of alignments whose last document is gone
  aligns its group again from the start. New parameter `next` and answer fields `mails`
  and `next`: call `linkMailboxRoom {id, next}` until no `more`. `mails.left` names mails that stay
  (`not_removable`, `type_outside_module_room`, `rooms_left_for_next_pass`) and are passed over,
  so one mail does not hold up the rest; `mails.skippedCount` what `dms` passed over. A pass
  empties `movedFrom` only when no mail stayed behind in any of its calls.
- **New phase `movedMailboxes` of `prepareStock`** (after `rooms`, filter `mailsMoving`): for each
  mailbox with `movedFrom` the caller may write, the same pass as `linkMailboxRoom` (mails in
  place aligned again, `movedFrom` emptied after a full pass); phase `rooms` leaves the mails of
  such mailboxes to it.
- **Stock:** the phase `rooms` of `prepareStock` moves mails left in rooms their mailbox (without
  `movedFrom`) lay in before the same way. A chain of `dms:alignRooms` left half done goes on in the next call (its
  cursor is then always sealed). The earlier rule for mails of a taken-over connection mailbox is
  part of this rule now and no longer leaves a room another mailbox points to. A mail the carrier
  may not move there is passed over and named in `mails.left`, without the changes `followMailbox`
  would make.
- The carrier may place and remove attachments (with their TNEF orders), archive PDFs, deposits,
  sources, delivery events and re-checks (with their failure type) at the root room, as it may
  mails: followers' placements in rooms outside `mail` move with the mail. The rule that let it
  only place re-checks there is folded into it. An object carrying a type of another module is
  not moved there.
- Known limit: `import` into a mailbox searches duplicates in the mailbox's room only; a mail still
  in a room the mailbox lay in before (a pass not through yet) is not found there.
- Sealed cursors may be up to 8192 characters long; a longer one is refused when it is made
  (`mail.cursor_too_long`).
- CI: `dms` 0.7.0-alpha.22.

## 0.19.1-alpha.1 (2026-12-26)

Built against kernel 0.13.0-beta.2 of `i3cm-base`, as 0.19.0-alpha.1. **Requires `dms`
0.7.0-alpha.20 or later** (which needs kernel 0.13.0-beta.2): its records of a document
(`RenderRecord.document`, `UnpackRecord.document`, `Image.of`, `Document.containerOf`), its
`concerns` and the readers of a channel are weak references. The kernel never names a weak
reference in `blockers` and ends its links with the target.

- **No exceptions for `dms` records any more.** The module no longer keeps a list of references
  of `dms` that `dms` clears on a delete: such a reference is never named now. Every reference
  `blockers` names that the module does not release itself holds a delete back.
- **`failCut` with `restart` refuses a hidden holder beforehand.** A part stored so far that the
  kernel names a holder for which the carrier cannot read (`more_hidden`: a task or a person's
  own setting) is now counted in `mail.cut_blocked` (409, new `params.hidden: true`, new
  `params.hiddenSettings: true` when one of them is a person's own setting, the kinds in
  `params.blocked` only for what the carrier can read), and nothing is written. With only hidden
  holders the hint also names a `dms` older than 0.7.0-alpha.20 as a cause. A `lock.held` (someone
  holds the holder of a weak link locked) is passed on as before and is passing. Before, the
  parts were deleted in the open order (the rendering record of every stored document was
  hidden) and the kernel refused the order at its end with `object.referenced`.
- `freezeStock` and `upgradeStock`: a deposit preview or archive task the kernel names any
  reference for, or holds something hidden back for, is kept as before; with a `dms` older than
  0.7.0-alpha.20 they now also keep an object held only by a record of `dms`.
- The module's own references to objects of `dms` need nothing: a mail and its attachments are
  `dms:Document`s themselves, and a mailbox is a `dms:Channel`. A mail not frozen yet whose
  `concerns` points at a deleted object loses that link through the kernel, without a hook of the
  module; a frozen mail keeps it.
- CI: `dms` 0.7.0-alpha.20 and `tasks` 0.8.0-alpha.5 (the one the kernel 0.13.0-beta.2 image
  bundles).

## 0.19.0-alpha.1 (2026-12-26)

Built against kernel 0.13.0-beta.2 of `i3cm-base` (WIT `i3cm:module@0.13.0`, unchanged from
0.13.0-beta.1). **`minKernel` is 0.13.0-beta.2**, and `kernelFeatures` adds `weak-references`
(an older kernel would ignore the mark below, and the reference would protect its target there).

- **`readers` of a mailbox is weak** (`@weak` on `mail:Mailbox.readers`): an account or group
  named as a reader no longer keeps itself from being deleted. The delete ends the link and gives
  the mailbox a new version; no hook of the module runs for it, and none is needed: readers are
  names only (rights come from `mail:reader` at the mailbox's room, which end with the account),
  so a mailbox without readers stays as it is. A person's own mailbox whose reader was deleted is
  not handed to another person: `createOwnMailbox` for the same address makes a new one.
- **Every other reference of the module to another module's object still protects its target,
  on purpose:** the room of a mailbox (`room`; its mails lie there), the letterhead series and
  edition a draft or open mail is built in (`letterheadSeries`, `letterheadEdition`; a mail built
  again uses the same edition). The module's references to its own objects are released by
  `releaseReferences` as before.
- **Objects deleted in the same order still read as gone.** From kernel 0.13.0-beta.2, `get` in
  module code answers an object the order deleted, marked `"deleted": true`, where it answered
  `object.not_found`. The module reads such an answer as `object.not_found`, as before, so its
  checks keep treating the object as gone: without this, the check of a TNEF part's
  `fromTnef` link refused the unlink that `releaseReferences` makes when the TNEF attachment is
  deleted, and so the delete. `releaseReferences` needs no other change; it keeps asking
  `blockers`.
- **References of `dms` records.** `dms` has published no release yet that marks its records of a
  document (`RenderRecord.document`, `UnpackRecord.document`, `Image.of`,
  `Document.containerOf`) weak; the module keeps counting them as released by `dms` on the delete,
  and the CI keeps `dms` 0.7.0-alpha.15.
- Other changes of kernel 0.13.0-beta.2 need nothing of the module: its drone accounts are now
  registered to it (the module does not tell its accounts by `base:Registered`), the blocker of a
  clone's link names the clone's type (the module matches no `"*"`), and the image bundles tasks
  0.8.0-alpha.5 (the CI keeps tasks 0.7.0-alpha.11, the oldest the required modules support). A
  deleted object now also leaves the module's work filters at the end of an explicit transaction
  (`leave` with `deleted`); `placeWork` does nothing for a deleted object, as at the end of an
  order.

## 0.18.1-alpha.1 (2026-12-26)

- `cancelCampaign` and `deleteCampaign` take an optional `limit` (a whole number from 1 to 50,
  default 50; else `mail.bad_params`), for smaller steps per call. `deleteCampaign` releases at
  most `limit` cancelled mails per call and looks for mails still pointing to the campaign in
  pages of `limit` (at most 10 pages, a page no larger than the unlinks still allowed), unlinking
  at most `limit`. A `limit` written as `5.0` counts as 5. `cancelCampaign` keeps its writes
  within `limit` plus the mark of the campaign in the first call (51 at the default; but all
  mails of the window it takes, at least one, with the waiting mails moving into their places: up
  to 12 writes for a limit below 12); when no mail of the window leaves in a call, nothing moves
  into the window in that call (no fill), and handles half of `limit` orders per call (taken back or marked
  unclear together), at least one. Both calls also have a time budget of 4 s:
  once half of it is spent, `deleteCampaign` reads no further page and `cancelCampaign` cancels
  only waiting mails, leaving those of the window; both answer `more: true` as before.

## 0.18.0-alpha.1 (2026-12-26)

Built against kernel 0.13.0-beta.1 of `i3cm-base` (WIT
`i3cm:module@0.13.0` with `blockers` added). **Breaking: `minKernel` is 0.13.0-beta.1**: the
component imports `blockers`, which earlier kernels do not offer, so it does not link there. It
requires `dms` 0.7.0-alpha.15 or later (its delete guard), which CI checks against.

- **No special path for prerendered mails.** `prerendered` now means only "stored finished: the
  module never builds it" ("has an original, do not build"), written by the module alone
  (`compose` with `original`, `sendRendered`); such a mail is sent unchanged and protected like a
  mail of a campaign until it is sent, while a draft the module built is built again. Whether a
  mail gets an archive PDF and a copy in the sent folder is decided by its flags `archive` and
  `sentCopy` alone; a missing flag means yes, but no for a mail stored finished or of a mailing
  (now the same rule for both flags: `sentCopy` was missing that no for a mail of a mailing).
  `sendRendered` also writes `sentCopy` `false`, with the same answers and errors, and is
  deprecated: use `compose` with `original`. `compose` with `original` is unchanged.
  `upgradeStock` gives open mails stored finished the flags they miss as `false` (a flag set stays),
  one transaction per mail, repeatable (`flags: {done, passed, next}`, new parameter `flagsAfter`, a
  cursor sealed like the others; a budget spent before the first mail answers `busy`).
- **References protect their target.** From kernel 0.13.0-beta.1 a delete keeps the object's
  links, and an order that deletes what a live object outside it points at is refused at its end
  (409 `object.referenced`); frozen and deleted objects hold no reference that counts.
- **New hook `releaseReferences`** (phase `after` of `delete` on `mail:Mail`,
  `mail:MailAttachment`, `mail:Campaign`, `mail:Letterhead`): asks the kernel what still points at
  the deleted object (`blockers`, as the carrier) and releases the module's own references in the
  same order. Sources, re-checks, archive tasks and archive PDFs or delivery events not frozen yet
  of a deleted mail are deleted with it; a mail that replaces it (`replaces`), mails of a deleted
  campaign (`campaignRef`), mails framed in a deleted letterhead of earlier versions
  (`letterhead`) and parts of a deleted TNEF attachment (`fromTnef`) unlink. Detaching a type
  releases nothing. The carrier `system` may now delete `mail:Source`, `mail:Recheck` and
  `mail:ArchivePdf` for this.
- **Still protected:** a mailbox with live mails (`mailbox`), the room of a mailbox, accounts and
  groups named in `readers`, a letterhead series in use (`letterheadSeries`,
  `letterheadEdition`), and every reference of another module (`tasks:Task.concerns`, binders,
  `duplicateOf`): whoever deletes releases those first.
- `deleteCampaign` unlinks the mails not frozen yet that still point to the campaign (cancelled,
  withdrawn) before it deletes it, in the delete's order ahead of the delete, and answers
  `unlinked`. A call looks through at most 10 pages of 50 mails; with 50 to unlink or more mails
  left it only unlinks and answers `{deleted: false, unlinked, more: true}`: call again. Where a
  call stopped is kept at the campaign (new attribute `mail:Campaign.unlinkAfter`, written only by
  the module), so no mail id goes to the caller. Mails deleted already (also earlier in the same
  order) need none. The probe answers `unlinkable` and `unlinkMore`, counted from where the last
  call stopped, and `deletable` is false while more are left.
- Runs over many objects ask the kernel first (`blockers`) and leave out what another module points
  at: `freezeStock` keeps such a deposit preview, which freezes with its mail
  (`deposits.referenced`); the stock upgrade (`upgradeStock`, `convertStock`) leaves such an
  archive task for a later run (`inbox.referenced`). An object the kernel cannot answer for
  (`lock.held`, `blockers.unavailable`, …) is no reference: its mail is passed over in
  `cannotFreeze`, its archive task counts in `inbox.failed`, both named in `firstFailure`. A dry
  run of `freezeStock` asks as well and answers as the run would.
- `failCut` with `restart` asks the kernel first (`blockers`) about the parts it deletes: while a
  live reference of another module whose holder the module's carrier can read points at one, it
  is refused with the new error `mail.cut_blocked` (409, `params.blocked` the kinds of reference
  `[{type, field}]`, `params.count`; no ids) and writes nothing. The carrier reads no
  `tasks:Task`, so a task of another module is hidden to it (the kernel answers only
  `more_hidden`): then, as a rule, the parts are deleted in the open order and the kernel refuses
  it at its end with its `object.referenced` (whole order discarded, nothing written); the drone
  has the reference released and reports again. The module's own references are released by the
  delete's hook as before; an error of `blockers` is answered as it is. The records `dms` keeps
  of a document (`dms:RenderRecord.document`, `dms:UnpackRecord.document`, `dms:Image.of`,
  `dms:Document.containerOf`) are no blocker: `dms` clears them when it deletes a document with
  content, and one without content the kernel refuses to delete. `freezeStock` and
  `upgradeStock` do not count these records as held either, but there anything hidden still
  counts as held (the deposit or task is kept).
- `releaseReferences` releases nothing for an object the carrier still reads alive; a read that
  fails otherwise than with `object.not_found`, and an error of `blockers`, fail the hook with
  that error, so the order fails with its cause.
- Rights: the kernel lets a right to delete one type of an object delete the whole object. Deleting
  a letterhead series still needs `delete@tpl:Template` (`checkLetterheadSeries`), and `dms`
  0.7.0-alpha.15 asks for `dms:Document` or a type of the document's own module, so a right on a
  type another module attached to a mail does not delete it. No profile of the module holds a
  delete right on a type it does not mean to delete whole objects with.
- **Letterheads are series of kind `letterhead`** (`tpl` 0.5.0-alpha.3 or later, which CI checks
  against): such a series is a letterhead without a mark. A series of kind `other` stays one only
  with the mark `mail:LetterheadSeries` (series marked before); any other kind is none, marked or
  not. `checkLetterheadSeries` and the build of a mail (`send`, `depositPreview`) ask this; a series
  whose kind was changed away no longer frames a draft linked to it (`mail.bad_letterhead`).
  `prepareStock` (phase `letterheads`) makes series of kind `letterhead` without the mark; it
  brings each letterhead over once by `convertedTo`.
- **Rights change:** with kind `letterhead` anyone holding `tpl:author` at a room makes
  letterheads there; no right of this module is needed. `letterheadEditor` (attaching the mark)
  is kept only for series of kind `other` marked before (the converted stock of 0.17).
- **Cloning** (kernel 0.13.0-beta.1): the `create` hooks of `mail:Mail` (`checkMail`) and, new,
  of `mail:MailAttachment` (`checkAttachment`) see a clone by `clonedFrom` and refuse it with the
  new error `mail.not_clonable` (409, `params.reason`) unless the source is an ordinary draft:
  frozen, received, sent, queued, failed, cancelled or held mails, mails of a campaign, finished
  originals (`prerendered`, content) and mails built in an edition are not cloned, for any
  caller; also a draft with a deposit (`deposit`), and one the carrier cannot read for another
  reason than an unknown id (`unreadable`; for an attachment's source too). A value the clone operation gives for an attribute only
  the module writes (`sendStatus`, `campaign`, `prerendered`, `queueMailbox`, …) other than the
  source's is `mail.module_only`, as at any create (for an attribute the clone leaves out, any
  value is). The clone markers of the kernel are set: `@noClone` on `campaignRef`, `letterheadEdition`,
  `replaces`, on the header values of the original message (`messageId`, `sentAt`,
  `dateAsWritten`), on the send and queue state (`queuedAt`, `retryAfter`, `sendAttempts`,
  `sendError`, `smtpResponse`, `inWindow`, `queueMailbox`, `prerendered`, `waitsFor`), on the
  campaign item (`campaign`, `campaignKey`, `campaignSlot`), on `letterheadName` and on the facets
  `mail:SendLog` and `mail:Imported`, so a clone leaves them out (it gets its own Message-ID when it
  is built); `@notClonable` on `mail:DeliveryEvent`, `mail:Recheck`, `mail:ArchivePdf`,
  `mail:Deposit`, `mail:ArchiveTask`, `mail:Source`, `mail:Campaign` and `mail:CursorKey`; `@noClone` on the facet
  `mail:Mailbox`, so a clone of a channel is a plain channel, and on the facet
  `mail:LetterheadSeries`, so a clone of a template series is a plain series without the mark. `checkMail` still refuses those
  clones, as a second safeguard beside the markers. The new hook `settleClone` (after the create of
  a cloned mail or attachment) puts the clone into the room of its mailbox, always sets
  `receivedAt` and `documentDate` to the time of the clone, and puts the cloned parts, which the
  kernel makes after the mail, into the mail's rooms.
- **Bounces from delivery status notifications**: `import` into a mailbox reads a
  `multipart/report` of type `delivery-status` (RFC 3464, new reader `mail_read::dsn`) and records
  its bounces at the mail it reports on, as `recordDeliveryEvent` does (`source: "dsn"`, `at` its
  `Arrival-Date`; no `report`: the imported report is the mail the import's open order wrote, and
  the kernel refuses a transaction beside that order that names it, `tx.written_in_order`, which
  left every such bounce unrecorded before; instead the new field `reportMessageId` of the send
  log's `events` and of `mail:DeliveryEvent` keeps the report's own `Message-ID`, a trace that
  names no object): matched by the `Message-ID` of the returned
  message to a mail the module sent from the same mailbox object, only for recipients with
  `Action: failed` that are envelope recipients of that mail. Each bounce is written as the
  carrier, all bounces of a report in one transaction of its own; `version.changed` and
  `object.frozen` are tried once more, the kernel busy, the call's time spent or other refusals
  are counted and never fail the import. A recipient already bounced, from any source, is not
  recorded again; the `Arrival-Date` counts only between the mail's sending and now. The answer
  adds `dsn: {matched, recorded, already, skipped, firstFailure}` when the caller may read the
  matched mail. Only the header section of a message is read to tell a report; of a report at
  most 256 KiB, of the returned message its headers. Uncut reports and imports into a room are not
  evaluated. `recordDeliveryEvent` builds its order with the same code. A forged report from outside can record bounces, as with any DSN; it
  needs the `Message-ID`, an envelope recipient and the same mailbox. The report stays an ordinary
  imported mail.
- **Stock runs name nothing the caller cannot read.** `prepareStock`, `freezeStock` and
  `upgradeStock` page through the stock as the carrier; a cursor (`next`, `inbox.next`) that names
  an object the caller cannot read is now handed out sealed (`s1.…`, encrypted and authenticated
  with a key of the tenant that only the module reads: new type `mail:CursorKey` in the module
  room, made by the lifecycle hook `setup` from the system's random source in the hook's own order (a
  transaction beside the activation could not write into the module room the sync writes there,
  so the key was never made by `setup`; the hook asks first whether it can write the key, as a
  failed order in it would discard the whole activation, and when it cannot it writes nothing
  and answers `cursorKey: {error}`; the first sealed cursor makes it then, in a transaction of its
  own),
  `checkModuleOnly`;
  new dependencies `hmac` and `getrandom`). A cursor given back is taken when sealed for the same
  run and parameter, or plain and naming no object or one the caller reads; any other is
  `mail.bad_params`, so a made-up cursor cannot look between foreign objects. A run begun before
  this version on such an object starts again (the runs are idempotent). `alignLeft`
  (also of `linkMailboxRoom`) names only documents the caller reads and counts the others in
  `alignLeftOthers`; the `byRoom` count of `freezeStock` puts room sets of mails the caller does
  not read under `others`; `firstFailure` and the parameters of an error a run ends with (also in
  lists, objects, keys and `<phase>:<id>` values; an id in a text becomes `(hidden)`) leave out
  objects the caller cannot read, the description then neutral. A mailbox administrator who reads only some mailboxes may now
  run them; the counts still cover the whole stock.
- **`freezeStock` for a mailbox administrator:** a mail is frozen when the caller may write its
  mailbox (a mail without one: the mail itself); reading the mail is no longer needed. Before,
  every mail the caller could not read counted in `notWritable`, and the profile `mailboxAdmin`
  reads no mails, so its runs froze nothing. The count (`count: true`) asks the mailbox the same
  way, once per set of rooms and mailbox, and groups the mails by the rooms the caller sees them in
  (a mail it does not read, or whose rooms it sees none of, under `others`). No right is added: the module
  freezes as its carrier, as before, and the answer names a mail only to a caller who reads it.
- The way modules `mail-smtp` and `mail-imap` move to 0.18.0-alpha.1 with the module, unchanged.

## 0.17.0-alpha.1 (2026-12-25)

Built against kernel 0.13.0-alpha.4 (WIT `i3cm:module@0.13.0`, unchanged); `minKernel` is
0.13.0-alpha.3, as `tpl` requires. **Breaking: letterheads move to the module `tpl`**, which mail
now requires (0.5.0-alpha.2 or later; it requires `tasks`). The kernel activates required modules,
so `tpl` and `tasks` become active in every tenant where mail is.

- **A letterhead is a template series of `tpl`.** A series `tpl:Template` with `kind` `other` is
  a letterhead when it carries the new part type `mail:LetterheadSeries` (no attributes; `kind`
  `letterhead` is taken too, should `tpl` bring it). Its published editions hold the HTML frame as
  their content, the asset `letterhead.txt` is the text frame, the other assets are the images,
  stylesheets and fonts the frame names. Frames follow the same rules as before. `tpl` 0.5 has no
  kind for letterheads and keeps `purpose` unique per room, so the mark is how mail tells its
  series apart; the edition's technique (`typst`, `pdf` for series brought over) is only what
  `tpl` requires of every edition, and no drone renders a letterhead (see decision 0013).
- **Drafts point to the series** through the new reference `letterheadSeries`. The new hook
  `checkLetterheadSeries` lets a draft point only to a marked series with an edition in force
  that is not retired and that the writer reads (`mail.bad_letterhead`; the right is asked first,
  and a series the writer cannot read is only "cannot be read"); only a draft gets one
  (`mail.not_a_draft`). `send` and `depositPreview` build in the edition in force; `send` links
  the edition used as `letterheadEdition` (written only by the module, `mail.module_only`), and a
  mail built again after a failure is built in that edition while it points to the series. The
  link to the series ends when the mail is reported sent or freezes; `letterheadEdition` stays.
  Retiring a series stops only new links; linked drafts are still built in it.
- **Upgrade:** `prepareStock` has two new last phases. `letterheads` (for a caller who manages a
  mailbox, each in a transaction of its own that holds the letterhead and expects the version
  read, and at most one published per call, so about one call per letterhead) makes of every `mail:Letterhead` a series in the room
  `letterheads` below `tpl` (made when missing), marked, with a draft edition (the frame as its
  content, the text frame and the files as assets, the description as the series' text) that
  `tpl:publish` publishes as edition 1; the letterhead records the series in the new attribute
  `convertedTo` (written only by the module), so it is never brought over twice. A letterhead
  whose edition `tpl` would refuse (the checks of `tpl`: names set, unique once trimmed, not
  `template`, at most 100 assets with the text frame; and the frame rules) is checked before
  anything is written and counts in `failed` (`firstFailure: {letterhead, error, reason}`, the
  letterhead named only when the caller reads it), as does one whose transaction fails; the run
  goes on. Should `tpl:publish` still refuse, the call stops with `mail.letterhead_not_published`
  (a refused call cannot be caught); the series stays with its draft edition, which the next call
  publishes (a series brought over whose only edition is still a draft); should that keep failing,
  an author mends and publishes it. Passing over
  a letterhead with `after` is left for emergencies. `letterheadDrafts` moves the drafts of
  brought-over letterheads to their series; a draft whose series can no longer be linked (retired,
  mark or edition in force gone) keeps its letterhead and counts in `failed`
  (`firstFailure: {mail, letterhead, reason}`). A kernel that does not let
  module code call `tpl:publish` gets `mail.no_call`. New named filters `stockLetterhead` and
  `onOldLetterhead`.
- **Kept for the stock:** `mail:Letterhead`, `mail:LetterheadFile`, the reference `letterhead` of
  a mail and the hook `checkLetterhead`. Nobody but the module writes letterheads of earlier
  versions any more; a mail that still points to one is built in it as before. A later version
  drops them (the kernel keeps what a version no longer declares, but the API can no longer read
  it, so the types stay until the stock is brought over).
- **Profiles:** `letterheadEditor` no longer writes `mail:Letterhead` and its files; it attaches
  the mark `mail:LetterheadSeries` in `tpl` and below, and cannot take it off (no `delete`: a right
  to delete one type deletes the whole object); a letterhead ends with `tpl:retire`. A new `delete`
  hook lets only the module take the mark off and asks `delete@tpl:Template` for deleting a marked
  series. Authors write and publish the series with `tpl:author`. `drafter` (and so `sender`) and
  `mailboxUser` hold no right in `tpl`; the module looks at the mark as its carrier, and
  senders need `tpl:user` at the room of the series (by default `letterheads` below `tpl`), so
  mail's profiles open no other templates; `send` names the missing right. The carrier reads,
  creates and writes series, editions and assets there, and reads and attaches the mark (for the
  upgrade and `tpl:publish`, which asks for write on the series).
- `send` and `depositPreview` no longer ask for the mark of a series a draft is already linked
  to: the caller must read the series (`read@tpl:Template`), whose kind and edition in force the
  module reads as its carrier; an edition the mail was built in that the caller cannot read is an
  error, not a reason to take the edition in force. The hook asks `read@tpl:Template` too.
- Dropping `mail:Letterhead` and `mail:LetterheadFile` in a later version will need a right of the
  carrier to delete them, given by that version.
- **Marking:** a new `create` hook on the mark refuses it on a series of a kind other than
  `other` or `letterhead` (`mail.bad_letterhead`). The kernel shows the series to whoever attaches
  the mark only with a read right on it: give `letterheadEditor` together with `tpl:user` (or
  `tpl:author`) at the room of the series. On kernel 0.13.0-alpha.4 deleting an object needs
  `delete` on each of its types, and no profile has it on the mark: a marked series cannot be
  deleted there, retire it (`tpl:retire`) instead.
- **Upgrade, first run:** the room `letterheads` is made in an ordinary order of the carrier (the
  kernel writes no room in a transaction); that call answers `madeRoom` and goes on with the
  letterheads in the next call. Of several such rooms (two runs at once) every run takes the one
  with the smallest id. The contents of a series brought over go inline into its transaction
  (a pickup ticket module code makes belongs to the open order and is not valid there); the files
  are read as the carrier, at most what one message takes of them.
- **Fix:** `checkModuleOnly` refused every update of another module at an object carrying one of
  mail's order types, also one that writes only that module's part types. `dms` (0.7.0-alpha.11 and
  later) setting `contentHash` in its `upgradeStock` failed so at an attachment waiting for TNEF
  unpacking. An update that names only part types of other modules is let through now; values of
  mail's own types stay the module's. This also affects an upgrade from 0.16.2 with `dms`
  0.7.0-alpha.13.
- CI: kernel tag v0.13.0-alpha.4 and the package of `tpl` 0.5.0-alpha.2 among the module
  dependencies.

## 0.16.2-alpha.1 (2026-12-25)

Built against kernel 0.13.0-alpha.3 and WIT `i3cm:module@0.13.0`; the kernel tag v0.13.0-alpha.2
has no images, so run it on 0.13.0-alpha.3 or later.

- **Requires kernel 0.13.0-alpha.2** (`minKernel: "0.13.0-alpha.2"`, which that kernel orders as
  SemVer, so 0.13.0-alpha.1 does not meet it) with the kernel features `module-transactions` and
  `failures` (`kernelFeatures`). The component is built against WIT `i3cm:module@0.13.0`; kernels
  from 0.12.2 to 0.13.0-alpha.1 refuse the package (`module.bad_part`) instead of failing to link
  its code at start.
- **Runs over many mails write each mail in a transaction of its own.** The schedules
  `freezeReady` and `convertStock`, `freezeStock`, and the queue and inbox parts of `upgradeStock`
  no longer ask the kernel's rights before every write to keep a refused order from aborting the
  whole call: each mail (or archive task) is written as the carrier in an explicit transaction of
  its own. A refusal of any kind (a right, a hook, a changed version, a lock another holds) aborts
  only that transaction; the item is counted and passed over (`failed`, `passed`,
  `skippedFor.cannotFreeze`) and tried again later, and the others go on. A lock a drone or worker
  of an earlier version holds no longer fails the call. `firstFailure` now names the kernel's
  error (`{mail, error}` or `{id, error}`) instead of `mail.would_be_refused` with `at` and `art`;
  `freezeStock` answers `firstFailure` too. When the kernel has no room for another transaction
  (`tx.too_many`, `server.busy`) a call ends before that item (`more`, `next`), or, in
  `freezeStock`, answers that error when it is the first; the queue part of `upgradeStock` and
  `convertStock` then answers `busy: true` with `next` where it began. `firstFailure` keeps the
  parameters of the kernel's error (`params`) that name nothing the caller may not see. Items run
  in transactions of the carrier that commit on their own, also inside a caller's transaction
  (`?transaction=`); an item the open order already wrote counts as refused
  (`tx.written_in_order`). An end that runs into a lock (`order.retry`) is tried again once, and
  only while the call's time budget lasts (the kernel waits up to 5 s for a lock); otherwise the
  item is rolled back and passed over. `freezeStock {dryRun: true}` still asks the rights instead
  of writing (`mail.would_be_refused`), and asks them more exactly: an unlink by end names the end
  of its object (the holder's or the other), with `target` only that object is asked, and an
  object whose end cannot be read counts as refused.
- **Given-up cuts go to the kernel's failure list.** `upgradeStock` reports every uncut mail an
  earlier version gave up (`cutStatus` `failed`) as a final failure of its `mail:CutRecord`
  (`fail` from module code) and opens its record again as `retryCut` does; retrying the failure
  in the failure list hands the mail to the cutting drone again. New phase `cuts` in
  `inbox.next`, new count `inbox.cutFailures`; `inbox.failedCuts` now counts the cuts whose
  report the kernel refused (they stay given up; `retryCut` still opens them). The record is opened
  against the mail read again after `fail` (which gives the mail a new version), so it opens in
  the same run; the message to the kernel is cut to 1000 characters. `upgradeStock` checks
  `inboxAfter` before it writes anything.
- **Moving a mailbox's channel goes on until its documents are through** (`dms` 0.7.0-alpha.6 and
  later). When `dms:adoptChannel` moves a channel to another room it answers a page at a time:
  the module repeats the call with the `next` it answers, unchanged, up to 10 times, and aligns
  the rooms of the documents it names in `align` (`dms:alignRooms`), both within a time budget of
  about 4 s per call (`alignLeft` names documents left unaligned). Only `linkMailboxRoom` and the
  phase `channel` of `prepareStock` go on with a channel whose `formerRooms` are not empty (the
  filter `withoutChannel` now finds them); creating mailboxes and `setup` do not go on with a
  move: they make sure of the room and the ingest lists, which begins a move (with one page)
  when the channel's room differs. `linkMailboxRoom` answers `more: true` while calls are left;
  the phase `channel` ends before a mailbox whose move is left half done, so that its `next`
  begins with it.
  `skipped` sums the names of all calls (at most 100), as `skippedCount` counts them. The phase
  `channel` counts a mailbox whose move is left half done in `moving`, not in `done`, and answers
  `alignLeft` too. What a call leaves of a move, `alignLeft` included, is finished by
  `dms:upgradeStock` (steps `movedDocuments`, `movedChannels`) or by `dms:alignRooms` with those
  ids; an answer with `more` and only `alignLeft` does not go on when called again.
- **`firstFailure` names nothing the caller may not see.** In `upgradeStock`, `freezeStock` and
  `freezeReady` an item the caller cannot read is given as `{id: null, error}` (`{mail: null,
  error}`), without `params`; for a readable one `params` keeps only `art`, `current`,
  `expected`, `expires`, `field`, `limit`, `mode`, `op_index`, and `id` when the caller reads
  that object, each only with a string, number or boolean value. The account holding a lock
  (`holder`) no longer shows. `firstFailure.mailbox` of `prepareStock` is `null` for a mailbox
  the caller cannot read. The operator's log (the kernel's standard error) still names each item
  passed over with its id and the kernel's full error.
- **The drones read the failures their filters ask.** `mail:cutter` reads
  `mail:CutRecordFailure`, `mail:RecheckOrderFailure` and `mail:RecheckFailure`, `mail:archiver`
  `mail:ArchiveOrderFailure` and `mail:ArchivePdfFailure`, `mail:tnefReader`
  `mail:TnefOrderFailure`, so that `needsCut`, `needsRecheck`, `needsRecheckStock`,
  `needsArchivePdf`, `needsArchiveStock` and `needsTnef` leave out work whose failure hangs for
  the drone as well.
- `convertStock` refused for a caller other than the carrier: the hint names the tenant
  administrator as the one who runs `upgradeStock`.
- Docs: `upgradeStock` is a one-time migration of the whole tenant, written as the carrier; its
  counts cover all mailboxes. Run it as the tenant administrator.
- Local names of orders: since kernel 0.13.0-alpha.2 they belong to one frame of module code, so
  the suffix that keeps the orders of one operation apart is a plain counter.
- Kernel errors after 0.13.0-alpha.2: an object the caller cannot read is `object.not_found`
  before any other check of an order, and a refusal at a room the caller cannot read is
  `room.unknown`; both pass through unchanged. The module matches no kernel error that changed.
  Importers treat `room.unknown` like `rights.denied` (`skip`).
- Errors of an order keep their text: only the scoped forms of the order's own local names are
  mapped back, not every `~<suffix>` in the message.
- Docs: `mail.not_sender` of `compose` with `original` always names `mail:Mail` in
  `params.missing`. `sendRendered` is deprecated for campaigns only (replaced there by `compose`
  with `original`); for short mails of a module without a mailing it stays supported until an
  equivalent that reports errors per item exists.

### Upgrade notes

- Order of the upgrade: the kernel to 0.13.0-alpha.3 first (the tag 0.13.0-alpha.2 has no
  images), then at once `dms` 0.7.0-alpha.9 or later (on kernel 0.13.0-alpha.2 and later earlier
  versions fail in `dms:adoptChannel` with `object.not_found`, and the filter `withoutChannel`
  needs `formerRooms` of 0.7.0-alpha.6 and later), then `mail`; call nothing of `mail` in
  between. Checked in this order from kernel 0.13.0-alpha.1, dms 0.6.0-alpha.5 and mail
  0.16.1-alpha.1. Install `massmail` 0.4.1 together with mail 0.16.1 or
  later (not 0.4.0).
- Before upgrading the kernel, check the kept packages with the new kernel image
  (`i3cm-server module check <modules dir>/.packages/*.tar.gz`): a component built against WIT
  0.13.0 must never be installed on kernel 0.13.0-alpha.1, and the new kernel refuses code that
  does not fit (`module.code_mismatch`) at installation.
- Pause the drones and workers of the module (sending, depositing, cutting, archiving, TNEF)
  during the upgrade, and update them with it.
- Then run `prepareStock` until `next` is `null`, and `upgradeStock` (passing `after: next` and
  `inboxAfter: inbox.next`) until both `next` and `inbox.next` are `null`.
- Importers storing into mail 0.16 need `i3cm-import` v0.1.0-rc.8 or later.

## 0.16.1-alpha.1 (2026-12-25)

- `deleteCampaign {probe: true}` no longer fails when the caller may not use the mailbox, queue
  mails in it or steer the mailing's campaign: the kernel aborts the whole request of a module
  whose module call fails, so a module that probes could not evaluate the error. The refusals
  listed (`mail.not_a_mailbox`, `mail.not_sender`, `mail.not_campaign_dispatcher`) now come back
  as `{probe: true, allowed: false, reason, mailing, mailbox, hint?}` (`reason` the error id,
  `hint` when the refusal gives one, the ids as the call reads them); a probe that may delete adds
  `allowed: true` to its answer, so callers check `allowed` before `deletable`. Parameter errors
  (`mail.bad_params`) and kernel or host failures still fail the probe, a probe still writes
  nothing, and calls without `probe` are unchanged.

## 0.16.0-alpha.1 (2026-12-25)

Pre-release notes: sending becomes an order on the mail. Built against kernel 0.13.0-alpha.1
(`minKernel` 0.13.0); the drone contract below is new and the sending drone must be updated
together with the module.

- Requires kernel 0.13.0 (`minKernel`; its pre-release 0.13.0-alpha.1 counts as 0.13.0): processing
  types with the kernel's failures, `first` in named filters, transaction hooks and hooks on attach
  and detach. The component still uses WIT `i3cm:module@0.12.0`.
- Sending is an order on the mail. New processing type `mail:SendOrder` (`@requires(Mail)`,
  `@retries(5)`, failure context `mail:send`, `@noFreeze`) with `since`, `bulk`, `lane` (the
  mailbox), `started`, `resendIfUnclear` and `unclearAt`, and new type `mail:SendLog`
  (`@requires(Mail)`) with `placedBy`, `placedAt`, `outcome` (`sent`, `failed`, `withdrawn`,
  `unclear`), `outcomeAt`, `confirmedBy`, `lastAttempt` and `entries` (one per attempt). Both are
  written only by the module; a sender may attach the order directly (with `resendIfUnclear` at
  most) and detach it. The kernel counts failed attempts and attaches `mail:SendOrderFailure`
  after the fifth; the module keeps no counters.
- `send` no longer queues: it attaches `mail:SendOrder` and `mail:SendLog` in the same order of the
  carrier, keeps `sendStatus` `draft`, and answers `state: "waiting"` instead of `inWindow`
  (`sendStatus: "queued"` stays in the answer for callers of earlier versions). New parameter
  `resendIfUnclear`. It refuses a mail that carries an order already.
- `sendRendered` attaches an order to every new mail (`bulk`: behind the single mails of the
  mailbox) instead of queueing it; `sendStatus` is `draft`, `queuedAt`, `sendAttempts` and
  `inWindow` are no longer written. `queueMailbox` stays: the campaign operations find a mailbox's
  mails by it. Parameters and answer unchanged. Sending a failed mail of a mailing again places a
  new order on the stored message.
- The send state is derived from the order, the kernel's failure and the send log;
  `sendStatus` is no longer written for new mails beyond `draft`, and a mail reported sent loses
  it. New filters: `needsSend` and `readyToSend` are now on `mail:SendOrder` (`readyToSend` is the
  send window, the kernel's `first` 10 per `lane`, single mails before `bulk`, then by `since`,
  without paused or cancelled campaigns); `sendUnclear`, `sendFailing`, `sendWork` (the work room
  `mail-work/smtp`) on orders; `sendFailed` and `sent` on mails. The filters of the old queue are
  renamed `queuedStock` (was `needsSend`) and `readyToSendStock` (was `readyToSend`); `reportable`
  stays.
- The sending drone's contract is new: `sendJob {id}` (now `{attempt, eml, messageId, rcpt,
  mailbox: {id, smtpServer, smtpSecurity, account, secretRef, sendFrom, rate}, sentCopy: {wanted,
  folder}, resendIfUnclear, sendRate, started?}`; `copy` is replaced by `sentCopy`), new
  `beginAttempt {id, attempt}` and `recordAttempt {id, attempt, result, final?, serverAnswer?,
  errorId?, message?, sentCopy?, rejected?, at?}`. All three ask for `write` on `mail:SendOrder`
  at the mail (`mail.not_dispatcher`) and write as the carrier; a report under another number is
  `mail.stale_attempt` (409), the same report again answers `repeated`. A temporary failure the
  drone reports to the kernel (`fail`); a final one (`failed` with `final`) ends the order at once
  with the outcome `failed`, without a kernel failure (the drone then does not report it to the
  kernel); switchable in one place (`FINAL_FAILURE_ENDS_ORDER`). A report repeated after the
  order ended is answered through the drone's right in the work room (`repeated`). `sendJob` hands out no mail
  without an order (`mail.not_waiting`); a mail of a paused campaign (`mail.campaign_paused`):
  the drone releases its lock and reports nothing, which counts no attempt.
- New `withdrawSending {id}`: takes an order back (send log `withdrawn`, order detached); refused
  while the drone began an attempt (`mail.send_started`) or while the kernel's failure hangs
  (`mail.failure_open`). `cancelSend` does the same for a mail with an order, and keeps its
  earlier behaviour for a mail queued by an earlier version.
- New `resolveUnclear {id, as}` (`resend`, `sent`, `withdraw`) for an order whose attempt was
  unclear (`mail.not_unclear` otherwise).
- New `upgradeStock {limit?, after?}` for who manages mailboxes: turns queued mails of earlier
  versions into orders (`since` their `queuedAt`), failed and cancelled ones into send logs, and
  clears their queue fields. The new schedule `convertStock` (every 10 minutes, as the carrier)
  does the same for the mails no drone can hold (failed, and queued or cancelled outside the old
  send window), 50 per run. The new lifecycle hook `upgradeSending` only reads: it reports
  `pendingStock` and `pendingUnheld`, writes nothing and never answers `more`.
- New hooks: `placeSendOrder` (an order attached directly is filled in as `send` does),
  `onSendOrderDetached` (an order the kernel detached, discarding its failure, gets `failed`, with
  an `unclear` entry for an attempt begun and never reported; a mail reported `sent` while the
  failure hung is settled as sent then), the transaction hook
  `checkSending` (`mail.already_sent`, `mail.deposit_queued`, `mail.send_log_missing`), and
  `checkModuleOnly` for both types: only the module detaches an order (`mail.module_only`,
  hint `withdrawSending`); only the kernel's own identity (the nil account: the kernel writing,
  when it discards a failure or cleans up a module) is let through, every account with an id is
  refused, administrators included.
- `beginAttempt` also notes the attempt in the send log (`begun`). An order whose send log says
  `sent` already is never sent again: `beginAttempt` answers `mail.not_waiting`, and `sendJob`
  ends the order itself (detached, mail settled as sent) and answers `{state: "sent", send:
  false}` without a message.
- A report repeated after its order ended is checked against the drone's marker
  `create@mail:Report` in `mail-work/smtp` (it holds it already).
- The kernel's failures of orders are resolved in the tenant administrators' failure list. The
  carrier, `reader` and `ownerGrant` read `mail:SendOrderFailure`; while one hangs the order
  stays (`mail.failure_open`), and a late report `sent` is recorded without ending the order.
- `compose` takes a finished message: with `original` (`{ticket, sha256}` of an upload) it builds
  nothing and stores the message unchanged as a mail of the mailbox, read as `import` reads it
  (header data, texts, attachments as documents, nested mails), marked `prerendered`, with
  `sendStatus` `draft` and no order: the caller attaches `mail:SendOrder` or calls `send`, and the
  stored message goes out as it is. The envelope is given as `to`, `cc` and `bcc`; `From` must be
  the mailbox's address and `To`/`Cc` must name the same addresses as `to`/`cc` (the domain
  without case), and a `Bcc` header in the original is refused: new error
  `mail.header_mismatch` (409, `{header, expected, got}`). A `Message-ID` is required
  (`mail.bad_params`); a missing `Date` is the one change mail makes (added at the call, in front
  of the header, `dateAdded: true`; `contentHash` from the stored bytes). The SHA-256 of the upload
  must match (`mail.bad_params`), the size at most 16 MiB (`mail.too_large`). With `campaign` and
  `key` the mail belongs to the mailing as with `sendRendered` (same campaign, a key stored before
  comes back with `existing`); the mailing must name the caller as dispatcher and point to the
  mailbox, but its approval is not asked (the mailing module checks it when it attaches the
  order). Answers `{mail, messageId, contentHash, attachments,
  embedded, dateAdded, sendStatus: "draft", state: "draft"}`. Addresses are compared without
  case (local part and domain); the first `From` address counts; `From`, `Sender`, `To`, `Cc`,
  `Bcc`, `Date` and `Message-ID` may occur once (`mail.header_mismatch` with `{header, count}`); an
  unreadable `Date` is `mail.bad_params`; `key` without `campaign` is `mail.bad_params`; without a
  key a mail of the mailbox's room with the same Message-ID is `mail.duplicate`; a key stored
  before answers with its `contentHash`. The mail gets no folder until it is sent.
- `compose` with `original` sets `archive` (see the freezing entries below) and the new attribute
  `sentCopy` of `mail:Mail` (with `campaign` both default to false, without it `archive` to true
  and `sentCopy` to the mailbox's `appendSent`): a set `archive` decides whether the archive order
  is attached, also at a mail rendered elsewhere, and `sentCopy` the copy in the IMAP sent folder;
  missing at other mails, which keep their earlier rule. Both are written only by the module
  (`checkMail`, `mail.module_only`), also at drafts.
- A mail without a folder is put into `Sent` when it is recorded sent; `send` of a mail rendered
  elsewhere leaves an empty folder empty.
- `sendRendered` is deprecated, replaced by `compose` with `original`; unchanged for now.
- A mailing without `status` (mailing modules from 0.4) is asked no approval: `sendRendered`,
  `send` of a mail of a mailing (also through an order attached directly) and the send window
  require `approved` only of a mailing that has a `status`; the mailing module checks the approval
  in its own hook when it attaches `mail:SendOrder`. Dispatcher, mailbox, cancelled and retired
  checks and the marker of sending stay.
- `mail:SendLog.rejected`: the recipients the server refused at the last attempt, as a list.
- `cancelCampaign` takes back the orders of the campaign's mails first (send log `withdrawn`,
  order detached, 25 per call; mails whose failure hangs or whose attempt the drone began stay and
  are counted in `failing` and `started`, which every answer now carries), then
  cancels mails queued by earlier versions as before. `deleteCampaign` does not count withdrawn
  mails as open, and counts `sent` and `failed` by the send log too.
- A mail carrying an order, or sent and not yet frozen, is fixed (`checkMail`); `freezeStock`
  never freezes a mail with an order. A sent mail freezes later, once its send log is closed.
- Profiles: `reader` reads `mail:SendOrder`, `mail:SendLog` and `mail:SendOrderFailure`; `sender`
  may attach `mail:SendOrder`; the carrier `system` writes both, reads the failure, and may freeze
  the order and the send log (the order is detached before the freeze); the drone profile
  `mail-smtp:dispatcher` reads and writes the orders and reads the send logs in `mail-work/smtp`.

- Writing and sending are separate profiles. The new `drafter` holds what `clerk` held (writes,
  moves and deletes mails, attachments and drafts, deletes deposits, reads letterheads and archive
  tasks) and may not send. The new `sender` is `drafter` with the right to send: `create` of the
  new marker type `mail:SendRight` at the module room `mail` (assigned at the room of a mailbox, at
  that room only). Nobody creates objects of the marker (`checkModuleOnly`).
- `send` and `cancelSend` ask, besides their earlier checks, for `create@mail:SendRight` at the room
  of the mailbox (for a mailbox of a mailbox connection, there or in `mail-private`); without it
  they answer `mail.not_sender` (404), whose hint names the profile `sender`. This holds for
  mails of a mailing too: sending a failed one again and taking a queued one back need `sender`.
  Both read the mailbox as the carrier when the caller cannot see it, and refuse a mail of no
  mailbox; `cancelSend` answers `mail.not_queued` for a mail that is not queued before it asks
  for any right. `sendRendered` asks for the marker at the room of the mailbox (only there) when
  it is called without `campaign`; with a campaign the approved mailing names who sends it, and
  the call needs no right to send.
- `cancelCampaign` by someone other than the mailing's dispatcher (allowed once the mailing is
  cancelled) also needs `create@mail:SendRight` at the room of the mailbox, else
  `mail.not_sender`: a drafter cannot take another's mails out of the queue.
- `sendRendered` with a `campaign` also checks that the mailing points to the mailbox of the call
  (its reference `mailbox`), else `mail.campaign_not_released`: the dispatcher of an approved
  mailing could queue mails from any other mailbox it may create mails in. A failed mail of a
  mailing is sent again only if its mailing still points to its mailbox.
- `checkModuleOnly` names in its hint what a refused marker (`mail:OwnMailbox`, `mail:SendRight`)
  stands for.
- `clerk` stays, deprecated: it includes `sender` and has no rights of its own, so existing
  assignments keep working. Assign `drafter` or `sender` instead.
- The hints of `mail.not_sender` for creating mails in a mailbox's room (`sendRendered`,
  `cancelCampaign`) name `importer` or `drafter` instead of `clerk`.
- The pause and cancel state of a campaign moves into this module: a new type `mail:Campaign`, one
  per mailing and mailbox, in the mailbox's room, never frozen. It names the mailing by its id only
  (`mailing`; no reference, the mailing module stays optional), the mailbox by its id
  (`queueMailbox`), and carries `paused` and `cancelled`; `slot` (`<mailing>|<mailbox>`) is unique.
  Written only by the module (`checkModuleOnly`); `reader` reads it, the carrier `system` creates,
  writes and deletes it.
- `sendRendered` with `campaign` creates the campaign with the first mails of a mailing from a
  mailbox and links every new mail to it through the new reference `campaignRef` (other end:
  `mails`); the attribute `campaign` (the mailing's id) stays. Into a cancelled campaign it queues
  nothing (`mail.campaign_cancelled`, 409); the mails of a paused one are queued and wait outside
  the send window. With a campaign there already the call also expects its version. `send` of a
  failed mail of a cancelled campaign is refused the same way.
- New operations `pauseCampaign {mailbox, campaign}` and `resumeCampaign {mailbox, campaign}` change
  only the campaign; `resumeCampaign` fills the send window. Who may: whoever may create mails in
  the mailbox's room and is the mailing's dispatcher or holds `mail:sender` there (else
  `mail.not_campaign_dispatcher`). While paused, the window passes over its waiting mails and
  `readyToSend` offers none of its mails (filter condition over `campaignRef.paused`); `sendJob`
  refuses a mail of a paused campaign (`mail.campaign_paused`, 409, with `retryAfter`: the drone
  releases its lock and reports the mail `retry` with `errorId: "mail.campaign_paused"` (or an `error` starting with it), so it leaves the window; such a report counts no attempt and does not escalate the wait) or a cancelled one
  (`mail.campaign_cancelled`: the drone drops it without a report). `readyToSend` offers no mail
  of a cancelled campaign either. Mails of a paused campaign already in the window
  take no place; after a resume they count again, and the window may hold more than `sendWindow`
  for a while. `pauseCampaign` creates a missing campaign only when a mail of the mailing was queued
  from the mailbox (else `changed: false`), or for the dispatcher at the mailbox the mailing points
  to (another mailbox: `mail.campaign_not_released`). A campaign created at the same
  moment by another call fails the call with `mail.campaign_busy` (409, retry): the kernel's
  `value.not_unique` of the unique `slot`.
- New operation `deleteCampaign {mailbox, campaign}`: first releases the cancelled mails of the
  campaign still counted in the send window (`inWindow: false`, 50 per call, `more` while some are
  left), so that they can be deleted; then deletes the campaign once no open (neither frozen nor
  cancelled) mail of it is left, sent ones included; until then `mail.campaign_in_use` (409) with the
  number of open mails (`open`, read up to 100, `sent` of them sent, `failed` of them failed, `until` the end of their last
  waiting period, `null` for now, and `more`). Rights as for `pauseCampaign`. It reads the mailbox's
  version before the count and is serialised with `sendRendered` through its `queueSeq`. With
  `probe: true` it only looks and never refuses for the campaign's state: `{probe, campaign,
  releasable, open, sent, failed, more, until, deletable}`.
- `cancelCampaign` marks the campaign `cancelled` (creating it when there is none) in the order of
  its first mails; a write of the campaign counts towards the 50 writes of a call. Once the
  campaign is cancelled, a sender of the mailbox may go on cancelling its mails as for a cancelled
  mailing. Its parameters and answer are unchanged.
- A mail leaves its campaign when it freezes (`freezeReady`, `freezeStock`): the link `campaignRef` ends
  in the order that freezes it, so a frozen mail never holds a campaign; `campaign` keeps the
  mailing's id. Only the module links or unlinks a mail's campaign (`checkMail`, `mail.module_only`).

- Mails freeze last. Received and sent mails are no longer frozen at import or when the drone
  reports them sent: the new schedule `freezeReady` (every 10 minutes, as the carrier; anyone
  else `mail.module_only`) freezes up to 50 mails of the new filter `readyToFreeze`, each in an
  order of its own, paging on past mails the kernel refuses until 50 are frozen, the filter ends
  or its time budget is spent, and answers `{frozen, archiveOrders, failed, firstFailure, more}`
  (refusals are logged as well). A mail is ready when nothing holds it open (no order and no
  failure at it or its parts, also of other modules) and it is received (`mail:Imported`) or sent
  with a closed send log (a sent mail of an earlier version without `bounceUntil` counts as
  closed), in every folder: `Trash` and `Drafts` are no longer exempt. A mail whose archive PDF is
  wanted and not made is never frozen: it gets its archive order instead. The freeze ends the
  letterhead and campaign links. `freezeStock` takes the same filter, counts mails with work left
  in `waiting` and archive orders it attaches in `archiveOrders` (`open` is always 0); it no
  longer makes archive tasks or lets mails wait for TNEF. The filter `stockToFreeze` is gone.
- The inbox and archive work are processing types the kernel counts, like sending: new
  `mail:TnefOrder` (at a TNEF attachment), `mail:ArchiveOrder` and `mail:RecheckOrder` (at an open
  mail), each `@retries(3)`, `@noFreeze`, with `since`;
  failure context `inbox` (TNEF, re-check) or `archive`. `mail:CutRecord` and `mail:Recheck` are
  processing types too (`@retries(3)`, `inbox`), and `mail:ArchivePdf` (`@retries(3)`, `archive`).
  Workers and drones lock the orders by their right to write the type and report failed attempts
  to the kernel (`fail`); the module keeps no try counters. New filters `needsArchivePdf` and
  `readyToArchive` (on `mail:ArchiveOrder`), `needsArchiveStock` (open archive PDFs of mails frozen
  before), `needsTnef` and `readyToTnef` (on `mail:TnefOrder`), `needsRecheck` and
  `readyToRecheck` (on `mail:RecheckOrder`), `needsRecheckStock` (on `mail:Recheck`); `needsCut`
  and `readyToCut` leave failures to the kernel. The filters `waitingForTnef`, `tnefOpen` and
  `readyForTnef` and the archive task filters are gone.
- Removed operations: `failTnef`, `failArchivePdf`, `failRecheck` and `retryArchive`. `failCut`
  takes only `restart` (at most three without a finished cut, then `mail.too_many_restarts`, 409);
  `failed` and `retry` answer `mail.report_to_kernel` (409).
- New part type `mail:Imported` (`importedVia` `import`, `imap`, `client` or `stock`,
  `importedAccount`, `importedPath`, `importedAt`, `incomplete`, `incompleteReason` `tnef`,
  `recheck` or `cut`), attached by `import` and the cutting drone's last report; it freezes with the
  mail. New filters `imported` and `created`. A received mail is not sent: an order to send at a
  mail carrying it is refused (`mail.imported`, 409).
- `import` stores the mail open (`frozen: false`) with its orders: TNEF orders, a re-check order
  for a stripped copy (`recheck` in the answer), and, when nothing else is pending, its archive
  order (`waiting` `cut`, `tnef`, `recheck`, `archive` or `null`). New parameters
  `origin` (`import`, `imap`, `client`), `archive` (boolean; `false`: no archive PDF) and
  `archivePdf {ticket, sha256}` (an archive PDF made elsewhere, stored beside the mail and frozen
  in the same order; `archivePdf` in the answer). A room in which the carrier may not freeze is
  still refused (`mail.cannot_freeze`), in every folder.
- New mail attribute `archive?` (missing counts as `true`; `false` at mails of `sendRendered`);
  module only while the mail is protected. Dropped: `archivePdfAt`, `archiveTries`,
  `archiveError`, `archiveRetryAfter`.
- Archive: `archiveJob {id}` takes an open mail with its archive order, an open archive PDF, or a
  frozen mail (it then makes the open `mail:ArchivePdf`, new attribute `state` `open`/`done`) and
  answers `archiveOrder` or `archivePdf` instead of `archiveTask`; `storeArchivePdf` answers
  `{mail, archivePdf}`, stores the PDF beside the open mail (frozen with its PDF; no longer
  `@autoFreeze`) and detaches the order, or fills the open archive PDF. It no longer asks for the
  mail to be frozen (`mail.not_frozen` is gone). New `attachArchivePdf {mail, ticket, sha256}`
  for importers: an archive PDF made elsewhere for a stored mail, also a frozen one.
- TNEF: `addTnefParts` asks for `write` on the attachment's `mail:TnefOrder`; `ok` and `skipped`
  detach it, `partial` keeps it, new TNEF parts get orders, and the report that ends the mail's
  inbox work attaches its archive order; it answers `frozen: false` and `inboxDone`. A `partial`
  report without a new part or a new body is refused (`mail.no_progress`, 409): the worker reports
  that attempt to the kernel.
- Re-check: open mails are re-checked through `mail:RecheckOrder`, frozen ones through
  `mail:Recheck`; `recheckJob` on a frozen mail without a re-check makes it. `recheckMail` on an
  open mail detaches the order.
- The cutting drone's last report settles the mail as `import` does and leaves it open.
- New hook `onOrderDetached` (after the kernel detached `mail:TnefOrder`, `mail:ArchiveOrder`,
  `mail:RecheckOrder` or `mail:CutRecord`, when an administrator discarded its failure): inbox
  work marks the mail `incomplete` in `mail:Imported` and gives it its archive order; a discarded
  archive order sets `archive` to `false`. The mail then freezes as it is.
- Sent mails wait for bounces: new mailbox attribute `bounceWait` (days, 1 to 365, default 30,
  `mail.bad_bounce_wait`); the send log gets `bounceUntil` (set when the mail is reported sent),
  `bouncedAll`, `lastBounceAt` and `events`. A sent report ends the letterhead link and attaches
  the archive order; the warning `mail.cannot_freeze` stays. New operation `recordDeliveryEvent
  {mail, kind, recipient?, at?, source?, report?}` (bounce or complaint; for holders of the new
  marker right `create@mail:DeliveryReport` at the mail, profile `deliveryReporter`;
  `mail.not_sent` for a mail not sent): in the send log while the mail is open, expecting its
  version (`events` the newest 200, with `reportedBy`; counters `bounces` and `complaints`;
  `bouncedRecipients`), as the new `mail:DeliveryEvent` (frozen when it is made, other end
  `deliveryEvents`) after the freeze; a frozen mail whose room cannot be told is
  `mail.room_unknown` (409). New filter `bounced`.
- Received and sent mails are protected until they freeze, and every mail of a campaign from
  compose on (`checkMail`, `checkAttachment`): only the module changes their header data, content,
  message texts, attachments, nested mails, links and `archive`; folder, flags and attachable types
  of other modules (also at their attachments) stay free; received and sent mails are deleted only by the module. The new
  marker `mail:CampaignWrite` exempts the mailing module's carrier for unsent campaign mails, which
  may be deleted.
- The work rooms `mail-work/tnef` and `mail-work/archive` are no longer filled (`placeWork` no
  longer places archive work, `prepareStock` lost its phases `archive` and `tnef`); the rooms stay
  declared. The profiles `archiver`, `tnefReader` and `cutter` read and write their order types in
  `mail` and `mail-private`; the carrier freezes every type (`*`: part types of other modules at
  a mail freeze with it) and writes the new types;
  `reader` and `ownerGrant` read them and their failures.
- The sending drone's contract: refusals of `sendJob` that are final for the mail
  (`mail.no_recipient`, `mail.no_sender`) carry `params.attempt` and `params.final: true`; the
  drone reports `recordAttempt {attempt, result: "failed", final: true}` under that number, without
  `beginAttempt` and without a kernel failure. `recordAttempt` with `sent` for the unclear attempt
  of an order that waits for a person is taken as `resolveUnclear` with `sent`. With
  `resendIfUnclear` an order sends again at once only once (`resentAt` at the order); a second
  unclear attempt waits for a person. New result `not_sent` (with `errorId` `setup.*`): the
  attempt ended before the mail was handed over; recorded, `started` and `begun` taken off, not
  counted by the kernel (the number is used up), the order waits; a further `not_sent` replaces
  a `not_sent` entry before it and counts `repeats`. `sendJob` answers
  `resendIfUnclear: false` once the order has sent again. The `deleteCampaign` probe answers
  `deletable: false` while `more` is set.
- The module's carrier places and removes mails and attachments in its rooms with all their parts
  (the kernel checks every explicit type of the object): `keeper` holds `place` and `remove` on
  every type in `mail`, `mail-private`, `mail-work/smtp` and `mail-work/tnef`, and on every part
  type of a mail at the root room; `drafter` moves a draft with its order and send log. Without it, `send`,
  `sendRendered` and the report `sent` failed with `rights.denied`.
- The kernel resolving a failure (discard or retry) writes the failure part first: `checkMail`,
  `checkAttachment` and `checkModuleOnly` let that and its detaches through in the kernel's own
  identity.
- A sent mail no longer warns `mail.cannot_freeze` while its order is still attached in the
  report's order (the right is asked on `mail:Mail`); it freezes through `freezeReady` once its
  bounce wait is over.
- `drafter` places and removes only `mail:Mail`, attachments and documents in `mail`, as before:
  a mail with an order, a send log or an import record is not moved by a drafter (the kernel
  checks every explicit type and runs no hook on place and remove); plain drafts stay movable.
- `cancelCampaign` and `deleteCampaign` filter on the new attribute `startedAt` of
  `mail:SendOrder` instead of the Struct `started`, which the kernel's filters do not reach.
  Orders placed by earlier pre-releases of 0.16 that the drone had begun before the update carry
  `started` without `startedAt` (no backfill): the campaign operations count them as not begun
  until the drone's next `beginAttempt` writes `startedAt`; let running attempts end (or stop the
  sending drone) before updating.
- Results that count refusals (`freezeReady`, `upgradeStock`, `convertStock`) are the record:
  the lines the module writes to its standard error need not be collected by the kernel.
- `upgradeStock` and `convertStock` also turn the inbox and archive work of earlier versions into
  orders (answer key `inbox: {archiveTasks, tnef, imported, failed, firstFailure, failedCuts,
  more, next}`, in pages of 20 under a time budget, past items the kernel refuses or whose work
  cannot be read; `upgradeStock` goes on from `inboxAfter`, the `inbox.next` of its previous
  answer). Open received mails
  without `mail:Imported` are handled by `upgradeStock` only. An archive task whose frozen mail
  has an archive PDF is only deleted; one whose mail's room cannot be told stays (`failed`).
  `failedCuts` counts uncut mails an earlier version gave up (`retryCut` opens them again).
- The mailing module's carrier (`create@mail:CampaignWrite` at the mailbox's room) may call
  `cancelCampaign` and `deleteCampaign` (also with `probe`) without being the mailing's dispatcher
  and whatever the mailing's status, so that it can retire old mailings on its upgrade.
  `pauseCampaign` and `resumeCampaign` are unchanged.
- The channel of a mailbox of a mailbox connection names only `mail-private` as its ingest room
  (its mails are created there): a fetcher, which holds its rights in `mail-private`, imports
  into such a mailbox without a right in the connection's room. Channels adopted by earlier
  versions with both rooms are set again by the phase `channel` of `prepareStock` (filter
  `withoutChannel`).
- Local names of the module's orders are scoped per order (a suffix of their own): the kernel keeps
  one set of them for the whole request, so another module may call `compose` (also with
  `original`) twice in one request, and a hook may run twice.
- A refused order aborts the whole request on kernel 0.13, also when module code goes on.
  `freezeReady`, `freezeStock` and `upgradeStock`/`convertStock` therefore ask the kernel before
  writing each item (`may` as the carrier: delete, write, create, freeze of the whole mail and its
  parts) and pass over an item that would be refused; a lock another holds still fails the call.
  `recordDeliveryEvent` on a mail that froze meanwhile fails with `version.changed`: report again.
- A finished message stored unchanged (`prerendered`) is protected like a mail of a campaign until
  it is sent.
- `cancelCampaign` leaves orders whose last attempt was unclear (`unclear` in the answer) and marks
  an order sent again after an unclear attempt unclear instead of taking it back;
  `withdrawSending` refuses an unclear order (`mail.send_unclear`).
- A drafter may delete a draft that carries its send log (a failed or withdrawn one).
- A mailing without `status` lets its dispatcher send only who also may send from the mailbox
  (`mail:SendRight`) or is the mailing module's carrier (`mail:CampaignWrite`).
- `upgradeStock` and `convertStock` share one time budget between the queue and the inbox.
- `recordAttempt` refuses a `not_sent` after 20 repeats in a row (`mail.report_to_kernel`).
- `compose` with `original` takes exactly one `From` address, and a `Sender` header only with the
  same address.
- The phase `channel` of `prepareStock` asks before setting the lists of an existing channel again,
  as before adopting a new one. `cancelCampaign` and `deleteCampaign` open to the mailing module's
  carrier only for a mailing it can read.
- Before writing an item, runs over many items ask for the right every operation of its order needs
  (also remove, detach, link, unlink; `write` for any other), and report an item passed over as
  `mail.would_be_refused` with the object (`at`) and the right (`art`) instead of `rights.denied`.
  Only the fields of an order that name objects are scoped, and kernel refusals name the local
  names as the module gave them.
- `resolveUnclear` with `as: resend` refuses a mail of a cancelled campaign
  (`mail.campaign_cancelled`: decide `sent` or `withdraw`).
- `mail.no_content` carries `params.final: true`; `recheckJob` no longer hands out `tries` (the
  kernel counts them).
- The mailing module's carrier (`create@mail:CampaignWrite` at the mailbox's room, or in
  `mail-private` for a mailbox of a mailbox connection, as the campaign check takes it) places the
  prepared mails of its own campaigns for sending (attaching `mail:SendOrder`, or `send`) with
  `write` on `mail:Mail` alone: it needs neither `write` on `dms:Document` nor `mail:SendRight`.
  The mail must be `prerendered` and of a campaign the carrier reads as a mailing; the campaign is
  checked as before (the carrier its dispatcher, the mailing pointing to the mailbox, not
  cancelled), and first: a carrier that is not the dispatcher gets `mail.campaign_not_released`
  before any refusal about the mailbox. Any other mail keeps the sender's rights.
- `mail.not_sender` of `compose` with `original` names the types the caller may not create in the
  mailbox's room (`params.missing`, always `mail:Mail`, and e.g. `dms:Document`,
  `mail:MailAttachment`).
- Runs over many items also ask `write` on the target of a link or unlink of a `@partOf`
  reference (the mail of an attachment, archive PDF, deposit or nested mail; the letterhead of a
  letterhead file), as the kernel does.
- The time of receipt read from a message is the topmost `Received` field with a date (the newest
  hop, at the receiving server); earlier versions took the last field (the oldest hop).
- The cut of an uncut mail whose header gives neither `receivedAt` nor `sentAt` keeps the time of
  the import (it took the time of the cut) and warns `mail.no_date`, as `import` does.
- `import` names the archive PDF it brought (`archivePdf`) also for a mail stored uncut.

### Upgrading to 0.16.0

- Update the kernel to 0.13.0 (or 0.13.0-alpha.1) first, and the way module `mail-smtp` and the
  sending drone together with `mail`: a drone of earlier versions finds no new mails (they carry
  orders, not `sendStatus` `queued`), and `sendJob` hands it none.
- The upgrade itself writes nothing over the old queue. After it, the schedule `convertStock`
  turns the mails of the old queue outside its send window into orders, 50 every 10 minutes.
  The mails in the old send window are not touched by it: **a mailbox administrator must stop the
  sending drone of the earlier version and then call `upgradeStock` while `next` is set**; until
  then they stay in the old queue (`readyToSendStock`) and only a drone of the earlier version
  sends them.
- After the upgrade the kernel's sync report may list `requiresUnmet` for `mail:Mailbox`: mailboxes
  of earlier versions carry no `dms:Channel` yet. It clears once `prepareStock` has run its phase
  `channel` (as before, run `prepareStock` while `next` is set).
- A module that read `sendStatus` `queued`, `sent` or `failed` of new mails reads the filters
  `needsSend`, `sent` and `sendFailed` or the send log instead.

- Campaigns queued before 0.16 have no `mail:Campaign` and their mails no `campaignRef`. Nothing is
  migrated: the first `sendRendered`, `pauseCampaign` or `cancelCampaign` of such a mailing from a
  mailbox creates its campaign; existing mails are not linked to it. For them the campaign's
  state still holds back their waiting mails (the window looks the campaign up by the mailing's
  id and the mailbox), but `readyToSend` does not hold back those already in the window, and
  `deleteCampaign` counts them by `campaign` and `queueMailbox`, not by the link. `sendJob`
  refuses them while the campaign is paused or cancelled: the sending drone must report a mail
  refused with `mail.campaign_paused` as `retry` with `errorId: "mail.campaign_paused"` (or an
  `error` starting with it; after releasing its lock; this counts no attempt), and drop one
  refused with `mail.campaign_cancelled` without a report, else it is offered again and again.
  For the job drone: add `"retryIds": ["mail.campaign_paused"]` and
  `"closedIds": ["mail.campaign_cancelled"]` to its settings (the text `base:settings` of its
  account); without `retryIds` it reports the refusal as `failed`.
- The sending drone's profile `mail-smtp:dispatcher` now reads `mail:Campaign` in `mail` and
  `mail-private`: `readyToSend` sees a campaign's `paused` and `cancelled` only through it. Update
  the way module `mail-smtp` together with `mail`.
- `sendRendered` (and sending a failed mail of a mailing again) refuses a mailing that has no
  `mailbox` reference or points to another mailbox (`mail.campaign_not_released`): a mailing
  module that left the reference out sets it to the mailbox it sends from. `pauseCampaign` by the
  dispatcher creates a campaign only at that mailbox as well (else `mail.campaign_not_released`).
- `send` and `cancelSend` refuse a mail that belongs to no mailbox (`mail.not_sender` with
  `mailbox: null`; a failed mail of a mailing sent again: `mail.no_sender`): link such mails to
  their mailbox first.
- A mailing module that deleted the cancelled mails of a campaign calls `deleteCampaign` first
  (while `more`): the cancelled mails that were in the send window are protected until it releases
  them.
- A mailing module that paused a campaign by its mailing's `status` only (which the module's
  carrier cannot read) calls `pauseCampaign` and `resumeCampaign` instead. `sendRendered` and
  `cancelCampaign` keep their parameters and answers; a mailing to be queued again after it was
  cancelled needs `deleteCampaign` first.
- A mailbox whose room still holds campaigns: delete them with `deleteCampaign` before deleting
  the mailbox.

- Mails freeze last, in every folder (mails in `Trash` and `Drafts` too), and never without the
  archive PDF they want. Run `upgradeStock` until `inbox.more` is false (`convertStock` does all
  but the open received mails):
  archive tasks become open archive PDFs of their frozen mails (or archive orders of open ones)
  and are deleted (`mail:ArchiveTask` stays declared for that); mails waiting for TNEF get
  `mail:TnefOrder` at their TNEF attachments (out of `mail-work/tnef`, tries cleared, `waitsFor`
  cleared); open received mails get `mail:Imported` (`stock`) and their archive order. Stop the
  archiving and TNEF workers of earlier versions first.
- Update the archiving worker, the TNEF worker and the cutting drone together with `mail`: they
  lock the new orders (`readyToArchive`, `needsArchiveStock`, `readyToTnef`, `readyToCut`,
  `readyToRecheck`, `needsRecheckStock`) and report failed attempts to the kernel (`fail`).
  `failTnef`, `failArchivePdf`, `failRecheck` and `retryArchive` are removed; `failCut` takes only
  `restart`. Failures are resolved in the administrators' failure list.
- The mail attributes `archivePdfAt`, `archiveTries`, `archiveError` and `archiveRetryAfter` are
  dropped. A module that read them, or `waitsFor`, reads the orders and the filters instead.
- Sent mails now freeze after `bounceWait` (default 30 days) of their mailbox; set it per mailbox
  to change that.
- Received and sent mails stay open until they freeze and are protected meanwhile. A mailing
  module whose carrier changes or deletes campaign mails needs `create` on `mail:CampaignWrite` at
  the rooms of those mails.
- Importers may give `archive`, `origin` and `archivePdf` to `import`, and use `attachArchivePdf`.
  Whoever reports bounces and complaints (`recordDeliveryEvent`) includes the profile
  `mail:deliveryReporter`.
- The sending drone may report `not_sent` (with `errorId` `setup.*`) for an attempt that never
  handed the mail over, and must expect `resend: true` at most once per order.

## 0.15.0 (unreleased)

- `reply` and `forward` failed on every call (404 `module.impersonate_denied`): they read the mail
  as carrier `system` to refuse a mail that is still being cut, but were not declared to
  impersonate it. `compose` and `draft` (and `forward`, which stores its draft like `draft`) read
  the room of the mailbox as the carrier; undeclared, that read failed and they fell back to the
  room the caller sees, so they failed (`mail.not_a_mailbox`, "the mailbox has no room") for a
  caller without an assignment in the mailbox's room. All four are now declared with
  `impersonates: ["system"]`; what they write is still written in the caller's identity.
- A test checks, for every operation, that each carrier its code can reach (`system` or `owner`)
  is declared in its `impersonates`.
- Documentation: the operations that write or read as the carrier include `cutMail`, `failCut`,
  `retryCut`, `cutJob` and `recheckJob`; `retryCut` has its row in the operations table, and the
  tenant administrator's guide names it for `mailboxAdmin`.
- `retryCut` answered a mailbox administrator (profile `mailboxAdmin`, which reads no mails) with
  409 `mail.not_waiting`. It now reads the mail as the carrier and checks the right first: a caller
  who may write the mail's mailbox (the mail, when it has none) opens the cut again; any other
  caller gets `mail.not_mailbox_admin`, also for an id that is not found, before anything about
  the mail (`mail.not_failed`) is told.
- The last cut report froze no mail (warning `mail.cannot_freeze`): the kernel asks `freeze` on
  every type the mail carries, and the carrier held no freeze right on `mail:CutRecord`, which is
  still attached when the report asks. The carrier now holds it where it freezes mails; the record
  is removed in the same order before the freeze.
- `import` of an uncut mail without `receivedAt` no longer fails with `value.required`: the mail
  holds the time of its import, and the new `mail:CutRecord` attribute `cutReceivedGiven` records
  whether the importer gave `receivedAt`. `cutJob` hands out `receivedAt` and the cut keeps it only
  when it was given; otherwise the cut takes the date the drone reads. A record without the
  attribute (stored by earlier versions) counts as given when the mail has `receivedAt`.
- `sendJob` answers `mail.not_a_mailbox` (404) when the mail points to a mailbox the caller cannot
  read (the kernel hides that reference), instead of `mail.no_sender`, which made the sending
  drone fail the mail for good; `mail.no_sender` stays for a mail without a mailbox.
- `cancelCampaign` reads the mailing's status in the caller's identity first and as the carrier
  only when that fails: the carrier need not read the mailing's module type, so a sender who is
  not the dispatcher could not stop the mails of a cancelled mailing.
- `sendJob` documents that the sending drone's account needs read on the mailbox.
- The send window documentation says that a paused or cancelled mailing holds its waiting mails
  back only if the module's carrier can read it, which it cannot: `cancelCampaign` stops them.
- `linkMailboxRoom` answers `rehomed`: whether `dms:adoptChannel` moved the channel's own room
  (`channelRoom`) to the mailbox's room in this call.
- `mail.room_unreadable` has the status 404, like the other rights refusals.
- Create rights at a mailbox of a mailbox connection (`import` into a mailbox not adopted yet,
  `addSource`, `send`): its room lies below the connection's room, outside the module's rooms,
  where profiles such as `fetcher` and `importer` hold no create right. The check now succeeds
  when the caller may create at any room the mailbox's mails go to: for a connection mailbox its
  room or `mail-private`, otherwise its room.
- `checkMail` guards the reverse end `replacedBy` as well as `replaces`: only the module links or
  unlinks either (`mail.module_only`); the hook is registered for both ends.
- `recheckJob` no longer hands out `lastKey` (it was only written together with `matches` or
  `differs`, after which the job answers `mail.not_waiting`). Its task names `limits`: `module`
  (`mail_read::parse::Limits::MODULE`) or `cut` (the new `Limits::CUT`, 10 000 objects and 1 000
  nested mails) for a mail that still carries `mail:CutRecord` or has more objects or nested mails
  than the module reads, so the drone
  reads the original with the limits the stored values were read with.

- The commit hook `checkMailboxRoom` no longer refuses a caller who cannot read the mailbox: the
  carrier makes a person's own mailbox (`createOwnMailbox`) and a connection's mailbox
  (`createConnectionMailbox`) before the operation hands on the rights, so the caller cannot read
  it yet at the commit of that order. The checks hold for everyone; such a caller gets the error
  ids without the rooms or mailboxes involved.
- `linkMailboxRoom`: `mailboxAdmin` reads `base:Room` in `mail`, since the kernel leaves rooms the
  caller cannot read out of its view; a room it cannot see is `mail.room_unreadable` (was the
  misleading `mail.order_result`).
- `prepareStock`, phase `mailboxRooms`: a mailbox without a room that lies outside the module room
  (for example directly in the root room) is reported as failed (`mail.mailbox_outside_module`,
  reason `outside_module_room`), no longer passed over silently.
- The profile `keeper` (carrier `system`) may place and remove `dms:Channel` wherever it places and
  removes mailboxes (`mail`, `mail-private`, `mail-work/imap-proposal`, and the root room for the
  rooms of connection mailboxes): a
  mailbox carries its channel part, and the kernel checks place and remove on every type of the
  object, so `createMailbox` failed (`rights.denied`, place of `dms:Channel`) when `placeWork` put
  the new mailbox into `mail-work/imap-proposal`, as did `prepareStock` (`mailboxes`) and every
  move of a mailbox into its room. No other profile places or removes mailboxes. At the root room
  the right stands beside the one on `mail:Mailbox`: `createConnectionMailbox` places the mailbox
  into its room below the connection's room, which lies in a module `mail` does not require, so no
  narrower room covers it. The module places, removes and moves only objects that carry
  `mail:Mailbox` (`mail.not_a_mailbox` otherwise), never a channel of `dms` alone.
- Every move of a mailbox names the room it leaves (`from`: the room it was created in, or the room
  it lies in apart from the work rooms), never a work room: a mailbox reached over IMAP lies in
  `mail-work/imap-proposal` as well, and the kernel refuses a move without `from` of an object in
  several rooms of its own (`move.from_required`). The phase `mailboxRooms` of `prepareStock` was
  stuck on such a mailbox. That phase now also answers `failed` and `firstFailure`: a mailbox the
  carrier cannot read is passed over and reported, and one `dms:adoptChannel` would refuse gets its
  room without the call (the phase `channel` reports it again), so the phase always moves on.
- Local names are unique within an operation: the kernel keeps them for the whole open order,
  across the orders of an operation, and answered `order.duplicate_ref` to `createOwnMailbox`
  (both assignments were named `a`, now `assignment0` and `assignment1`) and to a `prepareStock`
  call giving several mailboxes a room (each room is now named `room-<mailbox>`).
- Rights to create are asked at the room meant, not beside an object: since WIT 0.10
  `may(<object>, "create@…")` asks in every room the object lies in of its own, the work rooms
  included, where no person holds rights. `import` into a mailbox not adopted yet, `sendRendered`,
  `cancelCampaign` and `send` ask at the mailbox's room (the room it points to, else the room it
  lies in apart from the work rooms), `addSource` at the room of the mail's mailbox (or of the
  source, for a mail without a mailbox), and `createOwnMailbox` asks whether the caller already
  imports into the room of the own mailbox. Before, an importer of a mailbox reached over IMAP got
  `mail.not_importer`.
- Re-check contract: `recheckMail` takes `idempotencyKey` (required, kept as `lastKey`) as
  `cutMail` does, and `key` as the mail key the drone read (information only, `keyMatches` in the
  answer). In `stored` of `recheckJob`, `null` means not compared: `texts` always names `txt` and
  `html` (null without a text), an empty `to` is null, and `attachments` leaves out the parts
  unpacked from a TNEF attachment. `mail-read` has `stored::Stored` (with `of_mail`, `of_streamed`
  and `to_json`), which gives these values from a reading of the original; `recheckJob` builds
  `stored` with it.
- `setup` adopts no mailbox and calls no other module, so an upgrade cannot hold the module back
  in a tenant: mailboxes of earlier versions become channels through the phase `channel` of
  `prepareStock` (which passes over and reports those `dms:adoptChannel` would refuse) and when
  they are created or moved. `setup` answers `pendingChannels` when such mailboxes are left.
- The profile `keeper` (carrier `system`) reads `base:Carrier` at the root room: linking a mailbox
  to its readers (`createOwnMailbox`, `createMailbox` with `readers`) is a lookup on the accounts
  linked and was refused (`rights.denied`, read on `base:Carrier`). It also reads `base:Room` in
  `mail` and `mail-private`, named there besides its right at the root room: a carrier's view lists
  only the rooms it may read, and the room checks of `dms:adoptChannel` rely on it.
- The component is built against WIT `i3cm:module@0.12.0` (was 0.8.0); `module.ts` names
  `minKernel` 0.12.7, as `dms` 0.6 does. Since WIT 0.10 `may` takes a fallback room (the module
  passes none) and answers `create@…` at a room as an order creating there would, also when the
  caller cannot read the room: `createOwnMailbox` (`create@mail:OwnMailbox` at `mail`) and
  `createMailbox` no longer need read on the room. Reports of drones and workers ask for
  `create@mail:Report` at the work room the object lies in, no longer at the object: since WIT
  0.10 a create asked at an object means a create beside it, as a part of its whole too, which a
  deposit or an attachment never passes.
- `createMailbox` and `createConnectionMailbox` ask `may(…, "create@mail:Mailbox+dms:Channel")`:
  a mailbox requires a channel, and the kernel answers `false` for `create@mail:Mailbox` alone on
  a room or on an object that is no channel, so both refused every caller. `mailboxAdmin` may
  create `dms:Channel` in `mail`; the module of a mailbox connection must give its owner and
  drone create on both types in the connection's room.
- `storeArchivePdf` has no size limit of its own any more: a PDF larger than module code may read
  is taken unread (without the `%PDF-` check) and assigned by the carrier; only the instance's
  upload limit applies. Before, it was refused with `mail.too_large` above 16 MiB.
- Re-check of mails stored from a stripped copy: new type `mail:Recheck` (an object of its own
  beside the mail, `@noFreeze`; `mail`, `status` `open`/`matches`/`differs`/`failed`,
  `checkedAt`, `replacement`, `tries`, `retryAfter`, `error`, `lastKey`), written only by the
  module (`checkModuleOnly`). `import` with `stripped` makes one in the same operation (answer
  `recheck`); `prepareStock` has a last phase `recheck` for the stock (filter `recheckStock`: top
  mails with an original over 16 MiB that are cut, not sent and no replacement; mails with a
  re-check are passed over). New operations for the cutting drone `recheckJob` (the original and
  what was stored: key, Message-ID, subject, sender, `to`, `sentAt` in UTC, number of attachments,
  sha256 of the stored texts), `recheckMail` (idempotent on `idempotencyKey`, kept as `lastKey`; `key`, the mail key the drone
  read, is information only and compared in the answer, `keyMatches`; a difference stores the same
  original again as a new uncut mail with `mail:CutRecord` that `replaces` the old one) and
  `failRecheck`; new filters `needsRecheck`, `readyToRecheck`, `recheckDiffers`; new error
  `mail.recheck_failed` (409). `mail:Mail` gets `replaces` (other end `replacedBy`), linked only by
  the module (`checkMail`). Stage 2 of the duplicate check (the end of a cut) passes over replaced
  mails. Rights: `cutter` reads and writes `mail:Recheck` in `mail` and `mail-private`, `keeper`
  reads, creates and writes it there and places it anywhere, `reader` (and `ownerGrant`) read it.

- Mailboxes are inbound channels of `dms` (requires `dms` 0.6.0): `mail:Mailbox` requires
  `dms:Channel`. `createMailbox`, `createOwnMailbox` and `createConnectionMailbox` create the
  mailbox as the module's carrier with its channel part (`name`, `kind` `mailbox`, `state`
  `active`; no room link, ingest lists or channel readers) and then call `dms:adoptChannel` as the
  carrier with the mailbox's room, `ingestTypes` mails and attachments, and `ingestRooms` the
  rooms the import creates in (its room; for a connection's mailbox also `mail-private`).
  `linkMailboxRoom`, `prepareStock` (phase `mailboxRooms`) and a taken-over connection mailbox
  adopt again when the room changes. `createMailbox` now asks the caller's right to create a
  mailbox in `parent` with `may` (`rights.denied`) and creates as the carrier: only a module
  carrier may create a channel of the kind `mailbox`. The profile `keeper` may read, create and
  write `dms:Channel` in `mail` and `mail-private`.
- Mailboxes of earlier versions become channels: `prepareStock` has a new phase
  `channel` (after `mailboxRooms`; mailboxes without a room are skipped and counted). New filters
  `withoutChannel` and `channelToAdopt`.
- `import` into a channel asks `dms:mayIngest` in the caller's identity: an importer allowed to
  create mails and attachments in the channel's ingest rooms delivers without reading the
  mailbox. A refused caller who cannot read the mailbox gets `mail.not_a_mailbox`, as for an
  unknown id. After the rights, a paused channel answers `dms.channel_paused` and a retired one
  `dms.channel_retired` (409). Mailboxes not adopted yet keep the earlier check.
- `send`, `sendRendered` and `sendJob` refuse a mailbox whose channel is retired
  (`mail.mailbox_retired`, 409); a paused channel still sends. `sendJob` reads the state as the
  carrier.
- Module code calls other modules' operations also in the caller's identity (`Host::call`).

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

## 0.14.2

- `sendJob` failed for the sending drone with 404 `mail.not_a_mailbox` ("the mailbox has no
  room"), even when the drone could read the mailbox: it reads the room of the mail's mailbox,
  and a drone may not read rooms. `sendJob` now reads it as carrier `system`; it still writes
  nothing.
- The last cut report froze no mail (warning `mail.cannot_freeze`): the kernel asks `freeze` on
  every type the mail carries, and the carrier held no freeze right on `mail:CutRecord`, which is
  still attached when the report asks. The carrier now holds it where it freezes mails; the record
  is removed in the same order before the freeze.
- `reply` and `forward` failed on every call (404 `module.impersonate_denied`): they read the mail
  as carrier `system` to refuse a mail that is still being cut, but were not declared to
  impersonate it. `compose` and `draft` (and `forward`, which stores its draft like `draft`) read
  the room of the mailbox as the carrier; undeclared, that read failed and they fell back to the
  room the caller sees, so they failed (`mail.not_a_mailbox`, "the mailbox has no room") for a
  caller without an assignment in the mailbox's room. All four are now declared with
  `impersonates: ["system"]`; what they write is still written in the caller's identity.
- A test checks, for every operation, that each carrier its code can reach is declared in its
  `impersonates`.
- CI: the repository is public, so its checks never run on self-hosted runners.

Upgrading from 0.14.1:
- Mails whose last cut report ran under 0.14.1 were not frozen and stay open without an archive
  task. `freezeStock`, run by an administrator who may write their mailboxes (see the operator
  guide, "Freezing"), freezes them and gives them their archive tasks; run it until it answers
  `next: null`, with `dryRun: true` first to count.
- Mails queued while `sendJob` failed stay queued; the sending drone sends them after the update.
  Nothing needs to be done.

## 0.14.1

- Views: the mail node no longer shows `cutStatus` and `cutRound`. They are attributes of the part
  type `mail:CutRecord`, which a path at `mail:Mail` cannot name; the kernel's model refuses such
  an aspect when the catalog is loaded (`aspect.unknown_name`), so 0.14.0 does not load. The
  filter `waitingForCut` shows the state of a cut.
