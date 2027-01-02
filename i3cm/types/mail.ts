import { ns, requires, hasContent, partOf, inheritsRights, indexed, unique, noFreeze, noClone, notClonable, retries, failureContext, iconWeight, weak, seat, Ref, DateTime, Enum, Int, Struct, AnyObject } from "@i3cm/lib";
import { Carrier, Room } from "@i3cm/base";
import { Channel, Document } from "@i3cm/dms";
import { Template } from "@i3cm/tpl";

/**
 * A mailbox (one IMAP account). It lives in a room of its own and points to it through `room`; the
 * mails of the mailbox live in the same room and point to it through `mailbox`. The room is of the
 * room kind `mail:mailbox`, with the seats `informed`, `handler`, `responsible` and `owner`; `readers` are
 * the accounts and groups seated there, derived by the kernel. `credentialRef` names the importer's credentials; it
 * never holds a secret. For sending, `smtpServer` (`host:port`) and `smtpSecurity` name the outgoing
 * server; `smtpAccount` and `smtpCredentialRef` default to `account` and `credentialRef`, and
 * the address mails are sent from is `sendFrom`, else `smtpAccount`, else `account` (it must be an
 * address; `smtpAccount` stays the login). With `appendSent` the sending
 * drone also stores each sent message in the IMAP folder of sent mails.
 *
 * For depositing drafts: `access` says how the mailbox is reached (`imap-password` when missing);
 * `draftsFolder` names the drafts folder when the server's `\Drafts` folder is not the one to use.
 * `draftsFolderName`, `draftsUidValidity` and `draftsResolvedAt` record the folder the depositing
 * drone found (`draftsFolderFound`); clear `draftsFolderName` to let it look again.
 *
 * A person's own mailbox (`createOwnMailbox`) has `server` and `access` `client`: its mails come
 * from a client on the person's computer through `import`, and the module reaches no server for it.
 *
 * `connection` is the id of a mailbox connection (a sign-in held by the drone that reaches the
 * mailbox, `access` `davmail`, no `credentialRef`); `createConnectionMailbox` sets it. The module
 * reads the connection in the caller's identity and needs no module of it.
 *
 * `sendRate` is how many mails per minute the sending drone sends from the mailbox (a whole number
 * from 1 to 600, else `mail.bad_send_rate`; 30 when missing); `sendJob` passes it on. `sendWindow`
 * is how many of its queued mails the drone sees at once (from 1 to 1000, else
 * `mail.bad_send_window`; 10 when missing): the others wait queued, oldest first.
 *
 * A mailbox is an inbound channel of `dms` (a facet of `dms:Channel`, kind `mailbox`, on the same
 * object): the module creates it with its channel part (`name`, `kind`, `state` only) and then lets
 * `dms` adopt it (`dms:adoptChannel`), which links the channel's room (`channelRoom`, the mailbox's
 * own room) and sets what an importer must be allowed to create (`ingestTypes`: mails and
 * attachments) and where (`ingestRooms`: the mailbox's room, or only `mail-private` for a mailbox
 * of a mailbox connection, whose mails the carrier then places in the mailbox's room as well). The channel's `state` decides whether `import` takes mails (`paused`,
 * `retired` refused) and whether mails are sent (`retired` refused). The mailbox keeps its own ends
 * `room` and `readers`; the channel's are `channelRoom` and `channelReaders`, which the module
 * leaves empty (`channelReaders` names no one: who reads the mailbox comes from the seats). The
 * mailbox's `name` and `description` hide the channel's of the same name in paths at a mailbox
 * (they read the mailbox's own); `createMailbox` writes the same name to both.
 */
// a clone of the channel is a plain channel: a mailbox (its account, its mailbox connection, which
// only the module binds, and its room) belongs to the original; a new one is made with
// `createMailbox`
@ns("mail") @requires(Channel) @noClone @iconWeight(500)
export class Mailbox {
  @indexed name!: string;
  @indexed server!: string;
  @indexed account!: string;
  credentialRef?: string;
  description?: string;
  smtpServer?: string;
  smtpSecurity?: Enum<"tls" | "starttls">;
  smtpAccount?: string;
  smtpCredentialRef?: string;
  /** The address mails are sent from, when the SMTP login (`smtpAccount`) is not one. */
  sendFrom?: string;
  appendSent?: boolean;
  access?: Enum<"imap-password" | "imap-oauth" | "graph" | "davmail" | "client">;
  /** Whether drafts may be deposited in the mailbox with its IMAP password (`access`
   * `imap-password` or none); off when missing. Set by a mailbox administrator (`mailboxAdmin`,
   * the only profile that writes mailboxes). Without it `depositPreview` and `deposit` answer
   * `mail.no_deposit_way` and the depositing drone does not reach the mailbox. */
  depositWithPassword?: boolean;
  /** Whether a fetching drone that reads the filter `fetching` fetches the mailbox's mails;
   * fetched when missing or `true`, only `false` holds the fetching. No effect on a mailbox of a
   * mailbox connection or with `access` `client`, which that filter leaves out anyway. Set by a
   * mailbox administrator (`mailboxAdmin`) or `createMailbox`. `import` still takes mails for a
   * mailbox with `false`: what a fetch under way brings in arrives. */
  fetch?: boolean;
  draftsFolder?: string;
  draftsFolderName?: string;
  draftsUidValidity?: Int;
  draftsResolvedAt?: DateTime;
  @unique @indexed connection?: string;
  sendRate?: Int;
  sendWindow?: Int;
  /** How many days a sent mail of the mailbox waits for bounces before it is frozen (1 to 365,
   * else `mail.bad_bounce_wait`; 30 when missing). Read when the mail is reported sent: the mail's
   * send log keeps the end of its wait (`bounceUntil`). */
  bounceWait?: Int;
  /** Counted up by `sendRendered` in every order that queues mails into the mailbox, so that two
   * calls at the same moment cannot both queue the same key. Written only by the module. */
  queueSeq?: Int;
  /** The accounts and groups seated at the mailbox's room, on any of its seats `informed`,
   * `handler`, `responsible` and `owner`: derived by the kernel at every change of seating, written by
   * no one else (`attribute.derived`); the rights come with the seats. Weak: an account or group
   * named here can still be deleted. A frozen mailbox keeps its value. */
  @weak @seat("mailbox", ["informed", "handler", "responsible", "owner"]) readers?: Ref<Carrier, "readableMailboxes">[];
  /** The room of the mailbox; one room belongs to at most one mailbox. Set by `createMailbox` and `linkMailboxRoom`. */
  room?: Ref<Room, "roomMailbox", "0..1">;
  /** The ids of the rooms the mailbox lay in before `linkMailboxRoom` linked it to `room`, while
   * its mails may still lie there or their parts and images are not aligned yet. Written only by
   * the module: set when the mailbox is linked to another room, emptied when `linkMailboxRoom`
   * has gone through all its mails. Only mails in these rooms are taken out of them. */
  movedFrom?: string[];
}

