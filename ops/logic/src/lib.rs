//! Operations of the mail module, written against a small `Host` trait so that they can be tested
//! without the kernel. The component (`mail-ops`) implements `Host` on the kernel's connection.
//!
//! * `import` reads an RFC 822 message and stores, in one order, the mail (header data, original,
//!   texts), its attachments and nested mails; a mail already stored in the same room is refused,
//!   one stored in another room becomes the original the new mail points to.
//! * `createMailbox` creates a room for a mailbox and the mailbox in it. Every mailbox is an
//!   inbound channel of `dms` (`channel`): created with its `dms:Channel` part and adopted by `dms`.
//!   The room is of the room kind `mail:mailbox`: its seats give the rights at the mailbox, and
//!   `readers` is derived from them by the kernel.
//! * `reply` returns a reply draft for a mail; it reads only. `forward` stores a draft forwarding a
//!   mail, with its attachments (or the mail itself) referenced, not copied.
//! * `compose` builds a finished message without storing it. Every message the module writes is
//!   built in one place (`send::build_message`, on `i3cm_text::compose`): the Markdown text becomes
//!   a text and an HTML part, optionally framed by a letterhead: a template series of the module
//!   `tpl` marked `mail:LetterheadSeries` (checked by the hook `checkLetterheadSeries`), or a
//!   `mail:Letterhead` of an earlier version, kept for the stock.
//!   With `original` it builds nothing and stores a finished message unchanged (`original`).
//! * `sendRendered` queues mails rendered elsewhere (a mailing), one per item, for the sending drone.
//!   The mails of one mailing from one mailbox share a `mail:Campaign` (`campaign`), which
//!   `pauseCampaign`, `resumeCampaign`, `cancelCampaign` and `deleteCampaign` steer.
//! * `archiveJob` and `storeArchivePdf` hand a mail to the archiving worker and store its PDF/A
//!   copy as `mail:ArchivePdf` (`attachArchivePdf` and `import` take one made elsewhere).
//! * `inbox`: received and sent mails stay open until their work is done (`mail:Imported`, the
//!   orders of the inbox and the archive) and are frozen by the schedule `freezeReady`;
//!   `recordDeliveryEvent` records bounces and complaints.
//! * `draft` and `send` prepare a mail for sending and place it as a finished message: `send`
//!   attaches the order `mail:SendOrder`. `order`: `sendJob`, `beginAttempt` and `recordAttempt`
//!   hand it to the sending drone and record each attempt in the mail's `mail:SendLog`;
//!   `withdrawSending` and `resolveUnclear` are for people, `upgradeStock` turns what earlier
//!   versions queued into orders; `sent` still records reports on mails earlier versions queued.
//!   The module itself never sends.
//! * `work`: the work rooms of drones and workers, mails in the rooms of their mailboxes, the
//!   lifecycle hook `setup`, `prepareStock` for what earlier versions stored, and the checks of
//!   reports. `cancelSend` takes a queued mail out of the queue.
//! * `depositPreview`, `confirmDeposit`, `deposit`, `depositJob`, `beginDeposit`, `deposited` and
//!   `draftsFolderFound` put a draft, confirmed by an account that may write it, into the drafts
//!   folder of its mailbox through a drone; the module itself never talks IMAP. `createConnectionMailbox` makes the
//!   mailbox of a mailbox connection for the drone that reaches it.
//!
//! Errors are JSON strings made by `error`, with an HTTP `status`; errors of the kernel are passed
//! on unchanged.

pub mod archive;
pub mod campaign;
pub mod channel;
pub mod cursor;
// the reading code lives in the crate mail-read; its modules keep their paths here
pub use mail_read::{clean, dsn as dsn_read, hash, html, parse, stored};
pub mod cut;
pub mod deposit;
pub mod direction;
pub mod dsn;
pub mod forward;
pub mod freeze;
pub mod guard;
pub mod import;
pub mod inbox;
pub mod letterhead;
pub mod mailbox;
pub mod order;
pub mod original;
pub mod protect;
pub mod recheck;
pub mod release;
pub mod relocate;
pub mod rendered;
pub mod reply;
pub mod scope;
pub mod seats;
pub mod send;
pub mod source;
pub mod tnef;
pub mod tx;
pub mod uncut;
pub mod window;
pub mod work;

