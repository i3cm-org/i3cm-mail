import type { CarrierDef, FilterDef, HookDef, OperationDef, PageDef, ProfileDef, RoomKindDef, ScheduleDef } from "@i3cm/lib";

/**
 * The mail module. Mails and attachments are documents of `dms`, so it requires that module;
 * letterheads are template series of `tpl` of kind `letterhead` (0.5.0-alpha.3 or later), so it
 * requires that one too. It is
 * mandatory: every tenant has it. `version` is the module's own version (the lifecycle hook runs
 * when it rises). Requires kernel 0.13.0-beta.7 (`minKernel`; a pre-release that kernel reads as
 * SemVer: room kinds and seats, the hook parameters `new` and `deletedWith`, and seat groups
 * that end with their room came with 0.13.0-beta.5, rooms protected against writing and
 * `room-protection` with 0.13.0-beta.6; `protectedBy` on objects, a room kind given later outside
 * the lifecycle hook and the hook's `report` with 0.13.0-beta.7) with the features
 * `module-transactions`, `failures`, `weak-references`, `room-kinds`, `seats`, `query-room`,
 * `host-room-protection`, `room-kind-later`, `object-protected-by` and `hook-report`
 * (`kernelFeatures`; a weak reference does not keep its target from being
 * deleted, and an older kernel would ignore the mark; the rooms of mailboxes are of the room kind
 * `mail:mailbox` with seats, which a kernel without the two features refuses; `query` with the
 * filter key `room` finds the groups, assignments and memberships placed in a room, which
 * `dropMailboxRoom` looks at before it deletes the room of a deleted mailbox): the
 * component is built against WIT `i3cm:module@0.13.0` with `seat-holders` and `seats-of` (kernel
 * feature `seats`) and `room-protection` (kernel feature `host-room-protection`: where a check
 * of a right refuses, the module tells a protected room, `room.protected`, from a missing right), whose explicit
 * transactions let a run over many mails write each one alone, whose `fail` reports work to
 * the kernel's failure list, and whose `blockers` tells what would stand in the way of a delete
 * (a component that imports it does not link on earlier kernels). Sending is an order on the mail (`mail:SendOrder`, a processing type
 * with the kernel's failures), its send window a named filter with `first`, and its checks a
 * transaction hook. Kernels from 0.12.2 to 0.13.0-alpha.1 refuse the pre-release `minKernel`
 * (`module.bad_part`), so the component never reaches a kernel that cannot link it.
 */
export const module = { name: "mail", requires: ["base", "dms", "tpl"], mandatory: true, version: "0.27.0", minKernel: "0.13.0-beta.7", kernelFeatures: ["module-transactions", "failures", "weak-references", "room-kinds", "seats", "query-room", "host-room-protection", "room-kind-later", "object-protected-by", "hook-report"] };
/** The start number of the module's colors (read by kernels that know module colors; ignored before). */
export const color = { start: 12 };
/**
 * `mail` holds the mailbox rooms (one per mailbox below it) and every mail, attachment, deposit and
 * archive PDF of the mailboxes below it. `mail-private` holds the mailboxes of mailbox connections and
 * their mails: no profile of a person names it, so a drafter or reader of `mail` does not read them; who reads
 * such a mailbox holds a seat of its room (an own mailbox: its owner, seated by
 * `createOwnMailbox`). The work rooms lie beside them:
 * an object lies there in addition, while a drone or worker has work on it. Module rooms lie
 * directly below the root room; the `/` is part of the name. `mail-work/tnef` and `mail-work/archive`
 * are no longer used (the orders of the inbox and the archive need no work room) and stay for
 * the objects earlier versions put there. A drone or worker gets one profile assigned without a
 * room, so that each right acts at the room it names: rights to read in `mail` and
 * `mail-private`, and either to write in its work room (the sending and depositing drones) or to
 * write the orders it works off (the TNEF and archiving workers, the cutting drone).
 */
export const rooms: string[] = ["mail", "mail-private", "mail-work", "mail-work/smtp", "mail-work/imap-proposal", "mail-work/tnef", "mail-work/archive"];