/**
 * Kept for the stock: a letterhead of an earlier version. Letterheads are template series of the
 * module `tpl` now (of kind `letterhead`); `prepareStock` (phase `letterheads`) makes a series
 * of each with a published first edition, in the room `letterheads` below `tpl`, and records its
 * id in `convertedTo` (written only by the module, `checkLetterhead`; a letterhead with it is never
 * brought over again), and phase `letterheadDrafts` moves the drafts that point here to it. No profile
 * writes letterheads any more; a mail still built in one (sent, or failed and sent again) is
 * built as before. `html` is the frame of the HTML part with `{{ content }}`, `txt` that of the text
 * part; the files the frame names are `mail:LetterheadFile`. The hook `checkLetterhead` still
 * checks every write. A later version drops the type.
 */
@ns("mail")
export class Letterhead {
  @indexed name!: string;
  html!: string;
  txt?: string;
  description?: string;
  /** The id of the series of `tpl` the letterhead was brought over to (`prepareStock`). */
  @indexed convertedTo?: string;
}

/**
 * Kept for the stock: a file of a letterhead of an earlier version (an image, a stylesheet or a
 * font): the content is the file, `name` the name the frame uses for it. `prepareStock` makes it an
 * asset (`tpl:Asset`) of the first edition of the letterhead's series, by the same name.
 */
@ns("mail") @hasContent()
export class LetterheadFile {
  @partOf @inheritsRights letterhead!: Ref<Letterhead, "files">;
  name!: string;
}

/**
 * The mark of a template series of the module `tpl` (`tpl:Template`) of `kind` `other` that is a
 * letterhead, kept for series made before `tpl` 0.5.0-alpha.3: since then a series of `kind`
 * `letterhead` is a letterhead without it, and `prepareStock` makes series of that kind. A
 * letterhead is the frame a mail's text is put into when the message is built. Each published edition
 * of the series (`tpl:Edition`) holds the frame of the HTML part as its content, a template with
 * `{{ content }}` where the text goes; its asset named `letterhead.txt`, when there is one, is the
 * frame of the text part (also with `{{ content }}`; without it the text part is the text alone). A
 * frame takes no other values. Images, stylesheets and fonts the frame names are assets of the
 * edition (`tpl:Asset`, `role` `asset`), looked up by their `name`; they are embedded in the
 * message, a remote reference is refused (`mail.remote_image`), and SVG images are not supported.
 * The edition's technique (`engine`, `output`) is what `tpl` requires of every edition; no drone
 * renders a letterhead. Authors write the series and its editions with the rights of `tpl`
 * (`tpl:author`); `tpl:publish` makes an edition the one in force. The mark has no attributes and
 * goes only onto a series of kind `other` or `letterhead` (`mail:letterheadEditor`). Nobody but the
 * module takes it off (`checkLetterheadSeries`); a letterhead ends with `tpl:retire`, which stops
 * new drafts from pointing to it. A draft linked before is built in the series as long as the
 * sender reads it, it is still a letterhead (its kind, or kind `other` with the mark) and it has
 * an edition in force (or the edition the mail was built in). Deleting a series that carries the
 * mark needs `delete@tpl:Template` on it.
 */
// a clone of the template series is a plain series: the mark belongs to the original (only the
// module puts it on, `checkLetterheadSeries`); a series of kind `letterhead` is a letterhead
// without it
@ns("mail") @requires(Template) @noClone
export class LetterheadSeries {
}

/**
 * The state of the mails of one mailing sent from one mailbox: `mailing` is the mailing's id (a
 * plain value: the mailing module is optional, and the campaign never holds the mailing),
 * `queueMailbox` the mailbox's id, `slot` both (`<mailing>|<mailbox>`, unique: one campaign per
 * mailing and mailbox). It lies in the room of the mailbox and is never frozen. `sendRendered`
 * creates it with the first mails of the mailing from the mailbox (they point to it through
 * `campaignRef`) and queues no mail into a `cancelled` one. While it is `paused`, its waiting mails
 * do not move into the send window and the sending drone is not offered its mails
 * (`readyToSend`). `pauseCampaign`, `resumeCampaign` and `cancelCampaign` change it;
 * `deleteCampaign` deletes it once no open mail of it is left. Written only by the module
 * (`checkModuleOnly`).
 */
// never cloned (a mailing runs once; a new one is made for a new mailing)
@ns("mail") @noFreeze @notClonable
export class Campaign {
  @indexed mailing!: string;
  @indexed queueMailbox!: string;
  @unique @indexed slot!: string;
  paused?: boolean;
  cancelled?: boolean;
  /** Where `deleteCampaign` goes on in the mails that still point to the campaign: the last mail
   * a call looked at. Written only by the module. */
  unlinkAfter?: string;
}

/**
 * The key of the tenant the stock runs (`prepareStock`, `freezeStock`, `upgradeStock`) seal their
 * cursors with, so that a cursor naming an object the caller cannot read tells nothing about it.
 * Made by the lifecycle hook `setup` in its own order after asking first whether it can (when it
 * cannot, the activation goes on and the first sealed cursor makes it), in the module room `mail`;
 * read and written only by the module
 * (`checkModuleOnly`), never frozen. It also keeps where the schedule `freezeReady` goes on
 * (`freezeAfter`, the id of the last mail a run looked at; from 0.22.1).
 */
// never cloned (the tenant's key, one per tenant)
@ns("mail") @noFreeze @notClonable
export class CursorKey {
  key!: string;
  freezeAfter?: string;
}