use serde_json::{Value, json};

pub use archive::{
    archive_job, attach_archive_pdf, check_archive_pdf, check_module_only, store_archive_pdf,
};
pub use campaign::{delete_campaign, pause_campaign, resume_campaign};
pub use deposit::{
    begin_deposit, check_deposit, confirm_deposit, deposit, deposit_job, deposit_preview,
    deposited, drafts_folder_found, end_deposits,
};
pub use forward::{check_forwarded, forward};
pub use freeze::freeze_stock;
pub use guard::check_mail;
pub use import::import;
pub use inbox::{freeze_ready, on_order_detached, record_delivery_event};
pub use letterhead::{check_letterhead, check_letterhead_series};
pub use mailbox::{
    check_mailbox_room, create_connection_mailbox, create_mailbox, create_own_mailbox,
    drop_mailbox_room, link_mailbox_room,
};
pub use order::{
    begin_attempt, check_sending, convert_stock, on_send_order_detached, place_send_order,
    record_attempt, resolve_unclear, send_job, upgrade_sending, upgrade_stock, withdraw_sending,
};
pub use recheck::{recheck_job, recheck_mail};
pub use release::release_references;
pub use rendered::{cancel_campaign, send_rendered};
pub use reply::{reply, reply_subject};
pub use send::{cancel_send, compose, draft, send, sent};
pub use source::add_source;
pub use tnef::{add_tnef_parts, check_attachment, tnef_job};
pub use window::fill_window;
pub use work::{follow_mailbox, place_work, prepare_stock, settle_clone, setup};

pub const MAIL: &str = "mail:Mail";
pub const ATTACHMENT: &str = "mail:MailAttachment";
pub const MAILBOX: &str = "mail:Mailbox";
pub const DOCUMENT: &str = "dms:Document";
pub const ROOM: &str = "base:Room";
/// The folder part of a coincident structure: a room of a room kind with `folder` is created with
/// it in the same create.
pub const FOLDER: &str = "base:Folder";
/// The room kind of the room of every mailbox (`roomKinds` in `module.ts`), with the seats
/// `informed`, `handler`, `responsible` and `owner`.
pub const ROOM_KIND: &str = "mail:mailbox";
pub const ASSIGNMENT: &str = "base:Assignment";
pub const ARCHIVE: &str = "mail:ArchivePdf";
pub const ARCHIVE_TASK: &str = "mail:ArchiveTask";
pub const SOURCE: &str = "mail:Source";
/// The work on an uncut mail for the cutting drone, a part attached to the mail.
pub const CUT_RECORD: &str = "mail:CutRecord";
/// The one-time re-check of a mail stored from a stripped copy, an object beside the mail.
pub const RECHECK: &str = "mail:Recheck";
/// The state of a mailing's mails from one mailbox (paused, cancelled), an object in its room.
pub const CAMPAIGN: &str = "mail:Campaign";
pub const DEPOSIT: &str = "mail:Deposit";
pub const LETTERHEAD: &str = "mail:Letterhead";
pub const LETTERHEAD_FILE: &str = "mail:LetterheadFile";
/// The mark of a template series of `tpl` that is a letterhead.
pub const LETTERHEAD_SERIES: &str = "mail:LetterheadSeries";
/// The types of the module `tpl` a letterhead is kept in.
pub const TPL_TEMPLATE: &str = "tpl:Template";
pub const TPL_EDITION: &str = "tpl:Edition";
pub const TPL_ASSET: &str = "tpl:Asset";
pub const TPL_RETIRED: &str = "tpl:Retired";