// Every right on mails names `dms:Document` as well: a right on `mail:Mail` does not cover the
// inherited document part of a mail. Rights carry no conditions: who may report on what a drone or
// worker handled is decided by its right to write (lock) the order it reports on
// (`mail:SendOrder`, `mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder`,
// `mail:CutRecord`, an open `mail:ArchivePdf` or `mail:Recheck`), or, for the depositing drone
// and mails queued by earlier versions, by the work room the object lies in and the marker type
// `mail:Report`, which a drone may create in its work room only.
export const profiles: ProfileDef[] = [
  /** Reads mailboxes, mails, attachments, deposits and archive PDFs below the room it is assigned
   * at. Assigned at the room of a mailbox, it reads that mailbox and what lies in its room. */
  { name: "reader", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document", "mail:Deposit", "mail:ArchivePdf", "mail:Source", "mail:CutRecord", "mail:Recheck", "mail:Campaign", "mail:SendOrder", "mail:SendLog", "mail:SendOrderFailure", "mail:Imported", "mail:TnefOrder", "mail:ArchiveOrder", "mail:RecheckOrder", "mail:DeliveryEvent", "mail:TnefOrderFailure", "mail:ArchiveOrderFailure", "mail:RecheckOrderFailure", "mail:CutRecordFailure", "mail:ArchivePdfFailure", "mail:RecheckFailure"], room: "mail" },
    // loose parts of attachments (page images, unpacked parts) are documents and images of `dms`
    { sign: "+", art: ["read"], types: ["dms:Image"], room: "mail" } ] },
  /** For importers: reads and creates mails; changes and deletes nothing. */
  { name: "importer", includes: ["mail:reader"], rights: [
    { sign: "+", art: ["create"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" } ] },
  /**
   * For fetching drones: stores mails in mailboxes (`import`) without reading any mail. It reads
   * mailboxes only; `import` checks that it may create mails and attachments at the room(s) the
   * mailbox's mails go to (for a mailbox adopted as a channel of `dms`: `dms:mayIngest`) and
   * then writes as the carrier, and its duplicate search runs as the carrier too
   * (`mail.duplicate` names only the id of the mail there). Assign it without a room: it acts in
   * `mail` and in `mail-private`.
   */
  { name: "fetcher", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "mail-private" },
    { sign: "+", art: ["create"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" },
    { sign: "+", art: ["create"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail-private" } ] },
  /** Works with mails: also changes, moves and deletes them, and writes drafts; does not send. */
  { name: "drafter", includes: ["mail:importer"],
    selfService: "drafters read every mail below the module room anyway; relinking a mail or attachment opens nothing to themselves", rights: [
    { sign: "+", art: ["write", "delete", "place", "remove"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" },
    // a draft whose sending failed or was withdrawn carries its send log: deleting the draft deletes
    // the log with it (kernels before 0.13.0-beta.1 ask for delete on every type of the object,
    // later ones for one; the right is on the module's types only, so it deletes nothing but mails;
    // `checkMail` keeps sent and held mails, `checkModuleOnly` lets only a whole delete through)
    { sign: "+", art: ["delete"], types: ["mail:SendLog"], room: "mail" },
    // only a plain draft moves: from kernel 0.13.0-beta.3 the right on one original type of an
    // object moves it with every other type, and the kernel runs no hook on place and remove, so
    // a block keeps a mail placed for sending (`mail:SendOrder`, its failure type), sent or failed
    // (`mail:SendLog`) or received (`mail:Imported`) where it is for a drafter; the module's own
    // moves run as its carrier, which holds no such block
    { sign: "block", art: ["place", "remove"], types: ["mail:SendOrder", "mail:SendOrderFailure", "mail:SendLog", "mail:Imported"], room: "mail" },
    // the archive PDF comes from the worker: a drafter has no right of its own to create or write it,
    // only to delete it and to move it with its mail (the write right on a mail still reaches its
    // archive PDF through @inheritsRights)
    { sign: "+", art: ["delete", "place", "remove"], types: ["mail:ArchivePdf"], room: "mail" },
    // a deposit is made, confirmed and queued only through the operations; deleting one cancels it
    { sign: "+", art: ["delete"], types: ["mail:Deposit"], room: "mail" },
    // letterheads frame the drafts a drafter deposits and a sender sends: series of `tpl`, read
    // with `tpl:user` assigned at their room (by default the room `letterheads` below `tpl`; the
    // module looks at the mark itself), and the letterheads of earlier versions, kept for the stock
    { sign: "+", art: ["read"], types: ["mail:Letterhead", "mail:LetterheadFile"], room: "mail" },
    // archive tasks of earlier versions, until upgradeStock or convertStock turned them into
    // open archive PDFs
    { sign: "+", art: ["read"], types: ["mail:ArchiveTask"], room: "mail" } ] },
  /** Sends what a drafter writes: `send`, `withdrawSending` (`cancelSend`), `resolveUnclear` and
   * `sendRendered` without a mailing ask for `create@mail:SendRight` at the room of the mailbox.
   * Attaching `mail:SendOrder` to a draft is sending too (the module fills it in); the mail is
   * taken back with `withdrawSending`, never by detaching the order. Assigned at the room of a
   * mailbox, it sends from that mailbox only. */
  { name: "sender", includes: ["mail:drafter"], rights: [
    { sign: "+", art: ["create"], types: ["mail:SendRight"], room: "mail" },
    { sign: "+", art: ["create"], types: ["mail:SendOrder"], room: "mail" } ] },
  /** Kept so that existing assignments keep working: the rights of `sender`, none of its own.
   * Assign `drafter` or `sender` instead. */
  { name: "clerk", includes: ["mail:sender"], rights: [] },
  /**
   * The profiles of the seats of a mailbox room (room kind `mailbox`, below): flat, without a room,
   * so that each acts where the seat is, at the room of one mailbox and below it. Same arts and
   * types as `reader`, `drafter`, `sender` and, for the owner, `importer`; the kernel gives them to
   * the holders of a seat through the seat's group. Whoever may grant memberships at the room and
   * holds these rights there seats people on `informed`, `handler` and `responsible`; `owner` is seated
   * by `createOwnMailbox` for the person who makes an own mailbox.
   */
  { name: "seatReader", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document", "mail:Deposit", "mail:ArchivePdf", "mail:Source", "mail:CutRecord", "mail:Recheck", "mail:Campaign", "mail:SendOrder", "mail:SendLog", "mail:SendOrderFailure", "mail:Imported", "mail:TnefOrder", "mail:ArchiveOrder", "mail:RecheckOrder", "mail:DeliveryEvent", "mail:TnefOrderFailure", "mail:ArchiveOrderFailure", "mail:RecheckOrderFailure", "mail:CutRecordFailure", "mail:ArchivePdfFailure", "mail:RecheckFailure"] },
    { sign: "+", art: ["read"], types: ["dms:Image"] } ] },
  /** The seat `handler`: what `drafter` (with `importer`) gives, at the mailbox's room. */
  { name: "seatDrafter", includes: ["mail:seatReader"],
    selfService: "drafters read every mail of the mailbox anyway; relinking a mail or attachment opens nothing to themselves", rights: [
    { sign: "+", art: ["create"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"] },
    { sign: "+", art: ["write", "delete", "place", "remove"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"] },
    { sign: "+", art: ["delete"], types: ["mail:SendLog"] },
    // interim, until the kernel runs hooks on place and remove: as in `drafter`, a block keeps a
    // mail placed for sending, sent or failed, or received where it is for a drafter (the right on
    // one original type moves an object with all its types); the module's own moves run as its
    // carrier, which holds no such block. `seatSender` includes this profile and so the block, as
    // `sender` includes `drafter`
    { sign: "block", art: ["place", "remove"], types: ["mail:SendOrder", "mail:SendOrderFailure", "mail:SendLog", "mail:Imported"] },
    { sign: "+", art: ["delete", "place", "remove"], types: ["mail:ArchivePdf"] },
    { sign: "+", art: ["delete"], types: ["mail:Deposit"] },
    { sign: "+", art: ["read"], types: ["mail:Letterhead", "mail:LetterheadFile"] },
    { sign: "+", art: ["read"], types: ["mail:ArchiveTask"] } ] },
  /** The seat `responsible`: what `sender` gives, at the mailbox's room. */
  { name: "seatSender", includes: ["mail:seatDrafter"], rights: [
    { sign: "+", art: ["create"], types: ["mail:SendRight"] },
    { sign: "+", art: ["create"], types: ["mail:SendOrder"] } ] },
  /** The seat `owner` of an own mailbox: what `importer` gives (read, and store mails), at the
   * mailbox's room. mail neither assigns it directly nor includes it in another profile. */
  { name: "seatOwner", includes: ["mail:seatReader"], rights: [
    { sign: "+", art: ["create"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"] } ] },
  /** Manages mailboxes; may call `createMailbox`, `linkMailboxRoom`, `retryCut`, `freezeStock`
   * and `upgradeStock`. It reads no mails: `freezeStock` freezes the mails of the mailboxes it may
   * write all the same (the module freezes as its carrier). It does not name readers: `readers` of
   * a mailbox is derived from the seats of its room, and whoever may grant there seats people
   * (`createMailbox {readers}` seats them in the caller's name). It is the only profile that writes
 * mailboxes, so only it (and the tenant administrator) switches `depositWithPassword` and `fetch`.
   * It reads the letterheads of earlier versions, which the page `letterheads` lists. */
  { name: "mailboxAdmin",
    selfService: "writing mailboxes (their servers, accounts and sending settings) is the task of this administering profile", rights: [
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Mailbox"], room: "mail" },
    // a mailbox is created with its `dms:Channel` part: `createMailbox` asks whether the caller may
    // create both at once (`create@mail:Mailbox+dms:Channel`)
    { sign: "+", art: ["create"], types: ["dms:Channel"], room: "mail" },
    // `linkMailboxRoom` finds the room a mailbox lies in through the caller's view, which shows
    // only rooms the caller may read
    { sign: "+", art: ["read"], types: ["base:Room"], room: "mail" },
    // archive tasks of earlier versions, until upgradeStock turned them into archive PDFs
    { sign: "+", art: ["read"], types: ["mail:ArchiveTask"], room: "mail" },
    // letterheads of earlier versions, for the page that shows whether prepareStock brought them
    // over to tpl (read only: no profile writes them)
    { sign: "+", art: ["read"], types: ["mail:Letterhead"], room: "mail" } ] },
  /**
   * For modules that only build messages from a mailbox (`compose`): reads mailboxes and letterheads.
   * A person holding it may also make a mailbox of their own (`createOwnMailbox`, by the marker
   * `mail:OwnMailbox`), below `mail-private`, and then reads and imports into that mailbox.
   */
  { name: "mailboxUser", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Letterhead", "mail:LetterheadFile"], room: "mail" },
    { sign: "+", art: ["create"], types: ["mail:OwnMailbox"], room: "mail" } ] },
  /**
   * For whoever reports bounces and complaints of sent mails (a drone reading delivery status
   * notifications, a mailing module): reads mails and may report on them (`recordDeliveryEvent`,
   * by the marker `mail:DeliveryReport`). Include it in the reporter's profile, without a room.
   */
  { name: "deliveryReporter", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mail"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:Mail"], room: "mail-private" },
    { sign: "+", art: ["create"], types: ["mail:DeliveryReport"], room: "mail" },
    { sign: "+", art: ["create"], types: ["mail:DeliveryReport"], room: "mail-private" } ] },
  /**
   * Kept for series of kind `other`: since `tpl` 0.5.0-alpha.3 a series of kind `letterhead` is a
   * letterhead without a mark, and nobody needs this profile to make one. It marks template series
   * of `tpl` as letterheads (`mail:LetterheadSeries`), in `tpl` and the rooms below it. Nobody takes the mark off (no `delete`: a right to delete one type would
   * delete the whole series); a letterhead ends with `tpl:retire`. The series, its editions and
   * assets are written with the rights of `tpl` (`tpl:author`), and only `tpl:publish` makes an
   * edition the one in force. Give it together with `tpl:user` (or `tpl:author`) at the room of
   * the series: the kernel shows the series only to who reads it. The mark goes only onto a series
   * of kind `other` or `letterhead` (`checkLetterheadSeries`).
   * Letterheads of earlier versions (`mail:Letterhead`) are no longer written by anyone but the
   * module.
   */
  { name: "letterheadEditor", rights: [
    { sign: "+", art: ["read", "create", "write"], types: ["mail:LetterheadSeries"], room: "tpl" } ] },
  /**
   * For the archiving worker: reads mailboxes, mails, attachments and archive PDFs, and locks the
   * orders to archive (`mail:ArchiveOrder`, filter `readyToArchive`) and, for mails frozen before
   * their PDF was made, the open archive PDFs (`needsArchiveStock`) by `write`; `checkModuleOnly`
   * keeps it from changing them directly. It reports with `archiveJob` and `storeArchivePdf`, and
   * failed attempts to the kernel (`fail`). It reads the failures of both
   * (`mail:ArchiveOrderFailure`, `mail:ArchivePdfFailure`), so that `needsArchivePdf` and
   * `needsArchiveStock` leave out work whose failure hangs for it as well. Assign it without a room.
   */
  { name: "archiver",
    selfService: "the archiving worker ends the order it reported on; that it then may no longer lock it is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "mail:ArchivePdf", "dms:Document", "dms:Image"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "mail:ArchivePdf", "dms:Document", "dms:Image"], room: "mail-private" },
    { sign: "+", art: ["read"], types: ["mail:ArchiveOrderFailure", "mail:ArchivePdfFailure"], room: "mail" },
    { sign: "+", art: ["read", "write"], types: ["mail:ArchiveOrder", "mail:ArchivePdf"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:ArchiveOrderFailure", "mail:ArchivePdfFailure"], room: "mail-private" },
    { sign: "+", art: ["read", "write"], types: ["mail:ArchiveOrder", "mail:ArchivePdf"], room: "mail-private" } ] },
  /**
   * For the TNEF unpacking worker (`winmail.dat`): reads mailboxes, mails and attachments, and
   * locks the orders to unpack (`mail:TnefOrder`, filter `readyToTnef`) by `write`
   * (`checkModuleOnly` keeps it from changing them). It reports with `tnefJob` and `addTnefParts`,
   * and failed attempts to the kernel (`fail`). It reads their failures (`mail:TnefOrderFailure`),
   * so that `needsTnef` leaves out orders whose failure hangs for it as well. Assign it without a
   * room.
   */
  { name: "tnefReader",
    selfService: "the unpacking worker ends the order it unpacked; that it then may no longer lock it is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document", "dms:Image"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document", "dms:Image"], room: "mail-private" },
    { sign: "+", art: ["read"], types: ["mail:TnefOrderFailure"], room: "mail" },
    { sign: "+", art: ["read", "write"], types: ["mail:TnefOrder"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:TnefOrderFailure"], room: "mail-private" },
    { sign: "+", art: ["read", "write"], types: ["mail:TnefOrder"], room: "mail-private" } ] },
  /**
   * For the cutting drone (mails the module could not read or cut itself): reads mailboxes, mails
   * and attachments, and locks by `write` the uncut mails (`mail:CutRecord`, `readyToCut`), the
   * open mails to re-check (`mail:RecheckOrder`, `readyToRecheck`) and the re-checks of frozen
   * mails (`mail:Recheck`, `needsRecheckStock`); `checkModuleOnly` keeps it from changing them. It
   * reports with `cutJob`, `cutMail`, `failCut` (restart only), `recheckJob` and `recheckMail`,
   * and failed attempts to the kernel (`fail`). It reads the failures of the cuts and re-checks
   * (`mail:CutRecordFailure`, `mail:RecheckOrderFailure`, `mail:RecheckFailure`), so that
   * `needsCut`, `needsRecheck` and `needsRecheckStock` leave out work whose failure hangs for it
   * as well. Assign it without a room.
   */
  { name: "cutter",
    selfService: "the cutting drone ends the work on a mail it cut; that it then may no longer lock it is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document", "dms:Image"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document", "dms:Image"], room: "mail-private" },
    { sign: "+", art: ["read"], types: ["mail:CutRecordFailure", "mail:RecheckOrderFailure", "mail:RecheckFailure"], room: "mail" },
    { sign: "+", art: ["read", "write"], types: ["mail:CutRecord", "mail:RecheckOrder", "mail:Recheck"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:CutRecordFailure", "mail:RecheckOrderFailure", "mail:RecheckFailure"], room: "mail-private" },
    { sign: "+", art: ["read", "write"], types: ["mail:CutRecord", "mail:RecheckOrder", "mail:Recheck"], room: "mail-private" } ] },
  /**
   * Only for the carrier `system`: creates the room of a new mailbox, moves the mailbox into it and
   * points the mailbox to it (also for `linkMailboxRoom`); creates the mailbox of a mailbox
   * connection and its room below the connection's room; stores imported mails into mailboxes;
   * places objects in the work rooms and mails in the room of their mailbox;
   * records the sending drone's reports; attaches and detaches the orders of the inbox and the
   * archive (`mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder`, `mail:CutRecord`) and
   * `mail:Imported`; stores archive PDFs and freezes them with their PDF; freezes received and sent
   * mails once their work is done (`freezeReady`, `freezeStock`); records delivery events and the
   * sources of mails; makes and records the re-checks of mails stored from a stripped copy, and on
   * a difference stores the original again as a new uncut mail (as at an import); turns archive
   * tasks of earlier versions into open archive PDFs; creates, changes and deletes the campaigns
   * of mailings.
   */
  { name: "keeper",
    selfService: "only the carrier system holds this profile; module code writes with it after its own checks", rights: [
    // received and sent mails freeze with their parts (attachments, nested mails, deposits, archive
    // PDFs of earlier versions) and the types they keep (`mail:SendLog`, `mail:Imported`, part
    // types of other modules); the kernel asks `freeze` on every explicit type the object carries,
    // so the right names all types. The orders (`@noFreeze`) are detached before a mail is ready
    // to freeze. Archive PDFs are frozen with their PDF, delivery events when they are created.
    // The module writes no text at a frozen mail, so it holds no derive
    { sign: "+", art: ["freeze"], types: ["*"], room: "mail" },
    { sign: "+", art: ["freeze"], types: ["*"], room: "mail-private" },
    // the inbox work and the archive orders (attached at import, when a mail is cut or sent,
    // detached with the worker's report), where received mails came from, and delivery events of
    // frozen mails
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Imported", "mail:TnefOrder", "mail:ArchiveOrder", "mail:RecheckOrder", "mail:DeliveryEvent"], room: "mail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Imported", "mail:TnefOrder", "mail:ArchiveOrder", "mail:RecheckOrder", "mail:DeliveryEvent"], room: "mail-private" },
    // the kernel's failures of the module's processing work: read only, to know that one hangs
    { sign: "+", art: ["read"], types: ["mail:TnefOrderFailure", "mail:ArchiveOrderFailure", "mail:RecheckOrderFailure", "mail:CutRecordFailure", "mail:ArchivePdfFailure", "mail:RecheckFailure"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:TnefOrderFailure", "mail:ArchiveOrderFailure", "mail:RecheckOrderFailure", "mail:CutRecordFailure", "mail:ArchivePdfFailure", "mail:RecheckFailure"], room: "mail-private" },
    // orders to send and send logs: placed by `send` and `sendRendered`, written with the drone's
    // reports, detached when the order ends (the log stays and freezes with the mail)
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:SendOrder", "mail:SendLog"], room: "mail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:SendOrder", "mail:SendLog"], room: "mail-private" },
    // the kernel's failure of an order: read only, to know that it hangs (written by the kernel,
    // resolved in the tenant administrators' failure list)
    { sign: "+", art: ["read"], types: ["mail:SendOrderFailure"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:SendOrderFailure"], room: "mail-private" },
    // archive tasks of earlier versions (deleted when they become open archive PDFs) and the
    // sources of mails
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:ArchiveTask"], room: "mail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:ArchiveTask"], room: "mail-private" },
    // sources are deleted with their mail (releaseReferences)
    { sign: "+", art: ["read", "create", "delete"], types: ["mail:Source"], room: "mail" },
    { sign: "+", art: ["read", "create", "delete"], types: ["mail:Source"], room: "mail-private" },
    // create: the mails of `sendRendered`, after the caller was found to create mails in the room
    { sign: "+", art: ["read", "create", "write"], types: ["mail:Mail"], room: "mail" },
    { sign: "+", art: ["read", "create", "write"], types: ["mail:Mail"], room: "mail-private" },
    // archive PDFs: made with their PDF and frozen, or (mails frozen before) made open and given
    // their PDF later
    { sign: "+", art: ["read", "create", "write"], types: ["mail:ArchivePdf"], room: "mail" },
    { sign: "+", art: ["read", "create", "write"], types: ["mail:ArchivePdf"], room: "mail-private" },
    // an archive PDF not frozen yet goes with the mail it was made from (releaseReferences)
    { sign: "+", art: ["delete"], types: ["mail:ArchivePdf"], room: "mail" },
    { sign: "+", art: ["delete"], types: ["mail:ArchivePdf"], room: "mail-private" },
    // a sent mail no longer points to its letterhead (`sent`); a letterhead referenced by a draft
    // the caller cannot read is found as the carrier
    { sign: "+", art: ["read", "write"], types: ["mail:Letterhead"], room: "mail" },
    { sign: "+", art: ["read", "write"], types: ["mail:Letterhead"], room: "mail-private" },
    { sign: "+", art: ["read"], types: ["mail:LetterheadFile"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:LetterheadFile"], room: "mail-private" },
    // letterheads are series of `tpl`: the hook `checkLetterheadSeries` reads them, and
    // `prepareStock` makes a series with its draft edition and assets of every letterhead of an
    // earlier version in the room `letterheads` below `tpl` (made with the right on `base:Room`
    // at the root) and has `tpl:publish` publish it (which asks for write on the series); it
    // marks the series. `tpl` freezes the edition itself
    { sign: "+", art: ["read", "create", "write"], types: ["tpl:Template", "tpl:Edition", "tpl:Asset"], room: "tpl" },
    { sign: "+", art: ["read", "create"], types: ["mail:LetterheadSeries"], room: "tpl" },
    { sign: "+", art: ["read"], types: ["tpl:Retired"], room: "tpl" },
    // the parts of a TNEF attachment (addTnefParts), its unpacking state, and the RTF body as text of
    // the attachment or the mail (texts and content belong to the document part)
    { sign: "+", art: ["read", "create", "write"], types: ["mail:MailAttachment", "dms:Document"], room: "mail" },
    { sign: "+", art: ["read", "create", "write"], types: ["mail:MailAttachment", "dms:Document"], room: "mail-private" },
    { sign: "+", art: ["read"], types: ["dms:Image"], room: "mail" },
    { sign: "+", art: ["read"], types: ["dms:Image"], room: "mail-private" },
    // rooms of mailboxes: below `mail`, and below the room of a mailbox connection, wherever that
    // lies (createConnectionMailbox, after its own checks at the connection). A mailbox room is of
    // the room kind `mail:mailbox` and so a folder as well (created with `base:Folder`); `create`
    // on `base:Room` also gives a room made before the kind its kind (`setup`). The room of a
    // deleted mailbox below `mail` or `mail-private` goes with it (`dropMailboxRoom`; the kernel
    // ends its seat groups with it): delete there, and read groups, assignments and memberships
    // there to see that nothing lies in the room but its seats, since ending anything else would
    // need a grant right and its refusal would abort the delete of the mailbox
    { sign: "+", art: ["read", "create"], types: ["base:Room", "base:Folder"], room: "root" },
    { sign: "+", art: ["delete"], types: ["base:Room", "base:Folder"], room: "mail" },
    { sign: "+", art: ["delete"], types: ["base:Room", "base:Folder"], room: "mail-private" },
    { sign: "+", art: ["read"], types: ["base:Group", "base:Assignment", "base:GroupMembership"], room: "mail" },
    { sign: "+", art: ["read"], types: ["base:Group", "base:Assignment", "base:GroupMembership"], room: "mail-private" },
    // named for the module rooms as well: a carrier's view lists only the rooms it may read as
    // `base:Room`, and the room checks of `dms:adoptChannel` rely on that view
    { sign: "+", art: ["read"], types: ["base:Room"], room: "mail" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "mail-private" },
    // create: the mailbox of a mailbox connection (createConnectionMailbox)
    { sign: "+", art: ["read", "create", "write"], types: ["mail:Mailbox"], room: "mail" },
    { sign: "+", art: ["read", "create", "write"], types: ["mail:Mailbox"], room: "mail-private" },
    // a mailbox is an inbound channel of `dms`: every new mailbox (createMailbox, createOwnMailbox,
    // createConnectionMailbox) is created by the carrier with its `dms:Channel` part in the same
    // create; `dms:adoptChannel` then asks for write on the object's own types (`mail:Mailbox`,
    // above) and links the channel's room and lists as the carrier of `dms`
    { sign: "+", art: ["read", "create", "write"], types: ["dms:Channel"], room: "mail" },
    { sign: "+", art: ["read", "create", "write"], types: ["dms:Channel"], room: "mail-private" },
    // the room checks see every mailbox in the room tree, also outside the module room
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "root" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Deposit"], room: "mail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Deposit"], room: "mail-private" },
    // placements, per room only the types placed there: a mailbox moves into its room and a mail
    // follows its mailbox (imported attachments and nested mails leave the room they were made in
    // and follow their mail); objects with work lie in a work room too. A mailbox carries its
    // `dms:Channel` part, and kernels before 0.13.0-beta.3 checked place and remove on every
    // explicit type of the object (from beta.3 one original type suffices and the rest goes
    // along): a mailbox carries `dms:Channel`, a mail its orders, send log and the parts of other
    // modules, an attachment its TNEF order. In the module's rooms of mails and attachments the
    // right is on every type (`*` is intended: parts of other modules a mail carries cannot be
    // listed beforehand); the module places and removes only its own objects there
    { sign: "+", art: ["place", "remove"], types: ["*"], room: "mail" },
    { sign: "+", art: ["place", "remove"], types: ["*"], room: "mail-private" },
    { sign: "+", art: ["place", "remove"], types: ["*"], room: "mail-work/smtp" },
    { sign: "+", art: ["place", "remove"], types: ["mail:Mailbox", "dms:Channel", "mail:Deposit"], room: "mail-work/imap-proposal" },
    { sign: "+", art: ["place", "remove"], types: ["*"], room: "mail-work/tnef" },
    { sign: "+", art: ["place", "remove"], types: ["mail:ArchiveTask"], room: "mail-work/archive" },
    // the work on an uncut mail: attached at its import, detached with the drone's last report
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:CutRecord"], room: "mail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:CutRecord"], room: "mail-private" },
    // the re-checks of mails stored from a stripped copy (import, prepareStock, the drone's
    // reports; deleted with their mail, releaseReferences); one of a connection's mail lies in the
    // mailbox's room as well, wherever that lies
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Recheck"], room: "mail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Recheck"], room: "mail-private" },
    // the campaigns of mailings, in the rooms of their mailboxes (sendRendered, pauseCampaign,
    // resumeCampaign, cancelCampaign, deleteCampaign)
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Campaign"], room: "mail" },
    { sign: "+", art: ["read", "create", "write", "delete"], types: ["mail:Campaign"], room: "mail-private" },
    // the key the stock runs seal their cursors with, made by setup (or the first sealed cursor);
    // it also keeps where the schedule freezeReady goes on (freezeAfter)
    { sign: "+", art: ["read", "create", "write"], types: ["mail:CursorKey"], room: "mail" },
    // a restarted cut (failCut) deletes the attachments and nested mails the drone's
    // earlier groups stored; they are never frozen yet, and the module deletes nothing else
    { sign: "+", art: ["delete"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail" },
    { sign: "+", art: ["delete"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail-private" },
    // the rooms of connections' mailboxes lie below the connections' rooms, outside the module's
    // rooms: a mailbox is placed there (and leaves an earlier one when taken over), and its mails
    // follow it. Kernels before 0.13.0-beta.3 checked place and remove on every type of the object
    // (from beta.3 one original type suffices), and a mailbox is also a `dms:Channel` (its
    // required host), so `dms:Channel` stands beside `mail:Mailbox` here:
    // a profile can name no room of a module the module does not require (the connection's
    // module), so the root room is the narrowest scope. The module places, removes and moves only
    // objects that carry `mail:Mailbox` (`only_mailbox`), never a channel of `dms` alone; the
    // channel's own room (`channelRoom`) only `dms:adoptChannel` changes. A mail that follows its
    // mailbox carries its parts along: every part type of a mail is named, its failure types too.
    // The list names this module's types and `dms:Channel` only, no part types of other modules
    // (no `*` at the root room): a mail carrying such a part is refused when it would follow its
    // mailbox, rather than the carrier holding a right on every type everywhere. When the mails
    // follow their mailbox out of a room it lay in before (`linkMailboxRoom`, `prepareStock`), the
    // own placements of their followers there end too: attachments (with their TNEF order), archive
    // PDFs and deposits, with their failure types; the objects that point to a mail without being
    // its parts (sources, delivery events, re-checks with their failure type, archive PDFs by
    // `source`) are placed in the mailbox's room and leave the old one (the place of a re-check in
    // a connection's mailbox room needs the same rule); the module asks first that an object
    // carries only types of this list before it moves it outside `mail`
    { sign: "+", art: ["place", "remove"], types: ["mail:Mailbox", "dms:Channel", "mail:Mail", "mail:SendOrder", "mail:SendLog", "mail:Imported", "mail:ArchiveOrder", "mail:RecheckOrder", "mail:CutRecord", "mail:SendOrderFailure", "mail:ArchiveOrderFailure", "mail:RecheckOrderFailure", "mail:CutRecordFailure", "mail:MailAttachment", "mail:TnefOrder", "mail:TnefOrderFailure", "mail:ArchivePdf", "mail:ArchivePdfFailure", "mail:Deposit", "mail:Source", "mail:DeliveryEvent", "mail:Recheck", "mail:RecheckFailure"], room: "root" } ] },
  /**
   * Only for the carrier `owner`: seats a person on the seat `owner` of the room of their own
   * mailbox (`createOwnMailbox`, an operation only a person starts), a membership in the seat's
   * group. Own mailboxes lie in rooms below `mail-private`, so it holds there `grant` on
   * memberships and the rights of `seatOwner`, since nobody hands on more than they hold; `system`
   * holds no `grant`. Beyond that it reads accounts and groups (`base:Carrier`, which carries no
   * attributes) at the root room: the kernel seats no holder the seating identity cannot read
   * (`object.not_found` on the holder), and a person's account may lie in any room. No narrower
   * room covers every account, and the seat's holder is always the calling person.
   */
  { name: "ownerGrant",
    selfService: "only the carrier owner holds this profile; createOwnMailbox seats the caller on the seat owner of the caller's own mailbox", rights: [
    { sign: "+", art: ["grant"], types: ["base:GroupMembership"], room: "mail-private" },
    // the caller, seated on `owner`, must be readable to the carrier (see above)
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox", "mail:Mail", "mail:MailAttachment", "dms:Document", "mail:Deposit", "mail:ArchivePdf", "mail:Source", "mail:CutRecord", "mail:Recheck", "mail:Campaign", "mail:SendOrder", "mail:SendLog", "mail:SendOrderFailure", "mail:Imported", "mail:TnefOrder", "mail:ArchiveOrder", "mail:RecheckOrder", "mail:DeliveryEvent", "mail:TnefOrderFailure", "mail:ArchiveOrderFailure", "mail:RecheckOrderFailure", "mail:CutRecordFailure", "mail:ArchivePdfFailure", "mail:RecheckFailure", "dms:Image"], room: "mail-private" },
    { sign: "+", art: ["create"], types: ["mail:Mail", "mail:MailAttachment", "dms:Document"], room: "mail-private" } ] },
];

export const carriers: CarrierDef[] = [ { name: "system", profiles: ["keeper"] }, { name: "owner", profiles: ["ownerGrant"] } ];

/**
 * The room of every mailbox is of the kind `mailbox` (`mail:mailbox`): created with it by
 * `createMailbox`, `createOwnMailbox`, `createConnectionMailbox` and `prepareStock`, given to the
 * rooms of earlier versions by the lifecycle hook `setup`. Such a room is a folder as well, which
 * shows only mails. Its seats name roles: `informed` (reads the mailbox, profile `seatReader`),
 * `handler` (works with its mails and drafts, `seatDrafter`) and `responsible` (also sends,
 * `seatSender`), seated by whoever may grant memberships at the room and holds the seat's rights
 * there (the tenant administrator, `createMailbox {readers}` in the caller's name, or the phase
 * `seats` of `prepareStock` for the assignments of earlier versions), and `owner`, one person,
 * seated by `createOwnMailbox` for an own mailbox. `readers` of the mailbox is derived from all
 * four.
 */
export const roomKinds: RoomKindDef[] = [
  { name: "mailbox", title: { de: "Postfach", en: "Mailbox" },
    serves: { type: "mail:Mailbox", via: "room" },
    folder: { types: ["mail:Mail"] },
    seats: [
      { name: "informed", title: { de: "Informierte", en: "Informed" }, profiles: ["seatReader"], fill: "grant" },
      { name: "handler", title: { de: "Bearbeiter", en: "Handlers" }, profiles: ["seatDrafter"], fill: "grant" },
      { name: "responsible", title: { de: "Verantwortliche", en: "Responsible" }, profiles: ["seatSender"], fill: "grant" },
      { name: "owner", title: { de: "Inhaber", en: "Owner" }, profiles: ["seatOwner"], single: true, fill: "grant" } ] },
];

/**
 * The work list of the sending drone, on the orders to send (`mail:SendOrder`, a processing type:
 * a lock by these filters leaves out orders whose failure hangs or that wait for their next
 * attempt, and an expired lock counts as an attempt). `needsSend`: orders that are neither failed
 * (`mail:SendOrderFailure`, its `failedAt`) nor unclear (`unclearAt`); it serves events.
 * `readyToSend`: the send window, the first ten of them per mailbox (`lane`), single mails before
 * the mails of a campaign (`bulk`), each by `since`, without those of a paused or cancelled
 * campaign; the drone takes mails by lock from it (it follows the events of `needsSend` and polls
 * this one). The kernel takes one number for every mailbox: `sendWindow` of a mailbox narrows only
 * the queue of earlier versions. `sendUnclear`: orders whose last attempt was unclear, waiting for
 * a person (`resolveUnclear`); `sendFailing`: orders whose failure hangs (the failure list).
 * On mails: `sendFailed` the mails whose last order failed (final, or a failure discarded) and
 * that carry no new one; `sent` the mails sent (send log, or `sendStatus` of earlier versions).
 */
export const filters: Record<string, FilterDef> = {
  needsSend: { type: "mail:SendOrder", where: "failedAt.empty() and unclearAt.empty()" },
  readyToSend: { type: "mail:SendOrder", where: "@needsSend and not(campaignRef.paused = true) and not(campaignRef.cancelled = true)", first: { n: 10, per: "lane", order: ["bulk", "since"] } },
  sendUnclear: { type: "mail:SendOrder", where: "unclearAt.exists()" },
  sendFailing: { type: "mail:SendOrder", where: "failedAt.exists()" },
  /** Every placed order: its mail lies in the work room `mail-work/smtp` while it carries one, where the sending drone may lock and read it. */
  sendWork: { type: "mail:SendOrder", where: "lane.exists()" },
  sendFailed: { type: "mail:Mail", where: "outcome = 'failed' and lane.empty()" },
  sent: { type: "mail:Mail", where: "outcome = 'sent' or sendStatus = 'sent'" },
  /**
   * Where a mail came from: `imported` the received mails (`mail:Imported`, or frozen by an
   * earlier version without sending state and without a send log), `created` all others but the
   * sent ones (drafts, mails placed for sending or whose sending failed).
   */
  imported: { type: "mail:Mail", where: "importedAt.exists() or (_frozen = true and sendStatus.empty() and outcome.empty() and carrier.empty())" },
  created: { type: "mail:Mail", where: "not(@imported) and not(@sent)" },
  /** Bounced mails: a bounce in the send log of the open mail (`lastBounceAt`), or, after the freeze, a `mail:DeliveryEvent` of the kind `bounce` pointing to it. */
  bounced: { type: "mail:Mail", where: "lastBounceAt.exists() or deliveryEvents.kind = 'bounce'" },
  /**
   * The mails the schedule `freezeReady` (and `freezeStock`) freezes: top mails with their
   * original, not frozen, no type of the mail or of a part of it that holds it open (an order,
   * a failure, also of another module: `_freezable`), in any folder, and either received
   * (`mail:Imported`) or sent with a closed send log (the wait for bounces over, or every envelope
   * recipient bounced; a mail sent by an earlier version that is still open, with or without a
   * send log, counts as closed). Without events (`_freezable`).
   */
  readyToFreeze: { type: "mail:Mail", where: "_freezable = true and _frozen = false and carrier.empty() and _content.exists() and (importedAt.exists() or (outcome = 'sent' and (bounceUntil.empty() or bounceUntil <= now() or bouncedAll = true)) or (sendStatus = 'sent' and outcome.empty()))" },
  /**
   * The candidates `freezeReady` and `freezeStock` page through: `readyToFreeze` without
   * `_freezable` and without its conditions over the attached types `mail:Imported` and
   * `mail:SendLog` (`importedAt`, `outcome`, `bounceUntil`, `bouncedAll`). The kernel tests an
   * attribute of an attached type with a subquery per mail and `_freezable` with a recursive
   * query over the parts per mail; on a tenant with a hundred thousand mails either takes
   * minutes. The module checks the attributes and the work types and failures on the mail itself
   * per candidate from the page it reads, and passes over a mail whose freeze the kernel refuses
   * because something else holds it open, a part or a type of another module (or a failure the
   * module cannot read) (`object.no_freeze`), so it freezes the mails of `readyToFreeze`.
   */
  freezeCandidate: { type: "mail:Mail", where: "_frozen = false and carrier.empty() and _content.exists()" },
  /**
   * For `upgradeStock` and `convertStock`: `tnefStock` the open mails earlier versions let wait for
   * the TNEF worker (`waitsFor`). For `upgradeStock` only: `importedStock` open received mails of
   * earlier versions (no sending state, no send log, no campaign) without `mail:Imported`; open
   * mails carrying a `mail:CutRecord` count too. Mails of this version never match: an import
   * attaches `mail:Imported`, a draft has `sendStatus` `draft`.
   */
  tnefStock: { type: "mail:Mail", where: "waitsFor = 'tnef' and _frozen = false" },
  importedStock: { type: "mail:Mail", where: "carrier.empty() and _frozen = false and sendStatus.empty() and outcome.empty() and importedAt.empty() and _content.exists() and campaign.empty()" },
  /** The candidates `upgradeStock` pages through for `importedStock`: the same without `outcome`
   * and `importedAt`, which the module checks per candidate (as for `freezeCandidate`). */
  importedCandidate: { type: "mail:Mail", where: "carrier.empty() and _frozen = false and sendStatus.empty() and _content.exists() and campaign.empty()" },
  /**
   * The queue of earlier versions, until `upgradeStock` turned it into orders: `queuedStock` the
   * mails queued in the send window of their mailbox (`inWindow`; mails queued before the window
   * have none and count as in it); with `reportable` (also mails cancelled in the window) it puts
   * mails into the work room `mail-work/smtp`, where a sending drone of earlier versions reports
   * on them (`sent`); `readyToSendStock` those of them a drone of earlier versions may take.
   */
  queuedStock: { type: "mail:Mail", where: "sendStatus = 'queued' and (inWindow.empty() or inWindow = true)" },
  /** What the drone may report on: mails in `queuedStock`, and mails of the window cancelled while it may have held them (`cancelCampaign`). */
  reportable: { type: "mail:Mail", where: "@queuedStock or (sendStatus = 'cancelled' and (inWindow.empty() or inWindow = true))" },
  readyToSendStock: { type: "mail:Mail", where: "@queuedStock and (retryAfter.empty() or retryAfter <= now()) and not(campaignRef.paused = true) and not(campaignRef.cancelled = true)" },
  /**
   * The work list of the archiving worker: open mails carrying `mail:ArchiveOrder` (a processing
   * type: a lock by `readyToArchive` leaves out orders whose failure hangs or that wait for their
   * next attempt). `needsArchivePdf` (events) leaves out orders whose failure hangs. Mails frozen
   * before their PDF was made: their open archive PDFs (`needsArchiveStock`, locked at the PDF),
   * without a failure, open or discarded.
   */
  needsArchivePdf: { type: "mail:ArchiveOrder", where: "since.exists() and failedAt.empty()" },
  readyToArchive: { type: "mail:ArchiveOrder", where: "since.exists()" },
  needsArchiveStock: { type: "mail:ArchivePdf", where: "state = 'open' and failedAt.empty()" },
  /** TNEF attachments of received mails to unpack (`mail:TnefOrder`), as for archiving. */
  needsTnef: { type: "mail:TnefOrder", where: "since.exists() and failedAt.empty()" },
  readyToTnef: { type: "mail:TnefOrder", where: "since.exists()" },
  /**
   * Uncut mails waiting for the cutting drone, by their `mail:CutRecord` (a processing type):
   * `needsCut` those without a failure, `readyToCut` (taken by lock) those the kernel offers,
   * `waitingForCut` all of them (the operator's list). A record of earlier versions marked
   * `cutStatus` `failed` waits for `retryCut`.
   */
  needsCut: { type: "mail:CutRecord", where: "cutStatus.empty() and failedAt.empty()" },
  readyToCut: { type: "mail:CutRecord", where: "cutStatus.empty()" },
  waitingForCut: { type: "mail:CutRecord", where: "cutRound.exists()" },
  /**
   * Re-checks of mails stored from a stripped copy, for the cutting drone: open mails by their
   * `mail:RecheckOrder` (`needsRecheck`, `readyToRecheck`), frozen ones by their `mail:Recheck`
   * with status `open` and no failure (`needsRecheckStock`, locked at the re-check);
   * `recheckDiffers` those whose original gave something else (each has a `replacement`).
   */
  needsRecheck: { type: "mail:RecheckOrder", where: "since.exists() and failedAt.empty()" },
  readyToRecheck: { type: "mail:RecheckOrder", where: "since.exists()" },
  needsRecheckStock: { type: "mail:Recheck", where: "status = 'open' and failedAt.empty()" },
  recheckDiffers: { type: "mail:Recheck", where: "status = 'differs'" },
  /**
   * The work list of the depositing drone. `needsDeposit`: deposits queued by `deposit`; it serves
   * events and puts deposits into the work room of their way. `readyToDeposit`: those whose wait
   * after a `retry` is over (polled, taken by lock). The lists of a way (deposits of its way,
   * mailboxes without a drafts folder) belong to the way module.
   */
  needsDeposit: { type: "mail:Deposit", where: "depositStatus = 'queued'" },
  readyToDeposit: { type: "mail:Deposit", where: "@needsDeposit and (retryAfter.empty() or retryAfter <= now())" },
  /**
   * For the module's own paging (`setup`, `freezeStock`, `prepareStock`): a query from module code
   * may follow no reference unless its `where` is one named filter alone, so these conditions over
   * references are declared here. `withoutRoom`: mailboxes not yet linked to a room of their own.
   * `inMailbox`: mails linked to a mailbox (`freezeStock` takes `freezeCandidate`). `localFolder`: open received
   * mails without `folderUse` under a localized or prefixed name of the drafts or trash folder, which `prepareStock`
   * renames to `Drafts` or `Trash` (a mail whose importer named the folder's use keeps the real name); the filter has no case folding, so it names the spellings in
   * lower case, capitalized and upper case (prefix `INBOX`, `Inbox` or `inbox`, with `.` or `/`).
   */
  withoutRoom: { type: "mail:Mailbox", where: "room.empty()" },
  /** For the phase `seats` of `prepareStock`: mailboxes linked to a room. */
  withRoom: { type: "mail:Mailbox", where: "room.exists()" },
  /** For the lifecycle hook `setup`: mailboxes whose room was made before the room kind `mailbox`
   * and has no kind yet. */
  roomWithoutKind: { type: "mail:Mailbox", where: "room.exists() and room.kind.empty()" },
  /** For the phase `leftRooms` of `prepareStock`: rooms of the kind `mail:mailbox` no live mailbox
   * points to (the rooms of deleted mailboxes, which stay for now). */
  leftMailboxRoom: { type: "base:Room", where: "kind = 'mail:mailbox' and roomMailbox.empty()" },
  /**
   * Mailboxes not yet channels of `dms` (no `dms:Channel`, so no `kind`, an attribute of the
   * required host type), and mailboxes of mailbox connections adopted by earlier versions with two
   * ingest rooms (the connection's room and `mail-private`; now only `mail-private`), and channels
   * whose move to another room is not through yet (`formerRooms`, dms 0.7.0-alpha.6 and later):
   * `withoutChannel` for the phase `channel` of `prepareStock`, `channelToAdopt` (those without a
   * channel, with a room) for the answer of the lifecycle hook `setup`.
   */
  withoutChannel: { type: "mail:Mailbox", where: "kind.empty() or (connection.exists() and ingestRooms.count() > 1) or formerRooms.exists()" },
  channelToAdopt: { type: "mail:Mailbox", where: "kind.empty() and room.exists()" },
  roomToGive: { type: "mail:Mailbox", where: "room.empty() and connection.empty()" },
  inMailbox: { type: "mail:Mail", where: "mailbox.exists()" },
  /** For the phase `movedMailboxes` of `prepareStock`: mailboxes linked to another room whose mails are not through yet. */
  mailsMoving: { type: "mail:Mailbox", where: "movedFrom.exists()" },
  localFolder: { type: "mail:Mail", where: "_frozen = false and sendStatus.empty() and folderUse.empty() and folder in ('entwürfe', 'Entwürfe', 'ENTWÜRFE', 'papierkorb', 'Papierkorb', 'PAPIERKORB', 'INBOX.entwürfe', 'INBOX.Entwürfe', 'INBOX.ENTWÜRFE', 'INBOX.papierkorb', 'INBOX.Papierkorb', 'INBOX.PAPIERKORB', 'INBOX.drafts', 'INBOX.Drafts', 'INBOX.DRAFTS', 'INBOX.trash', 'INBOX.Trash', 'INBOX.TRASH', 'INBOX/entwürfe', 'INBOX/Entwürfe', 'INBOX/ENTWÜRFE', 'INBOX/papierkorb', 'INBOX/Papierkorb', 'INBOX/PAPIERKORB', 'INBOX/drafts', 'INBOX/Drafts', 'INBOX/DRAFTS', 'INBOX/trash', 'INBOX/Trash', 'INBOX/TRASH', 'Inbox.entwürfe', 'Inbox.Entwürfe', 'Inbox.ENTWÜRFE', 'Inbox.papierkorb', 'Inbox.Papierkorb', 'Inbox.PAPIERKORB', 'Inbox.drafts', 'Inbox.Drafts', 'Inbox.DRAFTS', 'Inbox.trash', 'Inbox.Trash', 'Inbox.TRASH', 'Inbox/entwürfe', 'Inbox/Entwürfe', 'Inbox/ENTWÜRFE', 'Inbox/papierkorb', 'Inbox/Papierkorb', 'Inbox/PAPIERKORB', 'Inbox/drafts', 'Inbox/Drafts', 'Inbox/DRAFTS', 'Inbox/trash', 'Inbox/Trash', 'Inbox/TRASH', 'inbox.entwürfe', 'inbox.Entwürfe', 'inbox.ENTWÜRFE', 'inbox.papierkorb', 'inbox.Papierkorb', 'inbox.PAPIERKORB', 'inbox.drafts', 'inbox.Drafts', 'inbox.DRAFTS', 'inbox.trash', 'inbox.Trash', 'inbox.TRASH', 'inbox/entwürfe', 'inbox/Entwürfe', 'inbox/ENTWÜRFE', 'inbox/papierkorb', 'inbox/Papierkorb', 'inbox/PAPIERKORB', 'inbox/drafts', 'inbox/Drafts', 'inbox/DRAFTS', 'inbox/trash', 'inbox/Trash', 'inbox/TRASH')" },
  /**
   * For the phase `recheck` of `prepareStock`: the mails earlier versions may have stored from a
   * stripped copy. Nothing on a mail says so; an importer used a stripped copy only for an
   * original larger than module code reads (16 MiB), so these are the top mails with an original
   * over 16 MiB that are cut (no `mail:CutRecord`), not sent and no replacement of another. Mails
   * of that size the cutting drone cut count as well; their re-check matches. Whether a mail has
   * its re-check already is looked at per mail (the end `recheck` is the re-check's).
   */
  recheckStock: { type: "mail:Mail", where: "carrier.empty() and _content.size > 16777216 and cutRound.empty() and sendStatus.empty() and replaces.empty()" },
  /** `recheckStock` without `cutRound` (an attribute of the attached `mail:CutRecord`). The phase
   * `recheck` paged through it until 0.23; from 0.24.0 it scans `recheckScan` instead, because the
   * size lies on no index and a page of this filter on a large stock runs out of time. */
  recheckCandidate: { type: "mail:Mail", where: "carrier.empty() and _content.size > 16777216 and sendStatus.empty() and replaces.empty()" },
  /** The scan of the phase `recheck` of `prepareStock` (from 0.24.0): every top mail, in pages the
   * module judges by the size of the original (`_content.size` lies on no index, so a query for
   * the rare candidates of a large stock reads the whole table before it fills a page). */
  recheckScan: { type: "mail:Mail", where: "carrier.empty()" },
  /** Mailboxes the depositing drone may deposit drafts in (DavMail, or IMAP with the password only
   * when `depositWithPassword` is set; never `imap-oauth`): they lie in the work room
   * `mail-work/imap-proposal` as well, where the drone reports their drafts folder. */
  reachedOverImap: { type: "mail:Mailbox", where: "access = 'davmail' or (depositWithPassword = true and (access.empty() or access = 'imap-password'))" },
  /** The mailboxes a fetching drone that reads this filter fetches: not held back with
   * `fetch: false` (missing counts as fetching), not of a mailbox connection and no person's own
   * mailbox (`access` `client`, brought in by a client on the person's computer); for those two
   * the switch has no effect. */
  fetching: { type: "mail:Mailbox", where: "not(fetch = false) and connection.empty() and not(access = 'client')" },
  /** For the phase `deniedMailboxes` of `prepareStock`: mailboxes (not of a connection) the
   * depositing drone may not deposit in (`imap-oauth`, or an IMAP password without
   * `depositWithPassword`), which earlier versions placed in its work room. */
  notDepositable: { type: "mail:Mailbox", where: "connection.empty() and (access = 'imap-oauth' or ((access.empty() or access = 'imap-password') and (depositWithPassword.empty() or depositWithPassword = false)))" },
  /** For the phase `letterheads` of `prepareStock`: the letterheads of earlier versions (one
   * brought over, `convertedTo`, is looked at again until its series is published). */
  stockLetterhead: { type: "mail:Letterhead", where: "name.exists()" },
  /** For the phase `letterheadDrafts` of `prepareStock`: mails that still point to a letterhead of
   * an earlier version. */
  onOldLetterhead: { type: "mail:Mail", where: "not(letterhead.empty())" },
};

/**
 * The pages of the module (templates in `ui/mail.html`, built by the browser code in `ui/`). They
 * only call the module's operations and the kernel's routes; the server checks every call. The
 * work page Mail is for whoever reads a mailbox or may make an own one: a profile that reads
 * mails (`reader` and those that include it, `seatReader` of a seat of a mailbox room and those
 * that include it) or `mailboxUser` (who gets the way to "My mailbox" while it reads none). The
 * administration pages are for whoever may write mailboxes (`mailboxAdmin`; the tenant
 * administrator too); "My mailbox" for whoever may make an own mailbox (`mailboxUser`).
 */
export const pages: PageDef[] = [
  /** The mailboxes, their mails, reading one, and writing: new, reply, forward, edit, send. */
  { name: "main", level: "work", title: "Mail", titleKey: "mail-page-main",
    requires: { profiles: ["reader", "seatReader", "mailboxUser"] }, icon: "mail.svg" },
  /** The mailboxes: list and search, a new one, the two switches, the room and its seats. */
  { name: "mailboxes", level: "moduleadmin", title: "Mailboxes", titleKey: "mail-page-mailboxes",
    requires: { may: { art: "write", type: "mail:Mailbox", room: "mail" } } },
  /** The stock runs `prepareStock`, `upgradeStock` and `freezeStock`, called until they are through. */
  { name: "stock", level: "moduleadmin", title: "Mail stock", titleKey: "mail-page-stock",
    requires: { may: { art: "write", type: "mail:Mailbox", room: "mail" } } },
  /** Letterheads of earlier versions and whether they were brought over to `tpl`. */
  { name: "letterheads", level: "moduleadmin", title: "Letterheads", titleKey: "mail-page-letterheads",
    requires: { may: { art: "write", type: "mail:Mailbox", room: "mail" } } },
  /** A person's own mailbox: whether there is one, and making it (`createOwnMailbox`). */
  { name: "my-mailbox", level: "self", title: "My mailbox", titleKey: "mail-page-my-mailbox",
    requires: { may: { art: "create", type: "mail:OwnMailbox", room: "mail" } } },
];

/**
 * Code in `ops/` (WebAssembly component), in the caller's identity; an operation that impersonates
 * `system` checks the caller's rights itself and then writes as that carrier:
 * - `import {mailbox | room, upload | base64, filename?, receivedAt?, folder?, folderUse?, direction?, flags?, messageId?, origin?}`
 *   stores an RFC 822 original (an `upload` of any size the kernel takes; `base64`, at most
 *   16 MiB, only for code in a module and for tests) as a mail with header data, texts,
 *   attachments and nested mails in one order; a mail already in the same room is refused (`mail.duplicate`, naming only the id), one in another
 *   room is linked as `duplicateOf`; a delivery status notification into a mailbox records its
 *   bounces at the mail the module sent from it (answer `dsn`); into a mailbox that is a channel of `dms` the caller must be
 *   allowed to deliver into it (`dms:mayIngest` in the caller's identity: create mails and
 *   attachments in every room of its `ingestRooms`; no read right needed), into one not adopted yet
 *   it must read it and be allowed to create mails and attachments at it (`importer` or `fetcher`);
 *   refused, a caller who reads the mailbox gets `mail.not_importer`, any other `mail.not_a_mailbox`
 *   as for an unknown id; rights come before the state: a `paused` channel answers
 *   `dms.channel_paused`, a `retired` one `dms.channel_retired` (409, the ids of the `import` of
 *   `dms`); then the mail
 *   is written, and duplicates are searched, as carrier `system` in the room of the mailbox; two
 *   imports of the same mail at the same time are not caught; `stripped?` and `parts?` (a mail
 *   over 16 MiB cut by the importer) are still taken from earlier importers, as a transition only;
 *   `origin?` (free text of 1 to 200 printable characters, else `mail.bad_origin`: the importer's
 *   name and version, or `import`, `imap`, `client` of earlier versions; `import` when missing) is
 *   recorded in `mail:Imported` with the mailbox account and the folder, and nothing depends on
 *   it; `folderUse?` (the folder's special-use marker, one of `inbox`, `sent`, `drafts`, `trash`,
 *   `junk`, `archives`, `all`, `templates`, `outbox`, else `mail.bad_folder_use`) is kept at the
 *   mail; `direction?` (`in` or `out`, else `mail.bad_direction`; given only when the importer
 *   knows it for certain) becomes `direction` by `importer`, else the module guesses it
 *   (`directionBy` `heuristic`: `folderUse`, then the folder's name, then the sender against the
 *   mailbox's addresses); `archive?` (`false`: no archive PDF) is kept at the mail;
 *   `archivePdf?: {ticket, sha256}` brings an archive PDF made elsewhere, stored beside the mail
 *   and frozen in the same order (then no archive order); the mail stays open and gets its orders
 *   (`mail:TnefOrder` at TNEF attachments, `mail:RecheckOrder` for a stripped copy, else
 *   `mail:ArchiveOrder`), and the schedule `freezeReady` freezes it when they are done; a room in
 *   which the carrier may not freeze is refused (`mail.cannot_freeze`), in every folder (mails in
 *   `Trash` and `Drafts` freeze like all others);
 * - `createMailbox {name, server, account, credentialRef?, description?, readers?, parent?, smtpServer?,
 *   smtpSecurity?, smtpAccount?, smtpCredentialRef?, sendFrom?, appendSent?, depositWithPassword?, fetch?,
 *   sendRate?, sendWindow?}` creates,
 *   for a caller who may create a mailbox with its channel part in `parent`
 *   (`create@mail:Mailbox+dms:Channel`, `rights.denied` otherwise), as carrier
 *   `system`, the mailbox with its channel part (`dms:Channel`: the same `name`, `kind`
 *   `mailbox`, `active`) and its room below `parent` or the module room `mail` (room kind
 *   `mail:mailbox`, created with `base:Folder`), and
 *   points the mailbox to that room; then `dms:adoptChannel` (as the carrier) links the channel's
 *   room and its ingest lists (mails and attachments, in the mailbox's room); a `parent` outside `mail` is refused (`mail.bad_parent`);
 *   then each of `readers` (groups and the accounts of persons and drones; no seat group, no other agent account, which may be an agent a person invited, no deactivated account) is seated on the seat `informed` of the
 *   room in an order of the caller, when the caller may grant memberships at the room and read
 *   mails there (`seated`); the others come back in `readers.notSeated` with the seat, the room
 *   and a hint, and are stored nowhere (the kernel still checks the limits of granting on
 *   `seatReader` and may refuse the call, `grant.beyond_own`);
 * - `linkMailboxRoom {id}` points a mailbox created before 0.7 to the room `createMailbox` made
 *   with it (as carrier `system` after checking that the caller may write the mailbox, ending an
 *   earlier link; the room is checked as `system`: made with the mailbox (or by the carrier after
 *   it), no other mailbox in it or
 *   linked to it); `prepareStock` does the same for every mailbox without a room; the mailbox's
 *   channel is adopted again for the room unless its lists fit already; the rooms the channel lay
 *   in go into `movedFrom`; then the mails still in a room the mailbox lay in before follow it (placed in its room and removed from the old one with
 *   their followers' own placements, then `dms:alignRooms {id, from, room}` for each mail,
 *   attachment and nested mail, `next` followed unchanged), within a time budget: `more` with a
 *   sealed `next` to call again with (`linkMailboxRoom {id, next}`);
 * - `checkMailboxRoom` (hook, on the end state of every order that creates a mailbox, or links
 *   one at `room` or unlinks it there): as carrier `system`, the mailbox must lie in the room it
 *   points to and that room must pass the checks of `linkMailboxRoom`, otherwise the order is refused
 *   (`mail.no_room_of_its_own`, `mail.room_shared`; a room not of the kind `mail:mailbox`: `mail.room_kind`), however the link was made; a mailbox outside
 *   the room tree (where `system` cannot read it) may not be linked at all, nor may a mailbox be
 *   linked to a room whose room object `system` cannot read; a link at `room` beside a room the
 *   mailbox already points to is refused at once, for anyone but the module; attaching
 *   `mail:Mailbox` to an existing object is refused (`mail.no_attach`); before a mailbox is
 *   created or updated, a `sendRate` below 1 or not a whole number is refused (`mail.bad_send_rate`), a
 *   `bounceWait` outside 1 to 365 days (`mail.bad_bounce_wait`), and a
 *   `sendFrom` that is not an address (`mail.bad_params`);
 * - `reply {id}` returns a reply draft (recipients, subject, In-Reply-To, References, start of the
 *   body, RFC 822 text from the sender address of the mail's mailbox, warnings); it writes nothing;
 *   it reads the mail also as carrier `system`, only to refuse a mail that is still being cut (a
 *   caller may not read its cut record);
 * - `compose {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, inReplyTo?, references?, attachments?}`
 *   builds a finished message as `send` does and stores nothing: `{eml, rcpt, from, messageId,
 *   contentHash}`; attachments are `{document}` (an object with content the caller may read) or
 *   upload handles; for modules that send their own letters through the drone;
 * - `compose {mailbox, original: {ticket, sha256}, to?, cc?, bcc?, campaign?, key?, archive?, sentCopy?}` builds nothing:
 *   it stores the finished message unchanged as a mail of the mailbox (only a missing `Date` is
 *   added; `contentHash` from the stored bytes), read as `import` reads it, written as carrier
 *   `system` after checking that the caller may create mails in the mailbox's room; `From` must be
 *   the mailbox's address (its first address) and `To`/`Cc` the addresses of `to`/`cc` (without
 *   case), a `Bcc` header and headers of sender, recipients, date or id that occur twice are refused
 *   (`mail.header_mismatch`, 409); a `Message-ID` is required, a same one in the room is
 *   `mail.duplicate`; with `campaign` the mailing names the caller as dispatcher and points to the mailbox (its approval is the mailing module's to check); no folder until it is sent;
 *   it places nothing for sending (the caller attaches `mail:SendOrder` or calls `send`);
 * - `draft {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, answering?, attachments?}` stores a draft
 *   (`sendStatus` `draft`, folder `Drafts`) in the room of the mailbox, its text as `md`, attachments
 *   from upload handles `[{upload, filename?, mediaType}]`; it needs the rights of `importer`;
 *   `compose` and `draft` read the room of the mailbox as carrier `system` (the kernel hides a room
 *   from a caller without an assignment in it), everything else in the caller's identity;
 * - `forward {id, to?, cc?, bcc?, mailbox?, subjectPrefix?, additionalText?, asAttachment?}` makes a
 *   draft forwarding a mail: new text, the original quoted below its header, its attachments named
 *   in `forwarded` (the same objects), images of the original quoted as their alternative text;
 *   with `asAttachment` the original itself goes along as the file `<subject>.eml`; it reads the
 *   mail and the mailbox's room as carrier `system` as `reply` and `draft` do, and needs the
 *   rights `draft` needs; `checkForwarded` (hook) lets the writer
 *   of `forwarded` name only objects with a file that it reads;
 * - `send {id}` builds the final RFC 822 message of a draft (or of a mail whose sending failed),
 *   stores it as the content with its key, texts and a new Message-ID and queues it (`queued`,
 *   folder `Sent`, `recipients` fixed as the envelope, earlier sending state cleared); Bcc stays
 *   out of the message; a draft's letterhead (`letterheadSeries`, a template series of `tpl`)
 *   frames the message in its edition in force, which is linked as `letterheadEdition`, and its
 *   name is kept in `letterheadName` (the reference to the series goes when the drone reports the
 *   mail sent; a mail built again keeps the edition it was built in while it points to that
 *   series); a letterhead of an earlier version (`letterhead`) still frames as before; a failed mail of
 *   `sendRendered` is queued again unchanged; it returns the builder's `warnings`; the caller must
 *   be allowed to write the mail (`mail.not_a_mail` otherwise; rights of `drafter`) and to send
 *   from its mailbox (`create@mail:SendRight` at its room, profile `sender`; `mail.not_sender`
 *   otherwise), the module then writes as carrier `system`; `send`, `sendRendered` and `sendJob` refuse a mailbox whose
 *   channel is `retired` (`mail.mailbox_retired`, 409); a `paused` one still sends;
 * - every message is built in one place: the `md` text as Markdown becomes a text and an HTML part
 *   (`multipart/alternative`); without a letterhead images stay links, with one they are embedded
 *   from its files (the assets of the edition) and a remote image is `mail.remote_image`; any other
 *   refusal of the builder is `mail.compose_failed`; a frame that cannot be used is
 *   `mail.bad_letterhead`; `checkLetterheadSeries` (hook) lets a draft point only to a letterhead series
 *   (kind `letterhead`, or kind `other` marked `mail:LetterheadSeries`) with an edition in force, not retired, that the writer reads
 *   (`mail.bad_letterhead`; one the writer cannot read is only "cannot be read"), and lets only
 *   the module link `letterheadEdition` (`mail.module_only`); `checkLetterhead` (hook) still
 *   checks letterheads of earlier versions and lets only the module write `convertedTo`;
 * - `sendRendered {mailbox, replyTo?, fromName?, headers?, campaign?, attachments?, items}` (deprecated:
 *   replaced by `compose` with `original`) queues
 *   up to 50 mails rendered elsewhere (`items: [{key?, to, cc?, bcc?, subject, parts: {text, html?,
 *   images?}}]`) in the room of the mailbox, one result per item (`{id}`, `{id, existing}` for a
 *   key queued before, or `{error}` for an item that cannot be built); the caller must be allowed
 *   to create mails in the mailbox's room, the mails are written as carrier `system` in one order
 *   (a refusal of the kernel fails the call); with `campaign` the mailing (read in the caller's
 *   identity) must be approved (when it has a `status`) with the caller as its dispatcher and point to the mailbox of the call
 *   (`mail.campaign_not_released`); without `campaign` the caller must also hold
 *   `create@mail:SendRight` at the mailbox's room (profile `sender`, `mail.not_sender`);
 * - `checkMail` (hook): `archive`, `sentCopy`, `campaign`, `campaignKey`, `campaignSlot`, `prerendered`, `inWindow` and
 *   `queueMailbox`, `queuedAt` and `retryAfter` of a mail are written only by the module
 *   (`mail.module_only`; a value written back unchanged passes), so is a `sendStatus` that sets or
 *   ends `cancelled` or `queued`; only a draft gets a letterhead (`mail.not_a_draft`); a mail placed
 *   for sending or waiting for a drone is fixed as a whole; a received or sent mail until it is
 *   frozen, and a mail of a campaign or a finished message stored unchanged (it has its original) from
 *   compose on, keep their header data, content, message
 *   texts, attachments, nested mails, links and `archive` (only the module writes them), while
 *   folder, flags and attachable types stay free; the mailing module's carrier (marker
 *   `create@mail:CampaignWrite` at the mail) still writes an unsent campaign mail, and such a mail
 *   may be deleted; received and sent mails are deleted only by the module;
 * - `cancelCampaign {mailbox, campaign, limit?}`: the queued mails of a campaign from the mailbox
 *   become `cancelled`, `limit` writes per call (1 to 50, default 50, plus the campaign's mark in
 *   the first call; fewer when half of the call's time is spent) (`{cancelled, more}`: call again while `more`); the caller must be
 *   allowed to create mails at the mailbox's room and be the mailing's dispatcher, or the mailing
 *   (read in the caller's identity, else as carrier `system`) must be `cancelled` and the caller
 *   hold `create@mail:SendRight` at that room (profile `sender`, `mail.not_sender`); the mailing
 *   module's carrier (`create@mail:CampaignWrite` at that room) needs neither, and may also call
 *   `deleteCampaign`;
 * - `pauseCampaign {mailbox, campaign}` and `resumeCampaign {mailbox, campaign}` set or end
 *   `paused` of the campaign (`mail:Campaign`) of the mailing from the mailbox, and change nothing
 *   else (`resumeCampaign` then fills the send window); the caller must be allowed to create mails
 *   at the mailbox's room and be the mailing's dispatcher or hold `create@mail:SendRight` there
 *   (`mail.not_campaign_dispatcher`); `pauseCampaign` creates the campaign when there is none, when a mail of
 *   the mailing was queued from the mailbox or for the dispatcher at the mailbox the mailing points
 *   to (else `mail.campaign_not_released`; a campaign created by another order at the same moment
 *   is `mail.campaign_busy`, retry);
 * - `deleteCampaign {mailbox, campaign, limit?}` first releases the cancelled mails of the campaign
 *   still counted in the send window (`inWindow: false`, `limit` per call, 1 to 50, default 50,
 *   `{deleted: false, released, more}` while more are left), then deletes the campaign once no open (neither frozen nor cancelled) mail
 *   of it is left, else `mail.campaign_in_use` with the number of open mails (`open`, `sent`, `failed`,
 *   `until`); rights as for `pauseCampaign`; with `probe: true` it only looks and answers
 *   `{probe: true, allowed: true, ..., deletable}`, while the refusals `mail.not_a_mailbox`,
 *   `mail.not_sender` and `mail.not_campaign_dispatcher` come back as data,
 *   `{probe: true, allowed: false, reason, mailing, mailbox, hint?}` (check `allowed` before
 *   `deletable`); other errors still fail the probe;
 * - `sendRendered` with `campaign` creates the campaign with the first mails and links each mail to
 *   it (`campaignRef`, ended when the mail freezes); it queues nothing into a cancelled campaign
 *   (`mail.campaign_cancelled`), and the mails of a paused one wait outside the window;
 *   `cancelCampaign` marks the campaign `cancelled`, after which senders of the mailbox may go on
 *   cancelling its mails as for a cancelled mailing;
 * - waiting mails of a campaign move into the send window only while its campaign is neither
 *   paused nor cancelled and its mailing is `approved` (or has no `status`);
 * - `endDeposits` (hook): after `access`, `depositWithPassword` or `connection` of a mailbox is
 *   written and the mailbox may no longer be deposited in, its queued deposits end (`failed`, or
 *   `unclear` while an append may have begun) in the order of the update (a dry run ends nothing),
 *   at most 20 within about 2 s; the phase `depositRights` of `prepareStock` ends the rest. A
 *   deposit the drone holds locked refuses the update (`lock.held`);
 * - `fillWindow` (hook): after `sendWindow` of a mailbox is written, the oldest waiting mails of the
 *   mailbox take the free places;
 * - `sendJob {id}` gives the sending drone a queued mail: `{eml, rcpt, mailbox, messageId, sendRate, copy?}`
 *   (the stored message as base64, the envelope recipients as `send` fixed them, the mails per
 *   minute of the mailbox (default 30), `copy` when the mailbox has `appendSent`);
 *   it reads only, the mail, its order and the room of its mailbox as carrier `system`; a mail of a paused campaign is `mail.campaign_paused` (the drone releases its
 *   lock and reports it `retry`: it leaves the window; `params.retryAfter` names when it may be
 *   offered again), of a cancelled one `mail.campaign_cancelled` (the drone drops it without a
 *   report; `cancelCampaign` takes it out);
 * - `sent {id, status, error?, smtpResponse?, at?}` records the drone's report (`sent` or `done`, `failed`, or
 *   `retry` to keep the mail queued) as carrier `system`, after checking that the mail lies in the
 *   work room `mail-work/smtp` (`mail.not_waiting` otherwise) and that the caller holds the marker
 *   `mail:Report` there (profile `mail-smtp:dispatcher`, `mail.not_dispatcher` otherwise),
 *   expecting the version it checked;
 *   `sent` and `failed` clear `retryAfter`, `sent` also an earlier `sendError` and `smtpResponse`;
 * - `archiveJob {id}` (an open mail with its archive order, an open archive PDF, or a frozen mail)
 *   gives the archiving worker its job: `{worker: "archive-pdf", task, archiveOrder? | archivePdf?,
 *   inputs: [{name: "eml", object, sha256}]}`; for a frozen mail without any archive PDF it first
 *   makes the open one (`state` `open`) as the carrier; the caller must hold `write` on the order
 *   or on archive PDFs at the mail (profile `archiver`, `mail.not_archiver`);
 * - `storeArchivePdf {id, status: "done", upload, mediaType?, filename?, tool?, toolVersion?, pdfA?,
 *   pages?, warnings?, metrics?, sha256?}` stores the worker's PDF as a new `mail:ArchivePdf` beside
 *   the open mail (`source`, frozen with its PDF) and detaches its archive order, or fills the open
 *   archive PDF of a frozen mail (`state` `done`, frozen), as carrier `system` expecting the version
 *   it checked; of `metrics` only `pages` is used, when `pages` is missing; with `sha256` (from the
 *   job) a PDF of another original is refused; the carrier assigns the worker's upload itself,
 *   which uses it up (kernel 0.12 or later, else `mail.kernel_too_old`); failed attempts the worker
 *   reports to the kernel (`fail` on the order or the open archive PDF);
 * - `attachArchivePdf {mail, ticket, sha256}` attaches an archive PDF made elsewhere to a stored
 *   mail, also a frozen one, for a caller who may import into its room (`mail.not_importer`);
 * - `freezeReady` (schedule, every 10 minutes, carrier only) freezes a page of 50 mails of
 *   `readyToFreeze`, each in an order of its own (letterhead and campaign links end first); it
 *   pages through `freezeCandidate` and checks the rest of `readyToFreeze` per mail, as
 *   `freezeStock` does;
 * - `freezeStock {limit?, after?, dryRun?, count?}` does the same in pages for a caller who may
 *   write the mailboxes of the mails, without needing to read the mails (`waiting` counts mails
 *   whose work still hangs; `count: true` counts per set of rooms the caller sees, the rights asked once per set of rooms and mailbox); like `prepareStock` and
 *   `upgradeStock` it hands out a cursor naming a mail the caller cannot read sealed (`s1.…`, with
 *   the tenant's `mail:CursorKey`), and its answers name no object the caller cannot read; all
 *   three refuse a parameter they do not know (`mail.bad_params` naming it), and `freezeStock` and
 *   `upgradeStock` answer at once with nothing done and `next` null in a tenant without any
 *   mailbox and without any mail (mails imported into a room without a mailbox are a stock as
 *   well), for a caller who may create mailboxes;
 * - `recordDeliveryEvent {mail, kind, recipient?, at?, source?, report?}` records a bounce or
 *   complaint of a sent mail: in its send log while it is open (a bounce of every envelope
 *   recipient closes the log), as `mail:DeliveryEvent` once it is frozen; for importers of its
 *   room and the mailing module's carrier;
 * - `onOrderDetached` (hook): when the kernel detaches an inbox order (an administrator discarded
 *   its failure), the mail is marked `incomplete` in `mail:Imported` and goes on to its archive
 *   order; a discarded archive order sets `archive` to `false`;
 * - `addSource {mail, origin, account?, path?, folder?, folderUse?, direction?}` records a further
 *   place of a stored mail (`mail:Source`), also at a frozen mail; a place is account and path
 *   (the origin does not count); `account` defaults to the mailbox's; at a mail not frozen it fills
 *   in a missing `folder` and `folderUse` and gives or guesses the direction (an importer's
 *   `direction` replaces a guessed one; one contradicting the kept value is recorded at the
 *   source, `directionConflict`, not refused);
 * - `tnefJob {id}` gives the TNEF unpacking worker its job: `{worker: "tnef", task, inputs: [{name:
 *   "tnef", object, sha256}]}` for a TNEF attachment carrying `mail:TnefOrder`; it reads only;
 * - `addTnefParts {id, status: "done", sha256, outcome, parts: [{upload, filename, mediaType?, size?,
 *   sha256}], body?: {md}, note?, toolVersion?}` stores the unpacked files as attachments of the
 *   same mail (`fromTnef` names the TNEF attachment, `tnefDepth` how deep they lie), skipping a
 *   part with the same file name and sha256 that is there already (a name taken by another part
 *   gets `_2`, `_3`); a mail gets parts only up to 100 attachments in all, parts beyond are counted
 *   in `dropped` and end the unpacking; `body.md` (the RTF body as
 *   Markdown) goes to the TNEF attachment, and to the mail when it has no body of its own;
 *   `outcome` (`ok`, `partial` or `skipped`) is kept in `tnefStatus`, `note` in `tnefNote`;
 *   `toolVersion` is ignored; as carrier `system` after checking that the TNEF attachment carries
 *   its order and the caller may lock it (`write@mail:TnefOrder`, profile `tnefReader`), refused
 *   when its content changed since the job (`mail.content_changed`); at most 100 parts per call;
 *   `ok` and `skipped` detach the order (`partial` keeps it), a new TNEF part gets an order of its
 *   own, and the report that ends the mail's last inbox work attaches its archive order
 *   (`inboxDone`); failed attempts the worker reports to the kernel;
 * - `import` stores an original the module cannot read or cut itself (larger than 16 MiB, too
 *   many parts, too deep or unreadable for its own reading) uncut: content from the ticket (an
 *   original given as `base64` gets an upload of its own), header data empty, with the part
 *   `mail:CutRecord` (no work room); a mail with the same original in the room is refused
 *   (`mail.duplicate`), elsewhere it points to it (`duplicateOf`);
 * - `cutJob {id}` gives the cutting drone its job: `{worker: "mail-cut", task: {id, groups,
 *   lastKey?, receivedAt?, round}, inputs: [{name: "eml", object, sha256}]}`; it reads only;
 * - `cutMail {id, sha256, idempotencyKey, group, more?, totals?, headers?, texts?, parts?,
 *   nested?, warnings?}` takes one group of the drone's report (header data, texts and totals in
 *   group 1; at most 100 parts and 20 nested mails per group); the last group checks the totals,
 *   sets the key and the duplicate of stage 2, detaches `mail:CutRecord` and settles the mail as
 *   the import does (`mail:Imported`, TNEF orders, else the archive order; the mail stays open);
 * - `failCut {id, status: "restart", errorId?, description?, error?}` starts the cut again in a new
 *   round (at most three without a finished cut, then `mail.too_many_restarts`) and deletes the
 *   parts stored so far; `failed` and `retry` are `mail.report_to_kernel`: failed attempts go to
 *   the kernel (`fail` on `mail:CutRecord`);
 * - `retryCut {id}` opens a mail whose cutting failed, for whoever may write its mailbox
 *   (`mailboxAdmin`; the mail, when it has no mailbox), else `mail.not_mailbox_admin` before
 *   anything about the mail (`room.protected` instead where a protection against writing is why,
 *   to a caller who reads the mail and the mailbox); it reads the mail as carrier `system`;
 * - `import` with `stripped` attaches `mail:RecheckOrder` to the mail; `prepareStock` (phase
 *   `recheck`) does so for an open mail of `recheckStock`, and makes a `mail:Recheck` (`open`) for
 *   a frozen one without it;
 * - `recheckJob {id}` (an open mail with its re-check order, a re-check, or a frozen mail, for
 *   which it makes the open re-check first) gives the cutting drone its job: `{worker: "mail-recheck",
 *   task: {id, mail, tries, limits, stored: {contentHash, messageId, subject, from, to, sentAt,
 *   attachments, texts: {txt, html}}}, inputs: [{name: "eml", object, sha256}]}` (`limits`:
 *   `module` or `cut`, the limits of `mail_read::parse::Limits` the stored values were read with,
 *   `cut` for a mail that only the cutting drone can have read; `stored`: what
 *   was stored of the mail, in the form of `mail_read::stored::Stored`; `null` means not stored
 *   and not compared, also for an empty `to`; `sentAt` in UTC, `attachments` the number of the
 *   mail's own attachments, `texts` the sha256 of the stored texts); it reads only;
 * - `recheckMail {id, sha256, idempotencyKey, key?, matches}` takes the drone's report, for a
 *   caller who may write the re-check (`mail.not_cutter`), on the original handed out
 *   (`mail.content_changed`), once per `idempotencyKey` (kept as `lastKey`; the same key again
 *   gets the same answer, `repeated`); `key` is the mail key the drone read, information only
 *   (`keyMatches` in the answer); `matches` true closes it
 *   (`matches`), false makes it `differs` and stores the same original as a new uncut mail with
 *   `mail:CutRecord` in the mail's rooms that `replaces` the old one (`replacement`); answers
 *   `{id, status, replacement, keyMatches}`; a failed re-check is `mail.recheck_failed`, a done one
 *   `mail.not_waiting`; on an open mail the report detaches its re-check order (and attaches its
 *   archive order when no inbox work is left); failed attempts the drone reports to the kernel;
 *
 * - `createConnectionMailbox {connection}` makes the mailbox of a mailbox connection for the
 *   owner or drone of the connection (it must read the connection and be allowed to create a
 *   mailbox with its channel part in the connection's room, `create@mail:Mailbox+dms:Channel`,
 *   `rights.denied` otherwise): the connection must be
 *   `verbunden` and have an address; as carrier `system` the mailbox (`access` `davmail`, `server`
 *   `postzugang`, `account` the address, `connection`) in `mail-private`, its room (kind
 *   `mail:mailbox`) below the connection's room with the mailbox placed there too, in one order;
 *   nobody is seated (who reads it comes from the rights at the connection's room);
 *   at most one per connection (`{mailbox, room, created: false}` for an existing one, which gets
 *   its room if it has none); a mailbox of the same address whose connection the caller no longer
 *   reads is taken over with a new room below the new connection's room (`adopted: true`,
 *   `stockPending: true`: its mails stay in the old room until `prepareStock` moves them); the
 *   mailbox is created with its channel part and adopted with the ingest rooms its room and
 *   `mail-private` (where its mails are created); `connection` at a
 *   mailbox is written only by the carrier (`checkMailboxRoom`, `mail.connection_fixed`);
 * - `createOwnMailbox {account, name?, description?}` makes a mailbox of the calling person (only a
 *   person starts it) without a connection or credentials (`server` and `access` `client`): the
 *   caller needs `create@mail:OwnMailbox` at `mail` (profile `mailboxUser`, `rights.denied`
 *   otherwise); as carrier `system` the mailbox and its room (kind `mail:mailbox`) below
 *   `mail-private` (private: no profile of a person names it), the mailbox in that room only;
 *   as carrier `owner` the caller is seated on the seat `owner` of that room (`seated`); the
 *   caller's own mailbox is the one at whose room the caller itself holds `owner` (`seats-of`, not
 *   through a group): one with the same `account` is returned with `created: false` and nothing
 *   changes; the mailbox is created with its
 *   channel part and adopted with its room as the ingest room (an existing one only if needed);
 * - `send` refuses a draft whose mailbox has no `smtpServer` (`mail.no_smtp`) and one queued for
 *   the drafts folder (`mail.deposit_queued`); `cancelSend {id}` takes a queued mail out of the
 *   queue (`failed`, `sendError` `cancelSend`) for a caller who may write it and send from its
 *   mailbox (`mail.not_sender`; `mail.not_queued` for any other mail);
 * - `depositPreview` records the way module of a deposit (`way`, from the mailbox's `access`);
 *   `deposit` refuses a deposit without a known way (`mail.no_deposit_way`); `beginDeposit`,
 *   `deposited` and `draftsFolderFound` take the report of the depositing drone for a deposit or mailbox that lies
 *   in `mail-work/imap-proposal` from a caller who holds `mail:Report` there
 *   (`mail-imap-proposal:depositor`);
 * - `placeWork` (filter hooks) puts a waiting object into its work room and takes it out after;
 *   `followMailbox` (hook) keeps a mail in the room of its mailbox, `settleClone` (hook) puts a
 *   cloned mail there, dates it to the clone and puts its cloned parts into its rooms; `setup` (lifecycle hooks)
 *   adopts nothing and calls no other module; its only work over the stock is the phase
 *   `roomKinds`: the room of each mailbox made before the room kind gets the kind
 *   `mail:mailbox` (an `update` as the carrier; the kernel lets only a lifecycle hook do that),
 *   at most 50 mailboxes per section, answering `more: true` with `state` while some are left and
 *   only after progress; a room protected against writing is passed over and counted
 *   (`protectedRooms`, and in the `report` of the last section), and `prepareStock` gives it its
 *   kind once the protection is lifted (phase `roomKinds`); nobody is seated and
 *   no assignment ends; it answers `{linked: 0, created: 0, skipped: [], more, state?, roomKinds,
 *   protectedRooms, pendingMailboxRooms, pendingChannels}`, the
 *   two flags true while mailboxes are left for the phases `mailboxRooms` and `channel` of `prepareStock`;
 *   `prepareStock {limit?, after?}` brings what earlier versions stored into these rooms, in
 *   batches and phases (`mailboxRooms` for mailboxes without a room, except those of connections,
 *   `channel` for mailboxes not yet channels of `dms` (those without a room skipped and counted),
 *   `seats` (from 0.22.2) for the assignments of earlier versions at mailbox rooms: each of
 *   `mail:reader`, `mail:drafter` and `mail:sender` becomes a holder of the seat `informed`,
 *   `handler` or `responsible` and ends, and the person of an own mailbox without an owner (the
 *   one account `createOwnMailbox` of an earlier version assigned there) is seated on `owner`,
 *   in one order of the caller per call, which needs `grant` on memberships and assignments at
 *   the room and the seat's rights there (asked first; what fails counts in `refused` by reason,
 *   `firstRefusal` naming only a mailbox the caller reads; answer adds `seated`, `ended`), then mailboxes
 *   (into the drone's work room, and those it may not deposit in out of it: `deniedMailboxes`), mails (at
 *   most 50 per call; pages whose mails all lie in place are passed over, up to 40 pages per call
 *   within its budget), work rooms, ways, the queued deposits of mailboxes that may not be
 *   deposited in ended (`depositRights`: `failed`, or `unclear` when an append was begun; adds
 *   `failed` and `firstFailure`, and `protected` for a mailbox a protection keeps from being
 *   written, answered when above 0) and deposits, and last `recheck`, the re-checks of mails
 *   stored from a stripped copy; `{phase, done, skipped, passed, next}`, where `passed` counts
 *   objects passed over that need nothing), for mailboxes the caller may write; the phases
 *   `mailboxRooms` and `channel` add `failed` (mailboxes passed over and reported) and
 *   `firstFailure` (the first of them: `{mailbox, error, reason?}`; `error`
 *   `mail.channel_not_adoptable` with `reason` `not_writable`, `not_in_room`, `room_unreadable`,
 *   `root_room` or `room_of_another_channel`, `mail.mailbox_outside_module` with `reason`
 *   `outside_module_room` for a mailbox outside `mail` in `mailboxRooms`, or, without `reason`,
 *   the error id of a mailbox that could not be read or planned; `mailbox` is `null` for one the
 *   caller cannot read). Then `letterheads` (for a caller who manages mailboxes, one published
 *   per call; a series whose publication was lost is published by the next call): each letterhead of an earlier version without a series becomes a template series of
 *   `tpl` in the room `letterheads` below `tpl`, made when missing in an ordinary order (that call answers `madeRoom` and goes on in the next) (`kind` `letterhead`,
 *   no mark; the letterhead records it in `convertedTo`, so it is never brought over twice),
 *   its frame the content of a draft edition, its text frame the asset `letterhead.txt`, its files
 *   assets by their names, and `tpl:publish` makes that edition 1, in force; one that cannot be
 *   published counts in `failed` (`firstFailure`: `{letterhead, error, reason?}`) and stays; then
 *   `letterheadDrafts`: the drafts that point to a letterhead brought over point to its series
 *   instead (`letterheadSeries`); other mails keep their letterhead; and last `leftRooms`, which
 *   changes nothing and lists the rooms of deleted mailboxes `dropMailboxRoom` left standing
 *   (`rooms` those the caller reads, with `reason` and `reasons`, the code for each room as the
 *   module finds it at that call or `clear`; `roomsOthers` the rest).
 * - `dropMailboxRoom` (hook, phase `after` of `delete` on mailboxes, kernel 0.13.0-beta.5): the
 *   room of the deleted mailbox (kind `mail:mailbox`, no other live mailbox linked to it) is
 *   deleted with it as the carrier, in the order that deletes the mailbox; the kernel ends its
 *   seat groups, their memberships and assignments with it. A refused delete would abort that
 *   whole order, so the room is deleted only after every check that can refuse it; otherwise it
 *   stays, the answer names why, and `prepareStock` lists it (`leftRooms`): the carrier may not
 *   delete the room (`rights`), another group, assignment or membership lies there (`grants`; its
 *   end would need a grant right), the carrier cannot see them there (`grants_unknown`, rooms
 *   outside `mail` and `mail-private`, or too many to read), or the kernel's trial (`blockers`)
 *   finds something in the way (`not_empty`, `referenced`, or the trial's error id, such as
 *   `grant.reserved` in an order of an invited agent).
 * - `releaseReferences` (hook, phase `after` of `delete` on mails, attachments, campaigns and
 *   letterheads of earlier versions): a delete keeps the object's links, and a live reference
 *   from outside refuses the order at its end (`object.referenced`, kernel 0.13.0-beta.1). The hook
 *   asks the kernel what still points at the deleted object (`blockers`) and, as the carrier,
 *   releases the module's own references in the same order: the sources of a deleted mail, its
 *   re-check, an archive task of earlier versions, and an archive PDF or delivery event not frozen
 *   yet are deleted with it; a mail that replaces it, the mails of a deleted campaign, the mails
 *   framed in a deleted letterhead of earlier versions and the TNEF parts of a deleted TNEF
 *   attachment let go of it. Detaching a type releases nothing. Other references stay and
 *   protect their target: a mailbox with live mails, a letterhead series a draft or a mail not
 *   frozen yet is built in (`letterheadSeries`, `letterheadEdition`), and references of other
 *   modules (a task that concerns a mail); whoever deletes releases those first.
 *
 * Errors carry an HTTP `status` (400, 404, 409 or 422; `mail.kernel_too_old` is 400).
 */
export const operations: OperationDef[] = [
  // into a mailbox it writes as the carrier, after checking the caller may create mails there
  { name: "import", impersonates: ["system"] },
  { name: "createMailbox", impersonates: ["system"] },
  { name: "createOwnMailbox", impersonates: ["system", "owner"], humanOnly: true },
  { name: "linkMailboxRoom", impersonates: ["system"] },
  { name: "checkMailboxRoom", impersonates: ["system"], hookOnly: true },
  // reads the mail as the carrier: a caller may not read its cut record
  { name: "reply", impersonates: ["system"] },
  // read the room of the mailbox as the carrier; write in the caller's identity
  { name: "compose", impersonates: ["system"] },
  { name: "draft", impersonates: ["system"] },
  // reads the mail and the mailbox's room as the carrier; writes in the caller's identity
  { name: "forward", impersonates: ["system"] },
  // runs in the identity of the order: the writer must read what forwarded names
  { name: "checkForwarded", hookOnly: true },
  // reads a draft's letterhead reference as the carrier
  { name: "send", impersonates: ["system"] },
  // reads the mail, its order and its mailbox as the carrier, for a caller holding write on the order
  { name: "sendJob", impersonates: ["system"] },
  // record the sending drone's reports in the send log as the carrier, for a caller holding write
  // on the order
  { name: "beginAttempt", impersonates: ["system"] },
  { name: "recordAttempt", impersonates: ["system"] },
  // a sender takes an order back, or decides on an unclear attempt; written as the carrier
  { name: "withdrawSending", impersonates: ["system"] },
  { name: "resolveUnclear", impersonates: ["system"] },
  // turns the queue of earlier versions into orders, for a caller who manages mailboxes
  { name: "upgradeStock", impersonates: ["system"] },
  // lifecycle hook on upgrade: only reads whether the queue of earlier versions is left
  { name: "upgradeSending", impersonates: ["system"], hookOnly: true },
  // the schedule: turns a page of the queue of earlier versions no drone can hold into orders; it
  // runs as the carrier and refuses anyone else
  { name: "convertStock", impersonates: ["system"] },
  // fills in an order a sender attached directly, as send does
  { name: "placeSendOrder", impersonates: ["system"], hookOnly: true },
  // records the outcome of an order detached by others (a sender, the kernel discarding a failure)
  { name: "onSendOrderDetached", impersonates: ["system"], hookOnly: true },
  // a transaction hook: reads the end state as the carrier
  { name: "checkSending", impersonates: ["system"], hookOnly: true },
  // writes the mails as the carrier, after its own checks
  { name: "sendRendered", impersonates: ["system"] },
  { name: "sent", impersonates: ["system"] },
  // the archiving worker's job and PDF; for a frozen mail the job makes its open archive PDF
  { name: "archiveJob", impersonates: ["system"] },
  { name: "storeArchivePdf", impersonates: ["system"] },
  // an archive PDF made elsewhere, for a mail already stored, for a caller who may import there
  { name: "attachArchivePdf", impersonates: ["system"] },
  { name: "tnefJob", impersonates: ["system"] },
  { name: "addTnefParts", impersonates: ["system"] },
  // the schedule: freezes, as the carrier, a page of the mails ready to freeze; refuses anyone else
  { name: "freezeReady", impersonates: ["system"] },
  // a bounce or complaint for a sent mail: into its send log while it is open, else an event object
  { name: "recordDeliveryEvent", impersonates: ["system"] },
  // what discarding the failure of an order leaves at the mail (incomplete, no archive)
  { name: "onOrderDetached", impersonates: ["system"], hookOnly: true },
  { name: "cutJob", impersonates: ["system"] },
  { name: "cutMail", impersonates: ["system"] },
  { name: "failCut", impersonates: ["system"] },
  { name: "retryCut", impersonates: ["system"] },
  // the cutting drone's re-check of mails stored from a stripped copy; a difference stores the
  // original again as a new mail, as the carrier
  { name: "recheckJob", impersonates: ["system"] },
  { name: "recheckMail", impersonates: ["system"] },
  { name: "checkAttachment", impersonates: ["system"], hookOnly: true },
  { name: "depositPreview", impersonates: ["system"] },
  { name: "confirmDeposit", impersonates: ["system"] },
  { name: "deposit", impersonates: ["system"] },
  { name: "depositJob", impersonates: ["system"] },
  // the depositing drone notes that it begins to append, right before its APPEND
  { name: "beginDeposit", impersonates: ["system"] },
  { name: "deposited", impersonates: ["system"] },
  { name: "draftsFolderFound", impersonates: ["system"] },
  { name: "createConnectionMailbox", impersonates: ["system"] },
  { name: "checkDeposit", impersonates: ["system"], hookOnly: true },
  // letterheads of earlier versions, kept for the stock
  { name: "checkLetterhead", impersonates: ["system"], hookOnly: true },
  // a draft points only to a series marked as a letterhead with an edition in force; reads the
  // series as the carrier
  { name: "checkLetterheadSeries", impersonates: ["system"], hookOnly: true },
  // knows the module's own writes by the carrier
  { name: "checkMail", impersonates: ["system"], hookOnly: true },
  // reads the queued mails of a campaign and cancels them as the carrier, after its own checks
  { name: "cancelCampaign", impersonates: ["system"] },
  // write the campaign as the carrier, after their own checks
  { name: "pauseCampaign", impersonates: ["system"] },
  { name: "resumeCampaign", impersonates: ["system"] },
  { name: "deleteCampaign", impersonates: ["system"] },
  // fills a mailbox's send window as the carrier
  { name: "fillWindow", impersonates: ["system"], hookOnly: true },
  { name: "endDeposits", impersonates: ["system"], hookOnly: true },
  // filter hooks: put an object into its work room while it has work there, and take it out after
  { name: "placeWork", impersonates: ["system"], hookOnly: true },
  // a mail lies in the room of its mailbox; relinked, it moves along
  { name: "followMailbox", impersonates: ["system"], hookOnly: true },
  { name: "settleClone", impersonates: ["system"], hookOnly: true },
  // lifecycle: reports what earlier versions left for `prepareStock`; adopts nothing, calls nothing
  { name: "setup", impersonates: ["system"], hookOnly: true },
  // takes a queued mail out of the queue, for a caller who may write it
  { name: "cancelSend", impersonates: ["system"] },
  // brings mails, deposits and mailboxes of earlier versions into their rooms, and mailboxes into
  // `dms` as channels, in batches
  { name: "prepareStock", impersonates: ["system"] },
  // freezes the mails of earlier versions, in batches, for a caller who manages mailboxes
  { name: "freezeStock", impersonates: ["system"] },
  // archive tasks, sources, cut records, re-checks, orders to send and send logs are written only
  // by the module
  { name: "checkModuleOnly", impersonates: ["system"], hookOnly: true },
  // an archive PDF points to one mail
  { name: "checkArchivePdf", impersonates: ["system"], hookOnly: true },
  // records a further source of a stored mail, also of a frozen one
  { name: "addSource", impersonates: ["system"] },
  // the module's own references to a deleted object let go of it (kernel 0.13.0-beta.1)
  { name: "releaseReferences", impersonates: ["system"], hookOnly: true },
  // the room of a deleted mailbox goes with it, with its seats, when nothing else stands in the way
  { name: "dropMailboxRoom", impersonates: ["system"], hookOnly: true },
];

/** Whoever writes a mailbox could link it to any room they read; its readers would then read that room. */
export const hooks: HookDef[] = [
  { type: "mail:Mailbox", on: "create", phase: "before", op: "checkMailboxRoom" },
  { type: "mail:Mailbox", on: "create", phase: "commit", op: "checkMailboxRoom" },
  // only the module binds a mailbox to a mailbox connection
  { type: "mail:Mailbox", on: "update", phase: "before", op: "checkMailboxRoom" },
  // a changed sendWindow fills the window again
  { type: "mail:Mailbox", on: "update", phase: "after", op: "fillWindow" },
  { type: "mail:Mailbox", on: "update", phase: "after", op: "endDeposits" },
  // a second room beside the one a mailbox points to is refused at once (the module unlinks first)
  { type: "mail:Mailbox", on: "link", end: "room", phase: "before", op: "checkMailboxRoom" },
  { type: "mail:Mailbox", on: "link", end: "room", phase: "commit", op: "checkMailboxRoom" },
  { type: "mail:Mailbox", on: "unlink", end: "room", phase: "commit", op: "checkMailboxRoom" },
  { type: "mail:Mail", on: "create", phase: "before", op: "checkForwarded" },
  { type: "mail:Mail", on: "update", phase: "before", op: "checkForwarded" },
  // attributes only sendRendered writes; a letterhead only for drafts; a clone (clonedFrom) only
  // of an ordinary draft (mail.not_clonable)
  { type: "mail:Mail", on: "create", phase: "before", op: "checkMail" },
  // a clone lies in the room of its mailbox and is received at the time of the clone; its parts
  // (made after it) follow it into its rooms
  { type: "mail:Mail", on: "create", phase: "after", op: "settleClone" },
  { type: "mail:MailAttachment", on: "create", phase: "after", op: "settleClone" },
  { type: "mail:Mail", on: "update", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "content", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "text", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "link", end: "letterhead", phase: "commit", op: "checkMail" },
  { type: "mail:Mail", on: "link", end: "letterheadSeries", phase: "commit", op: "checkMail" },
  // a letterhead series: marked, with an edition in force, readable by the writer; the edition a
  // mail was built in is the module's record
  { type: "mail:Mail", on: "link", end: "letterheadSeries", phase: "before", op: "checkLetterheadSeries" },
  { type: "mail:Mail", on: "link", end: "letterheadEdition", phase: "before", op: "checkLetterheadSeries" },
  { type: "mail:LetterheadSeries", on: "create", phase: "before", op: "checkLetterheadSeries" },
  { type: "mail:LetterheadSeries", on: "delete", phase: "before", op: "checkLetterheadSeries" },
  // a queued mail keeps its mailbox; a mail follows its mailbox into the mailbox's room
  { type: "mail:Mail", on: "link", end: "mailbox", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "unlink", end: "mailbox", phase: "before", op: "checkMail" },
  // a queued mail, or one waiting for its TNEF parts, is written and deleted only by the module
  { type: "mail:Mail", on: "delete", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "link", end: "carrier", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "unlink", end: "carrier", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "link", end: "concerns", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "unlink", end: "concerns", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "link", end: "duplicateOf", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "unlink", end: "duplicateOf", phase: "before", op: "checkMail" },
  // which mail a mail replaces is the module's record of a re-check
  { type: "mail:Mail", on: "link", end: "replaces", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "unlink", end: "replaces", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "link", end: "replacedBy", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "unlink", end: "replacedBy", phase: "before", op: "checkMail" },
  // which campaign a mail belongs to is the module's alone
  { type: "mail:Mail", on: "link", end: "campaignRef", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "unlink", end: "campaignRef", phase: "before", op: "checkMail" },
  { type: "mail:Mail", on: "link", end: "mailbox", phase: "after", op: "followMailbox" },
  // work rooms: what a drone or worker has to do lies in its work room as well
  { filter: "@reportable", on: "enter", op: "placeWork" },
  { filter: "@reportable", on: "leave", op: "placeWork" },
  { filter: "@sendWork", on: "enter", op: "placeWork" },
  { filter: "@sendWork", on: "leave", op: "placeWork" },
  { filter: "@needsDeposit", on: "enter", op: "placeWork" },
  { filter: "@needsDeposit", on: "leave", op: "placeWork" },
  { filter: "@reachedOverImap", on: "enter", op: "placeWork" },
  { filter: "@reachedOverImap", on: "leave", op: "placeWork" },
  // a new tenant, and a new version of the module in a tenant
  { on: "activate", op: "setup" },
  { on: "upgrade", op: "setup" },
  { on: "upgrade", op: "upgradeSending" },
  // a letterhead of an earlier version (kept for the stock) must be able to frame a mail
  { type: "mail:Letterhead", on: "create", phase: "before", op: "checkLetterhead" },
  { type: "mail:Letterhead", on: "update", phase: "before", op: "checkLetterhead" },
  // no SVG files: the builder does not rasterize them
  { type: "mail:LetterheadFile", on: "create", phase: "before", op: "checkLetterhead" },
  { type: "mail:LetterheadFile", on: "update", phase: "before", op: "checkLetterhead" },
  { type: "mail:LetterheadFile", on: "content", phase: "before", op: "checkLetterhead" },
  // the kernel deletes the parts of a deleted whole without their own delete hooks: an object the
  // module keeps (a protected mail, its attachments, the module's records) becomes no part over a
  // reference of the module
  { type: "mail:LetterheadFile", on: "link", end: "letterhead", phase: "before", op: "checkLetterhead" },
  // a clone of an attachment (clonedFrom) only of one of an ordinary draft; other creates pass
  { type: "mail:MailAttachment", on: "create", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "update", phase: "before", op: "checkAttachment" },
  // the attachments of a protected mail are written and deleted only by the module, and it gets
  // no new ones
  { type: "mail:MailAttachment", on: "delete", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "content", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "text", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "link", end: "mail", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "unlink", end: "mail", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "link", end: "fromTnef", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "unlink", end: "fromTnef", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "link", end: "concerns", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "unlink", end: "concerns", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "link", end: "duplicateOf", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "unlink", end: "duplicateOf", phase: "before", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "unlink", end: "mail", phase: "commit", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "link", end: "fromTnef", phase: "commit", op: "checkAttachment" },
  { type: "mail:MailAttachment", on: "unlink", end: "fromTnef", phase: "commit", op: "checkAttachment" },
  // only the module writes deposits, and a deposit stays with the mail it was made for
  { type: "mail:Deposit", on: "create", phase: "before", op: "checkDeposit" },
  { type: "mail:Deposit", on: "update", phase: "before", op: "checkDeposit" },
  { type: "mail:Deposit", on: "link", end: "mail", phase: "before", op: "checkDeposit" },
  { type: "mail:Deposit", on: "link", end: "mail", phase: "commit", op: "checkDeposit" },
  { type: "mail:Deposit", on: "unlink", end: "mail", phase: "commit", op: "checkDeposit" },
  // orders to send: attached by the module (or by a sender, then filled in), written and detached
  // only by the module (the kernel discarding a failure detaches too: the outcome is recorded);
  // send logs only by the module
  { type: "mail:SendOrder", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:SendOrder", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:SendOrder", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:SendOrder", on: "create", phase: "after", op: "placeSendOrder" },
  { type: "mail:SendOrder", on: "delete", phase: "after", op: "onSendOrderDetached" },
  { type: "mail:SendLog", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:SendLog", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:SendLog", on: "delete", phase: "before", op: "checkModuleOnly" },
  // at the end of every order that attached or detached a type of a mail: no order at a sent mail
  // or beside a queued deposit, and an order ended leaves its outcome
  { type: "mail:Mail", phase: "transaction", on: ["attach", "detach"], op: "checkSending" },
  // only the module writes archive tasks and sources
  { type: "mail:ArchiveTask", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:ArchiveTask", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:ArchiveTask", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Source", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Source", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Source", on: "delete", phase: "before", op: "checkModuleOnly" },
  // the work on an uncut mail: attached, written and detached only by the module (also against
  // the cutting drone, which holds write on it only to lock the mail)
  { type: "mail:OwnMailbox", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:SendRight", on: "create", phase: "before", op: "checkModuleOnly" },
  // campaigns: written only by the module
  { type: "mail:CursorKey", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:CursorKey", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:CursorKey", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Campaign", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Campaign", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Campaign", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Campaign", on: "link", end: "mails", phase: "before", op: "checkModuleOnly" },
  { type: "mail:CutRecord", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:CutRecord", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:CutRecord", on: "delete", phase: "before", op: "checkModuleOnly" },
  // re-checks: written only by the module (also against the cutting drone, which holds write on
  // them only to lock them)
  { type: "mail:Recheck", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Recheck", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Recheck", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Recheck", on: "link", end: "mail", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Recheck", on: "unlink", end: "mail", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Recheck", on: "link", end: "replacement", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Recheck", on: "unlink", end: "replacement", phase: "before", op: "checkModuleOnly" },
  // the links of tasks and sources are the module's too (the archiver writes tasks in its work room)
  { type: "mail:ArchiveTask", on: "link", end: "source", phase: "before", op: "checkModuleOnly" },
  { type: "mail:ArchiveTask", on: "unlink", end: "source", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Source", on: "link", end: "mail", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Source", on: "unlink", end: "mail", phase: "before", op: "checkModuleOnly" },
  // the inbox work, the archive orders, the record of an import and delivery events: written only
  // by the module (the kernel discarding a failure detaches an order, then the module records
  // what that leaves at the mail)
  { type: "mail:Imported", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Imported", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:Imported", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:TnefOrder", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:TnefOrder", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:TnefOrder", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:TnefOrder", on: "delete", phase: "after", op: "onOrderDetached" },
  { type: "mail:ArchiveOrder", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:ArchiveOrder", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:ArchiveOrder", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:ArchiveOrder", on: "delete", phase: "after", op: "onOrderDetached" },
  { type: "mail:RecheckOrder", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:RecheckOrder", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:RecheckOrder", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:RecheckOrder", on: "delete", phase: "after", op: "onOrderDetached" },
  { type: "mail:CutRecord", on: "delete", phase: "after", op: "onOrderDetached" },
  { type: "mail:DeliveryEvent", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:DeliveryEvent", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:DeliveryEvent", on: "delete", phase: "before", op: "checkModuleOnly" },
  { type: "mail:DeliveryEvent", on: "link", end: "mail", phase: "before", op: "checkModuleOnly" },
  { type: "mail:DeliveryEvent", on: "unlink", end: "mail", phase: "before", op: "checkModuleOnly" },
  { type: "mail:CampaignWrite", on: "create", phase: "before", op: "checkModuleOnly" },
  { type: "mail:DeliveryReport", on: "create", phase: "before", op: "checkModuleOnly" },
  // an archive PDF is written only by the module (the archiving worker holds write on it only to
  // lock it)
  { type: "mail:ArchivePdf", on: "update", phase: "before", op: "checkModuleOnly" },
  { type: "mail:ArchivePdf", on: "content", phase: "before", op: "checkModuleOnly" },
  // an archive PDF points to exactly one mail
  { type: "mail:ArchivePdf", on: "create", phase: "commit", op: "checkArchivePdf" },
  { type: "mail:ArchivePdf", on: "link", end: "source", phase: "commit", op: "checkArchivePdf" },
  { type: "mail:ArchivePdf", on: "link", end: "mail", phase: "commit", op: "checkArchivePdf" },
  // an archive PDF becomes a part of a mail only by the module (stored by earlier versions)
  { type: "mail:ArchivePdf", on: "link", end: "mail", phase: "before", op: "checkModuleOnly" },
  // a delete keeps the links: the module's own objects that point at what was deleted let go of
  // it in the same order, else the kernel refuses the order at its end (object.referenced)
  { type: "mail:Mail", on: "delete", phase: "after", op: "releaseReferences" },
  { type: "mail:MailAttachment", on: "delete", phase: "after", op: "releaseReferences" },
  { type: "mail:Campaign", on: "delete", phase: "after", op: "releaseReferences" },
  { type: "mail:Letterhead", on: "delete", phase: "after", op: "releaseReferences" },
  // a deleted mailbox takes its room along (the kernel ends the room's seat groups with it), unless
  // another group or assignment lies there or something else stands in the way
  { type: "mail:Mailbox", on: "delete", phase: "after", op: "dropMailboxRoom" },
];

/** Every 10 minutes, as the carrier: what earlier versions left (their send queue outside its
 * window, archive tasks, mails waiting for TNEF) becomes orders, a page at a time (`convertStock`);
 * and a page of the mails ready to freeze is frozen (`freezeReady`). */
export const schedules: ScheduleDef[] = [ { op: "convertStock", rrule: "FREQ=MINUTELY;INTERVAL=10" }, { op: "freezeReady", rrule: "FREQ=MINUTELY;INTERVAL=10" } ];