/**
 * An e-mail, a document of `dms`. The content is the original message (`message/rfc822`, an `.eml`
 * file). Header data are kept raw (encoded words decoded, values on one line): `title` is the
 * subject (or "(no subject)"), `sender` the display name of the sender (or the address), `from` the
 * address; `to`, `cc`, `bcc` and `replyTo` hold bare addresses (no display names, groups listed
 * member by member); `recipients` are `to`, `cc` and `bcc` without duplicates; `inReplyTo` is the
 * first id of `In-Reply-To`, `references` holds all ids; `documentDate` is the day it was
 * sent, else the day it was received. `folder`, `folderUse` and `flags` are given by the importer; mails written here get `Drafts`, then `Sent`. `direction` says whether the mail was received or sent (`directionBy` where that came from). The texts come
 * from `dms:Document`: `txt` and
 * `html` are the bodies verbatim, `md` the best Markdown (from HTML, else the plain text; images link
 * to the files of the attachments); `dms` cuts the searchable text `mdplain` from `md`. `contentHash` is
 * the duplicate key (`mailv2:<hex>`); a mail already stored in another room is `duplicateOf` it.
 * A mail nested in another (`message/rfc822` part) is a mail of its own and part of its `carrier`;
 * it has no `contentHash`. Within the room of a mailbox the key is unique among mails: `import`
 * refuses a second mail with the same key (`mail.duplicate`). The key is not declared unique per
 * room, because a mail also lies in work rooms, where mails of several mailboxes meet. The `contentHash` of an
 * attachment is the hash of its file (`sha256:<hex>`) and does not count.
 *
 * A mail written here starts as a draft (`draft`): folder `Drafts`, `from` the sender address of
 * its mailbox, `sender` its display name (else the address), the text in `md`, no content and no `contentHash`. `send` builds the
 * message, stores it as the content with its header data and key, and queues the mail (folder
 * `Sent`); `sentAt` is set once the drone has reported it as sent. The text is Markdown; the message
 * has a text and an HTML part. A draft may point to a letterhead that frames it (`letterheadSeries`, a
 * template series of `tpl`); `send` builds the message in its edition in force, records the edition
 * in `letterheadEdition` and its name in `letterheadName`; the reference to the series goes once the
 * drone reports the mail sent (a failed mail keeps its frame). `sendRendered` (deprecated: `compose` with
 * `original`) queues mails rendered elsewhere directly (no draft, `prerendered`: stored finished); `campaign` then names the mailing they belong to,
 * `campaignRef` its `mail:Campaign` and `campaignKey` the item. Such mails are never rebuilt ("has an original, do not build"), and `archive` and `sentCopy` `false` give them no copy in the IMAP
 * sent folder and no archive PDF.
 *
 * Mails freeze last (since 0.16), by the module's schedule `freezeReady` (filter `readyToFreeze`):
 * a received mail (one carrying `mail:Imported`) once no work and no failure hangs at it or its
 * parts (`mail:CutRecord`, `mail:TnefOrder`, `mail:ArchiveOrder`, `mail:RecheckOrder`, failures of
 * other modules too); a sent one once its send log is closed (the wait for bounces, `bounceWait`
 * of its mailbox, is over, or every envelope recipient bounced) and its archive PDF is made or not
 * wanted. Until then a received or sent mail, and every mail of a campaign, is protected: only
 * the module changes its header data, content, texts, attachments, nested mails, links and the
 * flag `archive` (`checkMail`, `checkAttachment`); its folder, its flags on the server and the
 * attachable types stay free. Never frozen: drafts and mails whose sending failed; a received
 * mail freezes in every folder (`Trash` and `Drafts` too). Mails frozen by earlier versions stay
 * frozen.
 *
 * `archive` (missing counts as `true`; mails of a mailing `false`): before the mail freezes, the
 * archiving worker makes its archive PDF (`mail:ArchiveOrder`), which points to the mail
 * (`archiveCopies`, the newest counts). Archive PDFs of earlier versions stay parts of their mail
 * (`archivePdf`). Further places the same message was found are its `sources` (`addSource`).
 *
 * A mail stored from a stripped copy (an earlier importer's transition) is checked once against its
 * original (`mail:Recheck`, end `recheck`); when the original gives something else, a new mail is
 * stored from it that `replaces` the old one (the old mail's end `replacedBy`).
 */