pub const LINK_ATTACHMENT: &str = "mail:MailAttachment.mail";
pub const LINK_CARRIER: &str = "mail:Mail.carrier";
pub const LINK_MAILBOX: &str = "mail:Mail.mailbox";
pub const LINK_MAILBOX_ROOM: &str = "mail:Mailbox.room";
pub const LINK_DUPLICATE: &str = "dms:Document.duplicateOf";
pub const LINK_PARENT: &str = "base:Room.parent";
pub const LINK_HOLDER: &str = "base:Assignment.holder";
pub const LINK_ARCHIVE: &str = "mail:ArchivePdf.mail";
pub const LINK_ARCHIVE_SOURCE: &str = "mail:ArchivePdf.source";
pub const LINK_TASK_SOURCE: &str = "mail:ArchiveTask.source";
pub const LINK_SOURCE_MAIL: &str = "mail:Source.mail";
pub const LINK_FROM_TNEF: &str = "mail:MailAttachment.fromTnef";
pub const LINK_DEPOSIT: &str = "mail:Deposit.mail";
pub const LINK_LETTERHEAD: &str = "mail:Mail.letterhead";
pub const LINK_LETTERHEAD_SERIES: &str = "mail:Mail.letterheadSeries";
pub const LINK_LETTERHEAD_EDITION: &str = "mail:Mail.letterheadEdition";
pub const LINK_TPL_EDITION_TEMPLATE: &str = "tpl:Edition.template";
pub const LINK_TPL_ASSET_EDITION: &str = "tpl:Asset.edition";
pub const LINK_RECHECK_MAIL: &str = "mail:Recheck.mail";
pub const LINK_RECHECK_REPLACEMENT: &str = "mail:Recheck.replacement";
pub const LINK_REPLACES: &str = "mail:Mail.replaces";
pub const LINK_CAMPAIGN: &str = "mail:Mail.campaignRef";

/// The local name of an object an order creates, made unique by `key` (the id of the object it
/// belongs to), so that names read in logs tell the objects apart. Between orders the names are
/// kept apart by `scope`, which the component applies to every order.
pub(crate) fn local_name(kind: &str, key: &str) -> String {
    format!("{kind}:{key}")
}

pub const TEXT_TXT: &str = "dms:txt";
pub const TEXT_HTML: &str = "dms:html";
pub const TEXT_MD: &str = "dms:md";