@ns("mail") @hasContent("message/rfc822")
export class Mail extends Document {
  /** The subject as in the header. For a draft the views edit `title`, and `send` takes `title`. */
  @indexed subject?: string;
  @indexed from?: string;
  to?: string[];
  cc?: string[];
  bcc?: string[];
  replyTo?: string[];
  recipients?: string[];
  // a clone is a new message: it gets its own Message-ID and date when it is built, and takes over
  // no send or queue state, no campaign item and no letterhead it was built in (`@noClone`);
  // `receivedAt` is required, so it is not marked and comes over
  @indexed @noClone sentAt?: DateTime;
  @noClone dateAsWritten?: string;
  @indexed receivedAt!: DateTime;
  @indexed @noClone messageId?: string;
  inReplyTo?: string;
  references?: string[];
  contentType?: string;
  @indexed folder?: string;
  /** The special-use marker of the folder the mail was found in, as the server (RFC 6154) or the
   * mail program names it, given by the importer (`import`, `addSource`, which fills it in only
   * when missing). A fact about the folder, not a direction. Free like `folder`. */
  @indexed folderUse?: Enum<"inbox" | "sent" | "drafts" | "trash" | "junk" | "archives" | "all" | "templates" | "outbox">;
  /** Whether the mail was received (`in`) or sent or written here (`out`). Written only by the
   * module (`checkMail`): from the importer's `direction` when it gave one, `out` for every mail
   * the module writes, else from the heuristic over `folderUse`, `folder` and the sender (see
   * `directionBy`). Missing at mails stored before 0.27.0 until `upgradeStock` gives it. */
  @indexed direction?: Enum<"in" | "out">;
  /** Where `direction` came from: `importer` (given by the importer, which gives it only when it
   * knows it for certain), `module` (a mail written here), `heuristic` (guessed; an importer's
   * value replaces it). Written only by the module (`checkMail`). */
  directionBy?: Enum<"importer" | "module" | "heuristic">;
  flags?: string[];
  mailbox?: Ref<Mailbox, "mails">;
  /** Missing at received mails. A draft is `draft`, and stays `draft` while it carries an order to
   * send it (`mail:SendOrder`): since 0.16 the order and the send log (`mail:SendLog`) tell the
   * sending state, and a mail reported sent loses `sendStatus`. `queued`, `sent`, `failed` and
   * `cancelled` are what earlier versions wrote; `upgradeStock` turns their queue into orders. */
  @indexed sendStatus?: Enum<"draft" | "queued" | "sent" | "failed" | "cancelled">;
  /** When `send` of an earlier version queued the mail (since 0.16: `since` of its order). */
  @noClone queuedAt?: DateTime;
  /** After a `retry` report of a mail queued by an earlier version: the earliest time of the next
   * try (filter `readyToSendStock`; the kernel's waiting times serve orders). */
  @noClone retryAfter?: DateTime;
  /** Whether the archiving worker makes an archive PDF of the mail before it freezes (missing:
   * yes, but not for a mail of a mailing or rendered elsewhere). `import` takes it as `archive`,
   * mails of `sendRendered` get `false`, `compose` with a finished original takes it as `archive`
   * (with a campaign `false` unless given). Discarding the failure of the archive order sets it to
   * `false`. Written only by the module. */
  archive?: boolean;
  /** How often the sending drone reported on a mail queued by an earlier version (since 0.16 the
   * kernel counts the attempts of an order, the send log lists them). */
  @noClone sendAttempts?: Int;
  /** The last error the drone reported on a mail queued by an earlier version (since 0.16: the
   * entries of the send log); it stays until a report names another, and a `sent` report clears an earlier one it does not replace. */
  @noClone sendError?: string;
  /** The server's answer when it took a mail queued by an earlier version (since 0.16: the entry
   * of the send log); a `sent` report clears an earlier one it does not replace. */
  @noClone smtpResponse?: string;
  @partOf carrier?: Ref<Mail, "embedded">;
  /** At a draft made by `forward`: ids of objects sent along as files, read in the sender's
   * identity when the message is built: attachments of the forwarded mail (the same objects, not
   * copies), or the forwarded mail itself as the file `<subject>.eml`. */
  forwarded?: string[];
  /** Kept for the stock: the letterhead of an earlier version the message is built in, at a draft
   * (only there, `checkMail`) until `prepareStock` moves it to the letterhead's series. Removed once
   * the mail is sent. */
  letterhead?: Ref<Letterhead, "mails">;
  /** At a draft (only there, `checkMail`): the letterhead the message is built in, a template series
   * of `tpl` marked `mail:LetterheadSeries` with an edition in force that the writer reads (hook
   * `checkLetterheadSeries`). Removed once the mail is sent. */
  letterheadSeries?: Ref<Template, "letterheadMails", "0..n">;
  /** The edition (`tpl:Edition`) of the letterhead series the message was built in, linked by
   * `send` (only the module writes it). A mail built again (it failed) is built in the same edition
   * while it points to that series. It stays after sending: a published edition is frozen and never
   * changes. (`tpl` does not export its edition type to other modules, so the reference names any
   * object; only the module links it, to an edition it read.) */
  // a clone does not take the edition over (`checkMail` still refuses the clone of a mail built in
  // one: a second safeguard beside the marker)
  @noClone letterheadEdition?: Ref<AnyObject, "framedMails", "0..n">;
  /** The name of the letterhead the message was built in, written by `send`. */
  @noClone letterheadName?: string;
  /** The id of the mailing a mail queued by `sendRendered` belongs to (an id, not a reference: the
   * mailing module is optional). Written only by the module. */
  @indexed @noClone campaign?: string;
  /** The campaign of the mailing from the mail's mailbox (`mail:Campaign`), linked by
   * `sendRendered`; the link ends when the mail freezes (`campaign` keeps the mailing's id), so a
   * frozen mail never holds a campaign. Mails queued before 0.16 have only `campaign`. Linked only
   * by the module. */
  // a clone does not take the campaign over (`checkMail` still refuses the clone of a mail of a
  // campaign)
  @noClone campaignRef?: Ref<Campaign, "mails">;
  /** The `key` of the `sendRendered` item (the recipient row of the mailing): an item with a key
   * already queued in the room is not queued again. Written only by the module. */
  @indexed @noClone campaignKey?: string;
  /** Campaign and key (`<campaign>|<key>`, `|<key>` without campaign): `sendRendered` queues a key
   * once per mailbox room. Written only by the module. */
  @indexed @noClone campaignSlot?: string;
  /** Stored finished: the module never builds the message (`compose` with `original`,
   * `sendRendered`), "has an original, do not build"; it is sent as stored. Archive PDF and sent
   * copy are decided by `archive` and `sentCopy` alone. Written only by the module. */
  @noClone prerendered?: boolean;
  /** Whether the sending drone puts a copy into the IMAP sent folder (with the mailbox's
   * `appendSent`). Set by `compose` with a finished original (with a campaign false unless given,
   * else as `appendSent`); missing at other mails, where a mail rendered elsewhere gets none.
   * Written only by the module. */
  sentCopy?: boolean;
  /** A mail queued by an earlier version is in the send window of its mailbox (`true`) or waits
   * for a place (`false`); missing at mails queued before the window, which count as in it. Orders
   * have the kernel's window (`readyToSend`) instead. Written only by the module. */
  @noClone inWindow?: boolean;
  /** The id of the mailbox a mail stored finished (`compose` with `original`, `sendRendered`) is
   * sent from (and a mail queued by an earlier version waits in), so that the campaign operations
   * find the mails of a mailbox by a query; it says nothing about whether the module builds the
   * message (`prerendered` does). Written only by the module. */
  @indexed @noClone queueMailbox?: string;
  /** At a received top mail: `tnef` while a TNEF attachment of it (or of a nested mail) waits for
   * the unpacking worker. The mail freezes when it is cleared. Written only by the module. */
  @indexed @noClone waitsFor?: Enum<"tnef">;
  /** At a mail stored again from the original of a mail whose re-check found a difference: that
   * mail (which stays as it is, frozen). Written only by the module (`checkMail`). */
  // a clone of a mail that replaces another does not replace it too (a re-check stores such mails,
  // received ones, whose clone `checkMail` refuses anyway)
  @noClone replaces?: Ref<Mail, "replacedBy", "0..1">;
}