/// What the operations need from the kernel. Everything acts in the caller's identity, so the
/// kernel checks every read and write against the caller's rights, except the methods named
/// `…_as_system`, `is_system` and `system_account`, which act as (or ask about) the module's
/// carrier `system`, and `order_as_owner`, which acts as the carrier `owner`; carriers read as
/// well as write (`sendJob`, for one, reads the room of the mailbox as the carrier). The kernel
/// lets an operation impersonate a carrier only when `module.ts` declares it with `impersonates`
/// for that carrier; a test checks that every operation whose code can reach these methods does.
pub trait Host {
    /// One object as the kernel's object view (`parts` with attributes per type, `references`).
    fn get(&self, id: &str) -> Result<Value, String>;
    /// Objects of a type the caller can read; `filter` as in the kernel's `query` (attribute values,
    /// or `where` with `after` and `limit`, answered as `{items, next}`).
    fn query(&self, type_: &str, filter: &Value) -> Result<Value, String>;
    /// Apply operations in the open order; returns `{local name: id}`.
    fn order(&self, ops: &Value) -> Result<Value, String>;
    /// Apply operations in the open order as the carrier `system`.
    fn order_as_system(&self, ops: &Value) -> Result<Value, String>;
    /// Apply operations in the open order as the carrier `owner`, which only seats the caller on
    /// the seat `owner` of their own mailbox (`createOwnMailbox`).
    fn order_as_owner(&self, _ops: &Value) -> Result<Value, String> {
        Err(error(
            "mail.bad_params",
            "this host cannot act as the carrier owner",
            json!({ "hint": "run the operation in the kernel" }),
        ))
    }
    /// The ids at reference end `end` of object `id`, read as the carrier `system`, from `offset`,
    /// at most `limit` (1 to 500): for an end `get` lists in `referencesTruncated` (it names at
    /// most 100 per end). The default reads the end from `get_as_system`.
    fn ends_as_system(
        &self,
        id: &str,
        end: &str,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<String>, String> {
        let v = self.get_as_system(id)?;
        Ok(crate::freeze::refs(&v, end)
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect())
    }
    /// `get` as the carrier `system` (for checks that must not depend on what the caller can read).
    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        Err(error(
            "mail.bad_params",
            "this host cannot read as the carrier",
            json!({ "id": id, "hint": "run the operation in the kernel" }),
        ))
    }
    /// `query` as the carrier `system`.
    fn query_as_system(&self, _type: &str, _filter: &Value) -> Result<Value, String> {
        Err(error(
            "mail.bad_params",
            "this host cannot read as the carrier",
            json!({ "hint": "run the operation in the kernel" }),
        ))
    }
    /// Whether the kernel offers upload handles to module code (`upload`, `put_upload`).
    fn uploads(&self) -> bool {
        false
    }
    /// The bytes behind an upload handle of the caller.
    fn upload(&self, _handle: &str) -> Result<Vec<u8>, String> {
        Err(no_uploads())
    }
    /// Stores bytes as a new upload handle of the caller, to be used in this order (media type and
    /// file name go with the `content` operation that assigns it).
    fn put_upload(
        &self,
        _data: &[u8],
        _media_type: &str,
        _filename: &str,
    ) -> Result<String, String> {
        Err(no_uploads())
    }
    /// `put_upload` as the carrier `system`, for bytes an order of the carrier assigns.
    fn put_upload_as_system(
        &self,
        data: &[u8],
        media_type: &str,
        filename: &str,
    ) -> Result<String, String> {
        self.put_upload(data, media_type, filename)
    }
    /// A new pickup ticket for the content of object `id` (the caller reads it), to attach the same
    /// content to another object, of any size.
    fn content_ticket(&self, id: &str) -> Result<String, String> {
        Err(error(
            "mail.bad_params",
            "this host cannot hand out tickets",
            json!({ "id": id, "hint": "run the operation in the kernel" }),
        ))
    }
    /// `content_ticket` as the carrier `system`.
    fn content_ticket_as_system(&self, id: &str) -> Result<String, String> {
        self.content_ticket(id)
    }
    /// The content of an object the caller can read (its bytes).
    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        Err(error(
            "mail.bad_params",
            "this host cannot read contents",
            json!({ "id": id, "hint": "run the operation in the kernel" }),
        ))
    }
    /// `content` as the carrier `system`.
    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String> {
        self.content(id)
    }
    /// One text of an object the caller can read, by text type (for example `dms:md`).
    fn text(&self, id: &str, _text_type: &str) -> Result<String, String> {
        Err(error(
            "mail.bad_params",
            "this host cannot read texts",
            json!({ "id": id, "hint": "run the operation in the kernel" }),
        ))
    }
    /// `text` as the carrier `system`.
    fn text_as_system(&self, id: &str, text_type: &str) -> Result<String, String> {
        self.text(id, text_type)
    }
    /// Calls an operation of another module (`ns:op`) as the module's carrier, in the same order.
    fn call_as_system(&self, op: &str, _params: &Value) -> Result<Value, String> {
        Err(error(
            "mail.no_call",
            "this kernel does not let module code call operations",
            json!({ "op": op, "hint": "run the module on a kernel that offers calls" }),
        ))
    }
    /// Calls an operation of another module (`ns:op`) in the caller's identity, in the same order
    /// (for example `dms:mayIngest`, which answers for the caller).
    fn call(&self, op: &str, _params: &Value) -> Result<Value, String> {
        Err(error(
            "mail.no_call",
            "this kernel does not let module code call operations",
            json!({ "op": op, "hint": "run the module on a kernel that offers calls" }),
        ))
    }
    /// Whether `op` of another module may be called (a failed call aborts the whole order).
    fn offers(&self, _op: &str) -> bool {
        false
    }
    /// Whether the caller may now do `art` (for example `write@mail:Mail`) at the object.
    fn may(&self, _id: &str, _art: &str) -> Result<bool, String> {
        Ok(false)
    }
    /// `may` as the carrier `system` (for example whether it may freeze a mail it is about to
    /// freeze).
    fn may_as_system(&self, _id: &str, _art: &str) -> Result<bool, String> {
        Ok(false)
    }
    /// The caller's account (the identity the operation runs in).
    fn me(&self) -> Result<String, String> {
        Err(error(
            "mail.bad_params",
            "this host does not name the caller",
            json!({ "hint": "run the operation in the kernel" }),
        ))
    }
    /// Whether the operation runs as the module's carrier `system`: a hook in phase `before` or
    /// `after` of an operation the module wrote as the carrier. Hooks in phase `commit` run in the
    /// identity of whoever started the whole order, also for operations the module wrote as the
    /// carrier, so there it does not tell the module's own orders apart.
    fn is_system(&self) -> Result<bool, String> {
        Ok(false)
    }
    /// The account of the module's carrier `system` (the `created_by` of objects it creates).
    fn system_account(&self) -> Result<String, String> {
        Err(error(
            "mail.bad_params",
            "this host does not name the carrier",
            json!({ "hint": "run the operation in the kernel" }),
        ))
    }
    /// The current time.
    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
    }
    /// The rooms of this module as `{name: id}`.
    fn rooms(&self) -> Result<Value, String> {
        Err(error(
            "mail.bad_params",
            "this kernel does not name the module rooms",
            json!({ "hint": "give parent (the id of the room)" }),
        ))
    }
    /// Whether the kernel offers explicit transactions to module code (WIT 0.13.0): the methods
    /// `…_transaction_as_system` below. Without them `tx::alone` writes in the open order.
    fn transactions(&self) -> bool {
        false
    }
    /// Opens an explicit transaction of the carrier `system` for this module (`request` as
    /// `POST /v1/transactions`: `ttl`, `expect`); answers the transaction (`id`, `state`, …). It
    /// runs beside the open order: its errors never abort the request.
    fn begin_transaction_as_system(&self, _request: &Value) -> Result<Value, String> {
        Err(tx::not_offered())
    }
    /// Applies `order` (`{ops, expectVersions?}`) as a request of transaction `tx` of the carrier;
    /// returns `{local name: id}`. A refusal that is no temporary conflict aborts the transaction.
    fn order_in_transaction_as_system(&self, _tx: &str, _order: &Value) -> Result<Value, String> {
        Err(tx::not_offered())
    }
    /// Ends transaction `tx` of the carrier (`request`: `expect`, `dry_run`); what it commits
    /// stays committed when the open order fails later. A failed end aborts the transaction,
    /// except `order.retry` (it stays open: end again).
    fn end_transaction_as_system(&self, _tx: &str, _request: &Value) -> Result<Value, String> {
        Err(tx::not_offered())
    }
    /// Throws transaction `tx` of the carrier away.
    fn rollback_transaction_as_system(&self, _tx: &str) -> Result<Value, String> {
        Err(tx::not_offered())
    }
    /// Reports a failed attempt of processing work on object `id` as the carrier (`request` as
    /// `POST /v1/objects/{id}/fail`: `type`, `message`, `final`, `tool`, `toolVersion`, `log`),
    /// counted at once beside the open order; its errors never abort the request. An object the
    /// open order wrote is refused (`failure.written_in_order`): report before writing it.
    fn fail_as_system(&self, _id: &str, _request: &Value) -> Result<Value, String> {
        Err(tx::not_offered())
    }
    /// What would stand in the way of deleting `ids` in the open order, as the carrier `system`
    /// reads it (kernel 0.13.0-beta.1, `blockers`): `{blockers: [{object, type, field, target,
    /// transaction?}], total, more_hidden, …}`, the live references from outside that point at
    /// what would be deleted. Read-only: the order goes on unchanged, also when the answer is an
    /// error. An id the open order deleted already is not deleted again; an empty list answers
    /// what the order's own deletes leave in the way. A host that cannot ask knows of nothing in
    /// the way (the kernel still refuses the order at its end, `object.referenced`).
    fn blockers_as_system(&self, _ids: &[String]) -> Result<Value, String> {
        Ok(json!({ "blockers": [], "total": 0, "more_hidden": false }))
    }
    /// The seats carrier `carrier` (an account or a group) holds, itself or through its groups
    /// (`via`, the group of its own it holds the seat through), in the rooms the carrier `system`
    /// reads (kernel feature `seats`, `seats-of`): `{seats: [{room, seat, kind, via?}]}`.
    fn seats_of_as_system(&self, _carrier: &str) -> Result<Value, String> {
        Err(error(
            "mail.bad_params",
            "this host does not know seats",
            json!({ "hint": "run the module on a kernel with the feature seats" }),
        ))
    }
    /// The seats of room `room` (only `seat` when given) with their direct holders, read as the
    /// carrier `system` (kernel feature `seats`, `seat-holders`): `{seats: [{name, holders: [{id,
    /// type}]}]}`; a room without a kind has none.
    fn seat_holders_as_system(&self, _room: &str, _seat: Option<&str>) -> Result<Value, String> {
        Err(error(
            "mail.bad_params",
            "this host does not know seats",
            json!({ "hint": "run the module on a kernel with the feature seats" }),
        ))
    }
    /// The protection of room `room` against writing, read in the caller's identity (kernel
    /// feature `host-room-protection`, `room-protection`): `{id, protected, protectedAt,
    /// protectedBy, _may: {protect}}`, `protectedBy` the nearest protected room on its path, `null`
    /// when it is not protected. A room the caller neither reads nor may protect is
    /// `room.unknown`. Asked only after a check of the module refused a write, to tell a protected
    /// room from a missing right (`protect::refusal`).
    fn room_protection(&self, room: &str) -> Result<Value, String> {
        Err(error(
            "room.unknown",
            "this host does not know protected rooms",
            json!({ "room": room }),
        ))
    }
    /// `room_protection` read as the carrier `system`, which holds `protect` on the module's own
    /// rooms: for the work rooms, which a drone reporting there need not read.
    fn room_protection_as_system(&self, room: &str) -> Result<Value, String> {
        Err(error(
            "room.unknown",
            "this host does not know protected rooms",
            json!({ "room": room }),
        ))
    }
}