/**
 * The order to send a mail, attached to it while it waits for the sending drone (since 0.16; mails
 * queued by earlier versions carry `sendStatus` `queued` instead, until `upgradeStock` turns them
 * into orders). Attaching it is sending: `send` (and `sendRendered`) attach it as the module's
 * carrier after their checks; a sender may also attach it directly (only `resendIfUnclear` may be
 * given), and the module then builds the message and fills in the rest (`placeSendOrder`).
 * Only the module detaches it (`withdrawSending` takes the mail back; `checkModuleOnly` refuses
 * others), and the kernel when an administrator discards its failure in the failure list: the
 * module then records the outcome `failed` in the mail's `mail:SendLog`.
 *
 * It is work of the sending drone (`@retries(5)`): the drone finds it by the filters `needsSend`
 * and `readyToSend`, locks it by `write` on this type (profile `mail-smtp:dispatcher`) and reports each
 * attempt to the module (`beginAttempt`, `recordAttempt`); a temporary failure it reports to the
 * kernel (`fail`), which counts, lets the order wait, and after the fifth attaches
 * `mail:SendOrderFailure` (failure context `mail:send`). While it hangs the mail is neither
 * changed nor frozen (`@noFreeze`).
 * - `since`: when it was placed; with `bulk` the order of the send window of the mailbox (`lane`):
 *   single mails (`bulk` false) before the mails of a campaign, each by `since`.
 * - `lane`: the id of the mailbox the mail is sent from.
 * - `started`: the drone's note that it began an attempt (`beginAttempt`); every report takes it
 *   off. A drone that finds it without a journal of its own does not know whether the server took
 *   the mail, and reports `unclear`.
 * - `resendIfUnclear`: send again without asking when an attempt is unclear (for example a
 *   newsletter, where a second copy does no harm); set by whoever places the order.
 * - `unclearAt`: when an attempt was reported unclear and the order waits for a person
 *   (`resolveUnclear`); such an order is not offered to the drone and holds no place in the window.
 * Written only by the module (`checkModuleOnly`); the drone holds `write` on it only to lock it.
 */
@ns("mail") @requires(Mail) @noFreeze @retries(5) @failureContext("send")
export class SendOrder {
  @indexed since?: DateTime;
  bulk?: boolean;
  @indexed lane?: string;
  started?: Struct<{ attempt: Int; at: DateTime }>;
  /** `started.at` as a plain value, for filters (a Struct attribute is no filter path); written
   * and taken off with `started`. */
  @indexed startedAt?: DateTime;
  resendIfUnclear?: boolean;
  /** When this order sent again at once after an unclear attempt (`resendIfUnclear`): it does so
   * only once; a second unclear attempt waits for a person. */
  resentAt?: DateTime;
  @indexed unclearAt?: DateTime;
}

/**
 * What happened to the sending of a mail (since 0.16), attached to it with its first order and
 * kept: it freezes with the mail. Written only by the module (`checkModuleOnly`).
 * - `placedBy`, `placedAt`: who placed the last order, and when (a record, no right).
 * - `outcome`, `outcomeAt`: the outcome of the last order: `sent`, `failed`, `withdrawn`, or
 *   `unclear` while a person has to decide; cleared when the mail is placed again. `confirmedBy`:
 *   who decided that an unclear attempt went out (`resolveUnclear` with `sent`).
 * - `lastAttempt`: the number of the last attempt reported; numbers run on over every order of
 *   the mail, and `sendJob` hands out the next one.
 * - `entries`: one per attempt: its number, time, result (`sent`, `retry`, `failed`, `unclear`,
 *   `resent` for an unclear attempt sent again at once, `not_sent` for an attempt that ended
 *   before the mail was handed over, which the kernel does not count; a further one replaces a
 *   `not_sent` entry before it and counts `repeats`), the server's answer, the error id, a
 *   short message, the result of the copy in the sent folder, and the recipients the server
 *   refused (`rejected`, comma-separated), when it took the mail for the others.
 */
// A clone never takes over a send log (`checkMail` refuses the clone of a mail that has one as well).
@ns("mail") @noClone @requires(Mail)
export class SendLog {
  placedBy?: string;
  placedAt?: DateTime;
  @indexed outcome?: Enum<"sent" | "failed" | "withdrawn" | "unclear">;
  outcomeAt?: DateTime;
  confirmedBy?: string;
  lastAttempt?: Int;
  /** The attempt the drone last noted as begun (`beginAttempt`); later than `lastAttempt` while
   * it is not reported. */
  begun?: Struct<{ attempt: Int; at: DateTime }>;
  /** The recipients the server refused at the last attempt that it took the mail at. */
  rejected?: string[];
  entries?: Struct<{ attempt: Int; at: DateTime; result: Enum<"sent" | "retry" | "failed" | "unclear" | "resent" | "not_sent">; serverAnswer?: string; errorId?: string; message?: string; sentCopy?: Enum<"ok" | "failed" | "skipped">; rejected?: string; repeats?: Int }>[];
  /** Set when the mail is reported sent: until then the mail waits for bounces (`bounceWait` of
   * its mailbox); the log is closed and the mail may freeze after it. */
  @indexed bounceUntil?: DateTime;
  /** Set when every envelope recipient of the sent mail bounced: the log is closed before
   * `bounceUntil`. */
  @indexed bouncedAll?: boolean;
  /** When the last bounce of the open mail came in (filter `bounced`). */
  @indexed lastBounceAt?: DateTime;
  /** Delivery events reported while the mail is open (`recordDeliveryEvent`), the newest 200:
   * `kind` `bounce` or `complaint`, when, the recipient, where the event came from (`source`: `dsn`,
   * a delivery status notification imported, or the reporting module), the object reporting it
   * and the reporting account. With `source` `dsn` there is no `report` (the imported report is
   * the mail of the import's open order, which the event's transaction may not name); instead
   * `reportMessageId`, the report's own `Message-ID`, traces it (none when the report has none).
   * After the freeze the events are objects of their own (`mail:DeliveryEvent`). */
  events?: Struct<{ kind: Enum<"bounce" | "complaint">; at: DateTime; recipient?: string; source?: string; report?: string; reportMessageId?: string; reportedBy?: string }>[];
  /** How many bounces and complaints were reported while the mail was open (all, also those
   * `events` no longer keeps). */
  bounces?: Int;
  complaints?: Int;
  /** The envelope recipients of the mail that bounced, lower case. */
  bouncedRecipients?: string[];
}

/**
 * Where a received mail was first found, attached when it is imported (since 0.16; open mails of
 * earlier versions get it from `upgradeStock`, frozen ones never: their origin is read from the
 * stock rules of the filter `imported`). `importedVia` the way, the `origin` the importer gave
 * (free text, its name and version, or `import`, `imap`, `client`; `import` when it gave none),
 * `stock` for a mail of an earlier version, `recheck` for the replacement of a re-check; no right,
 * filter or branch depends on it; `importedAccount` the mailbox account, `importedPath`
 * the folder or file name, `importedAt` when. `incomplete` is set when an administrator discarded
 * the failure of the inbox work on it (cutting, unpacking TNEF, re-checking): the mail then freezes
 * as it is. It freezes with the mail. Written only by the module (`checkModuleOnly`).
 */
// A clone never takes over that a mail was received (`checkMail` refuses the clone of a received mail
// as well).
@ns("mail") @noClone @requires(Mail)
export class Imported {
  importedVia?: string;
  importedAccount?: string;
  importedPath?: string;
  @indexed importedAt?: DateTime;
  @indexed incomplete?: boolean;
  incompleteReason?: string;
}

/**
 * The order to make the archive PDF of an open mail, attached when a received mail is complete
 * (imported, cut, unpacked) and when a mail is reported sent, if its `archive` is not `false`. The
 * archiving worker finds it by `needsArchivePdf` and `readyToArchive`, locks it by `write` on this
 * type (profile `archiver`), takes the job (`archiveJob`) and stores the PDF (`storeArchivePdf`),
 * which detaches it; failed attempts it reports to the kernel (`fail`). Discarding its failure sets
 * `archive` of the mail to `false`. `since`: when it was attached. Written only by the module.
 */
@ns("mail") @requires(Mail) @noFreeze @retries(3) @failureContext("archive")
export class ArchiveOrder {
  @indexed since?: DateTime;
}

/**
 * The order to re-check an open mail stored from a stripped copy against its original, for the
 * cutting drone (`needsRecheck`, `readyToRecheck`; `recheckJob`, `recheckMail`; failed attempts
 * to the kernel). `since`: when it was attached. Every report ends it (a repeated report finds
 * no order, `mail.not_waiting`). Frozen mails are re-checked through `mail:Recheck` instead. Written only by the module.
 */
@ns("mail") @requires(Mail) @noFreeze @retries(3) @failureContext("inbox")
export class RecheckOrder {
  @indexed since?: DateTime;
}

/**
 * A bounce or complaint for a sent mail that came after the mail was frozen (before, it is an
 * entry of the mail's send log): it points to the mail (`mail`, the end at this object, so the
 * frozen mail is not written), lies in the room of the mail and is frozen when it is created.
 * `kind`, `at`, `recipient`, `source`, `report`, `reportMessageId` and `reportedBy` as in the send
 * log. Written only
 * by the module (`recordDeliveryEvent`).
 */
// never cloned (a record of the original mail)
@ns("mail") @notClonable
export class DeliveryEvent {
  mail?: Ref<Mail, "deliveryEvents">;
  @indexed kind!: Enum<"bounce" | "complaint">;
  at!: DateTime;
  recipient?: string;
  source?: string;
  report?: string;
  reportMessageId?: string;
  reportedBy?: string;
}

/**
 * Work on an uncut mail, attached to it while the cutting drone has to cut it: a mail the module
 * could not read or cut itself (larger than module code reads, beyond its limits, or unreadable)
 * is stored with only its original and this part, and the drone finds it by the filters
 * `needsCut` and `readyToCut` on this type. With the drone's last report the module detaches it and
 * settles the mail (its TNEF orders, else its archive order); the mail freezes later, by the
 * schedule `freezeReady`. Failed attempts the drone reports to the kernel (`fail`), which counts
 * them; discarding the failure marks the mail `incomplete` (`mail:Imported`). Written only by the module (`checkModuleOnly`); the drone holds
 * `write` on it only to lock the mail.
 * - `cutRound`: from 1; a restart or `retryCut` counts it up. `cutGroups`: groups reported in this
 *   round; `cutKey`: the idempotency key of the last one; `cutTotals`: as JSON text the totals of
 *   group 1 (`{parts, nested, groups}`) the last report is checked against, with what was stored.
 * - `cutTries`, `cutRetryAfter`, `cutError`, `cutStatus`: the try counting of earlier versions,
 *   no longer written (the kernel counts); `cutStatus` `failed` of earlier versions still holds a
 *   mail back until `retryCut`. `cutRestarts`: restarts without a finished cut (`failCut` with
 *   `restart`).
 * - `cutReceivedGiven`: whether the importer gave `receivedAt`; when not (`false`), the mail holds
 *   the time of its import and the cut replaces it by the date the drone reads. A record without
 *   it (stored by earlier versions) counts as given when the mail has `receivedAt`.
 * The names carry `cut` because filters of a mail name them alone (a filter at `mail:Mail` reaches
 * the attributes of an attachable type; a view path does not).
 */
@ns("mail") @requires(Mail) @noFreeze @retries(3) @failureContext("inbox")
export class CutRecord {
  cutRound!: Int;
  cutGroups?: Int;
  cutKey?: string;
  cutTotals?: string;
  @indexed cutTries?: Int;
  @indexed cutRetryAfter?: DateTime;
  cutError?: string;
  @indexed cutStatus?: Enum<"failed">;
  cutRestarts?: Int;
  cutReceivedGiven?: boolean;
}