/// Kernels from 0.12 call an upload's pickup ticket `ticket`: wherever an operation takes `upload`
/// (the original of `import`, the PDF of `storeArchivePdf`, the parts of `addTnefParts`, the
/// attachments of `draft`), it takes `ticket` as well. This copies every `ticket` to `upload` in
/// the parameters, at any depth, unless the same object gives both (then `upload` counts).
pub fn tickets_as_uploads(v: &mut Value) {
    match v {
        Value::Object(o) => {
            if !o.contains_key("upload")
                && let Some(t) = o.get("ticket").filter(|t| t.is_string()).cloned()
            {
                o.insert("upload".into(), t);
            }
            for (_, x) in o.iter_mut() {
                tickets_as_uploads(x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(tickets_as_uploads),
        _ => {}
    }
}

fn no_uploads() -> String {
    error(
        "mail.upload",
        "this kernel does not offer upload handles to module code",
        json!({ "hint": "send the original as base64" }),
    )
}

/// The HTTP status of an error of this module: conflicts 409, missing objects 404, input that is
/// well-formed but cannot be processed 422, everything else 400 (the kernel passes on no other).
pub fn status(id: &str) -> u16 {
    match id {
        "mail.duplicate"
        | "mail.ambiguous_mailbox"
        | "mail.mailbox_exists"
        | "mail.own_mailbox_unseated"
        | "mail.not_a_draft"
        | "mail.not_queued"
        | "mail.not_waiting"
        | "mail.content_changed"
        | "mail.attachment_changed"
        | "mail.room_shared"
        | "mail.deposit_busy"
        | "mail.preview_stale"
        | "mail.not_confirmed"
        | "mail.not_deposit_queued"
        | "mail.connection_not_ready"
        | "mail.deposit_queued"
        | "mail.not_frozen"
        | "mail.not_failed"
        | "mail.campaign_not_released"
        | "mail.campaign_cancelled"
        | "mail.campaign_paused"
        | "mail.campaign_busy"
        | "mail.campaign_in_use"
        | "mail.not_cut"
        | "mail.cut_failed"
        | "mail.cut_out_of_order"
        | "mail.cut_stale_round"
        | "mail.recheck_failed"
        | "mail.mailbox_retired"
        | "mail.stale_attempt"
        | "mail.failure_open"
        | "mail.send_started"
        | "mail.send_unclear"
        | "mail.not_unclear"
        | "mail.already_sent"
        | "mail.header_mismatch"
        | "dms.channel_paused"
        | "dms.channel_retired"
        | "mail.report_to_kernel"
        | "mail.too_many_restarts"
        | "mail.not_sent"
        | "mail.imported"
        | "mail.no_progress"
        | "mail.room_unknown"
        | "mail.not_clonable"
        | "mail.cut_blocked" => 409,
        "mail.not_a_mailbox"
        | "mail.not_a_mail"
        | "mail.not_dispatcher"
        | "mail.not_readable"
        | "mail.not_archiver"
        | "mail.not_mailbox_admin"
        | "mail.room_unreadable"
        | "mail.not_tnef_worker"
        | "mail.not_depositor"
        | "mail.not_importer"
        | "rights.denied"
        | "mail.connection_unavailable"
        | "mail.forward_unreadable"
        | "mail.not_sender"
        | "mail.not_campaign_dispatcher"
        | "mail.not_cutter" => 404,
        // as the kernel: a write into a room protected against writing (kernel 0.13.0-beta.6)
        "room.protected" => 403,
        "mail.too_large"
        | "mail.no_content"
        | "mail.not_a_pdf"
        | "mail.no_room_of_its_own"
        | "mail.too_many_mailboxes"
        | "mail.no_attach"
        | "mail.not_tnef"
        | "mail.tnef_fields"
        | "mail.attachment_fixed"
        | "mail.no_drafts_folder"
        | "mail.folder_mismatch"
        | "mail.deposit_fixed"
        | "mail.connection_mismatch"
        | "mail.connection_unplaced"
        | "mail.mailbox_access"
        | "mail.connection_fixed"
        | "mail.no_smtp"
        | "mail.no_deposit_way"
        | "mail.bad_parent"
        | "mail.cannot_freeze"
        | "mail.bad_archive_ref"
        | "mail.module_only"
        | "mail.cut_incomplete"
        | "mail.cut_too_large"
        | "mail.part_mismatch"
        | "mail.send_log_missing"
        | "mail.room_kind" => 422,
        // the key of the sealed cursors cannot be made or read now: call again later
        "mail.no_random" | "mail.no_cursor_key" => 503,
        _ => 400,
    }
}

/// A module error as the kernel expects it: JSON with `error_id`, `description`, `params`, `hint`
/// (the next step; also kept in `params.hint` for older kernels) and `status`.
pub fn error(id: &str, description: &str, params: Value) -> String {
    let mut e = json!({ "error_id": id, "description": description, "params": params, "status": status(id) });
    if let Some(h) = e["params"].get("hint").cloned() {
        e["hint"] = h;
    }
    e.to_string()
}

/// An object view read in module code, with an object the open order deleted read as gone. From
/// kernel 0.13.0-beta.2, `get` in the order that deleted an object answers it as it was before the
/// order, marked `"deleted": true`; earlier kernels answered `object.not_found`. The module's checks
/// and hooks ask whether an object still stands, so such an answer becomes `object.not_found`
/// (404) here, as before; every other answer comes back unchanged. The host of the component reads
/// every `get` through this.
pub fn gone(view: Value, id: &str) -> Result<Value, String> {
    if view.get("deleted").and_then(Value::as_bool) == Some(true) {
        let e = json!({ "error_id": "object.not_found", "description": "the object was deleted in this order",
            "params": { "id": id, "deleted": true }, "status": 404 });
        return Err(e.to_string());
    }
    Ok(view)
}

#[cfg(test)]
mod tests;