/**
 * The one-time re-check of a mail stored from a stripped copy (the original without the bodies of
 * its large parts, which earlier importers sent with the large parts uploaded separately): the
 * cutting drone reads the real original once and reports whether it gives what was stored. An open
 * mail carries the order `mail:RecheckOrder` instead; a frozen mail takes no new part, so its
 * re-check is an object of its own beside the mail: it points to the mail (`mail`; the link is
 * held here, so the frozen mail is not written), lies in the mail's rooms and is never frozen.
 * `prepareStock` (phase `recheck`) or the first `recheckJob` on the frozen mail makes it.
 * - `status`: `open` while it waits for the drone (filters `needsRecheck`, `readyToRecheck`),
 *   `matches` or `differs` after its report (`checkedAt`), `failed` after the last try.
 * - `replacement`: on a difference, the new mail stored from the same original, uncut, for the
 *   cutting drone; it `replaces` the old one.
 * - `tries`, `retryAfter`, `error`: the try counting of earlier versions, no longer written (failed
 *   attempts go to the kernel, `fail`); `lastKey`: the idempotency key of the last report.
 * Written only by the module (`checkModuleOnly`); the drone holds `write` on it only to lock it.
 */
// never cloned (a job about the original mail)
@ns("mail") @noFreeze @notClonable @retries(3) @failureContext("inbox")
export class Recheck {
  mail?: Ref<Mail, "recheck", "0..1">;
  @indexed status!: Enum<"open" | "matches" | "differs" | "failed">;
  checkedAt?: DateTime;
  replacement?: Ref<Mail, "replacementFor", "0..1">;
  @indexed tries?: Int;
  @indexed retryAfter?: DateTime;
  error?: string;
  lastKey?: string;
}

/**
 * An attachment of a mail, a document of `dms`: content with its file name, texts, and links to
 * further objects through `concerns`. Inline parts (images in the HTML body) are attachments too,
 * with their `contentId` and `inline` set. It is part of its mail and is deleted with it, and it is
 * read and written with the rights the caller has on its mail (deleting or moving it alone still
 * needs a right on the attachment itself).
 */
@ns("mail")
export class MailAttachment extends Document {
  @partOf @inheritsRights mail!: Ref<Mail, "attachments">;
  @indexed contentId?: string;
  inline!: boolean;
  /** For a part unpacked from a TNEF attachment (`winmail.dat`, `addTnefParts`): that attachment. */
  fromTnef?: Ref<MailAttachment, "tnefParts">;
  /** At a TNEF attachment: `ok` or `skipped` when the unpacking worker is done, `partial` while it
   * is not (the attachment stays in `needsTnef`). */
  tnefStatus?: Enum<"ok" | "partial" | "skipped">;
  /** When the unpacking worker last stored parts (`addTnefParts`). */
  tnefAt?: DateTime;
  /** Failed tries of the unpacking worker in earlier versions; no longer written (the kernel counts
   * the attempts on `mail:TnefOrder`). */
  tnefTries?: Int;
  /** The last error the unpacking worker reported; cleared when parts are stored. */
  tnefError?: string;
  /** Earlier versions: the earliest time of the next try; no longer written. */
  tnefRetryAfter?: DateTime;
  /** The sha256 of the TNEF content the parts were unpacked from. */
  tnefFromSha256?: string;
  /** The worker's note on a `partial` or `skipped` unpacking (what is missing, or why). */
  tnefNote?: string;
  /** For a part unpacked from a TNEF attachment: how deep it lies (1 for a part of a TNEF attachment
   * of the mail, 2 for a part of such a part). A TNEF part at depth 2 is not unpacked again. */
  tnefDepth?: Int;
}

/**
 * The order to unpack a TNEF attachment (`winmail.dat`), attached to the attachment of a received
 * mail when it is imported or cut. The unpacking worker finds it by the filters `needsTnef` and
 * `readyToTnef`, locks it by `write` on this type (profile `tnefReader`), takes the job
 * (`tnefJob`), and stores the parts (`addTnefParts`), which detaches it; failed attempts it
 * reports to the kernel (`fail`). `since`: when it was attached. Written only by the module.
 */
@ns("mail") @requires(MailAttachment) @noFreeze @retries(3) @failureContext("inbox")
export class TnefOrder {
  @indexed since?: DateTime;
}

/**
 * The archive copy of a mail: one PDF/A file with the header, the body (inline images resolved) and
 * the list of attachments, made by an archiving worker from the mail's original. It is not a
 * document of `dms`, so document renderers leave it alone. It lies in the room of its mail and
 * points to it through `source`; it is read with the profiles that read archive PDFs in that room.
 * Archive PDFs stored by earlier versions are parts of their mail instead (`mail`). Exactly one of
 * the two is set (`checkArchivePdf`, `mail.bad_archive_ref`). Only the module writes it
 * (`storeArchivePdf`, `attachArchivePdf`, `import` with `archivePdf`, `archiveJob` for a frozen
 * mail), and freezes it with its PDF. `tool`, `toolVersion`, `pdfA` (the PDF/A level) and `pages`
 * are what the worker reports. `fromSha256` is the hash of the original it was made from;
 * `warnings` name what could not be shown (for example an inline image that no part holds).
 */
// never cloned (the archive copy of the original mail)
@ns("mail") @hasContent("application/pdf") @notClonable @retries(3) @failureContext("archive")
export class ArchivePdf {
  /** Archive PDFs stored by earlier versions: part of the mail. */
  @partOf @inheritsRights mail?: Ref<Mail, "archivePdf", "0..1">;
  /** The mail the PDF was made from. */
  source?: Ref<Mail, "archiveCopies">;
  tool?: string;
  toolVersion?: string;
  pdfA?: string;
  pages?: Int;
  fromSha256?: string;
  warnings?: string[];
  /** For the archive PDF of a mail frozen before it was made (stock): `open` while it waits for
   * the archiving worker (`needsArchiveStock`; the worker locks `write` on it and reports failed
   * attempts on it to the kernel), `done` once its PDF is stored. Missing at PDFs stored at once. */
  @indexed state?: Enum<"open" | "done">;
}

/**
 * A draft frozen for the drafts folder of its mailbox: the message as it will lie there (with
 * `Bcc` and `X-I3cm-Deposit-Id`) is the content; `target` the canonical JSON of where it goes
 * (mailbox, `server`, `account`, `access`, `credentialRef`, `folder`, `uidValidity`, `flags`; over a
 * mailbox connection `connection`, `generation` and `address` instead of `credentialRef`);
 * `fingerprint` the sha256 over both. `depositPreview` makes it (`preview`), an account that
 * may write the draft confirms it (`confirmDeposit`: `confirmed`, `confirmedBy` the account id, `confirmedAt`), `deposit` queues it
 * (`queued`), and the depositing drone notes right before its append that it begins (`begun`,
 * `beginDeposit`) and reports `deposited` (with `uid`, `uidValidity`, `folder`, `depositedAt`),
 * `failed` (nothing was written) or `unclear` (an append was begun and the drone cannot tell
 * whether the draft lies in the folder: the deposit ends and a person decides; a late `deposited`
 * still settles it); `retryAfter` after a `retry` report, `depositAttempts` the reports so
 * far, `depositError` the last `{class, code}`, `pendingSince` the first `retry` of class `pending`. Part of its mail and in its room, at most one per
 * mail; written only by the module (no profile but the carrier's writes it, the drone through
 * `beginDeposit` and `deposited`).
 */
// never cloned (a delivery of the original mail)
@ns("mail") @hasContent("message/rfc822") @notClonable
export class Deposit {
  @partOf mail!: Ref<Mail, "deposit", "0..1">;
  depositStatus!: Enum<"preview" | "confirmed" | "queued" | "deposited" | "failed" | "unclear">;
  fingerprint!: string;
  target!: string;
  access!: Enum<"imap-password" | "imap-oauth" | "graph" | "davmail">;
  depositId!: string;
  messageId!: string;
  previewAt?: DateTime;
  confirmedBy?: string;
  confirmedAt?: DateTime;
  queuedAt?: DateTime;
  depositAttempts?: Int;
  retryAfter?: DateTime;
  pendingSince?: DateTime;
  /** The drone's note that it begins to append (`beginDeposit`), right before its `APPEND`. A
   * `failed` report or a `retry` with `written: false` takes it off; a `retry` without it keeps
   * it, and a deposit whose attempts run out with it ends `unclear`. A holder that finds it in
   * `depositJob` searches the folder and never appends. */
  begun?: Struct<{ at: DateTime }>;
  depositError?: string;
  folder?: string;
  uid?: Int;
  uidValidity?: Int;
  @indexed depositedAt?: DateTime;
  /** The name of the letterhead the deposited message was built in. */
  letterheadName?: string;
  /** The way module that deposits it (`mail-imap-proposal` for a mailbox reached over IMAP or
   * DavMail); `depositPreview` sets it from `access`. A queued deposit lies in the work room of its
   * way (`mail-work/imap-proposal`). Not part of the fingerprint. */
  @indexed way?: string;
}

/**
 * The work of the archiving worker on one frozen mail of earlier versions (`source`). Since 0.16
 * nothing makes it: `upgradeStock` (and the schedule `convertStock`) turn each open one into a
 * `mail:ArchivePdf` with `state` `open` and delete it. Written only by the module.
 */
// never cloned (a job about the original mail)
@ns("mail") @notClonable
export class ArchiveTask {
  source?: Ref<Mail, "archiveTask", "0..1">;
  @indexed status!: Enum<"open" | "failed">;
  tries?: Int;
  error?: string;
  retryAfter?: DateTime;
}

/**
 * A further place a stored mail was found (`addSource`): `origin` how, as the importer names it:
 * free text (1 to 200 characters), its name and version, recommended `<program> <version> /
 * <tool> <version>` (for example `Thunderbird 153.9.0 / i3cm-thunderbird 0.1.96`), or one of the
 * words of earlier versions (`imap` a fetching drone, `import` an import of files, `client` a mail
 * client, `send` sent here, `deposit` deposited into a drafts folder); nothing depends on it. A
 * source is a place: `account` and `path` tell it apart, not `origin`.
 * `account` the mailbox account or import profile, `path` the folder or file, `at` when it was
 * recorded. It lies in the room of its mail and points to it, so it is added to a frozen mail as
 * well. `direction` is what the importer said of the mail's direction at this place;
 * `directionConflict` is set when it contradicts the direction the mail keeps (given by an importer
 * before, or known to the module): the mail keeps its value, and the source is the finding.
 * Written only by the module (`checkModuleOnly`).
 */
// never cloned (a place the original message was found)
@ns("mail") @notClonable
export class Source {
  mail?: Ref<Mail, "sources">;
  @indexed origin!: string;
  @indexed account!: string;
  path?: string;
  at!: DateTime;
  direction?: Enum<"in" | "out">;
  directionConflict?: boolean;
}

/**
 * Marker of the work rooms: nobody creates objects of this type. A drone or worker holds `create`
 * on it in its work room, and the operations that record its reports ask for that right at the
 * object reported on (`create@mail:Report`), which lies in the work room while it waits. Other
 * accounts that may write the object (a drafter) do not hold it.
 */
@ns("mail")
export class Report { note?: string; }

/**
 * Marker for own mailboxes: nobody creates objects of this type. Whoever holds `create` on it at the
 * module room `mail` (profile `mailboxUser`) may make a mailbox of their own with
 * `createOwnMailbox`.
 */
@ns("mail")
export class OwnMailbox { note?: string; }

/**
 * Marker for sending: nobody creates objects of this type (`checkModuleOnly`). Whoever holds `create` on it at the room
 * of a mailbox (profile `sender`) may send from that mailbox: `send`, `cancelSend`, and
 * `sendRendered` without a mailing ask for `create@mail:SendRight` there. A drafter who may write
 * a draft does not hold it.
 */
@ns("mail")
export class SendRight { note?: string; }

/**
 * Marker for the carrier of the mailing module: nobody creates objects of this type
 * (`checkModuleOnly`). Whoever holds `create` on it at the room of a mail of a campaign may still
 * change that mail before it is sent (`checkMail`, `checkAttachment`); everybody else may only
 * delete it while it is unsent.
 */
@ns("mail")
export class CampaignWrite { note?: string; }

/**
 * Marker for delivery reports: nobody creates objects of this type (`checkModuleOnly`). Whoever
 * holds `create` on it at a sent mail (profile `deliveryReporter`, which a reporting drone or
 * module includes) may report its bounces and complaints (`recordDeliveryEvent`).
 */
@ns("mail")
export class DeliveryReport { note?: string; }
