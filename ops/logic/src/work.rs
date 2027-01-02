//! Rooms and placements. Rights act at rooms, so what a drone or worker has to do lies in a work
//! room of its own in addition to its mailbox room, and a mail lies in the room of its mailbox:
//!
//! * `placeWork` (filter hooks): a mail in `reportable` lies in `mail-work/smtp`, one in
//!   `needsArchivePdf` in `mail-work/archive`, a TNEF attachment of a received or sent mail in
//!   `needsTnef` in `mail-work/tnef`, a queued deposit in the work room of its `way`, and a mailbox
//!   the depositing drone reaches (`reachedOverImap`) in `mail-work/imap-proposal`; leaving the
//!   filter takes it out again.
//! * `followMailbox` (hook on linking the end `mailbox` of a mail): the mail lies in the room of
//!   its mailbox, out of the module room and, when an existing mail is relinked, out of the rooms of
//!   other mailboxes. An unlink moves nothing: a mail without a mailbox stays where it lies.
//! * Reports of drones and workers (`sent`, `deposited`, `draftsFolderFound`, `addTnefParts`,
//!   `failTnef`, `storeArchivePdf`, `failArchivePdf`) are taken only for an object that lies in the
//!   work room (`mail.not_waiting` otherwise) and from a caller who may create the marker type
//!   `mail:Report` in that work room, which it holds there only. A drafter who may write the object
//!   does not hold the marker. `may` is asked at the work room (see `report`). A TNEF report is
//!   also refused to a caller who holds the marker at the mail itself.
//! * `setup` (lifecycle hooks `activate` and `upgrade`) does no work over the stock and calls no
//!   other module; it only says whether `prepareStock` has work left.
//! * `prepareStock {limit?, after?}` brings what earlier versions stored into these rooms, in
//!   batches: call it again with `after` = `next` until `next` is null.

use serde_json::{Map, Value, json};

use crate::import::{items, part};
use crate::{DEPOSIT, Host, MAIL, MAILBOX, error};

pub const MODULE_ROOM: &str = "mail";
pub const PRIVATE_ROOM: &str = "mail-private";
pub const WORK_SMTP: &str = "mail-work/smtp";
pub const WORK_DEPOSIT: &str = "mail-work/imap-proposal";
pub const WORK_TNEF: &str = "mail-work/tnef";
pub const WORK_ARCHIVE: &str = "mail-work/archive";
pub const WORK_ROOMS: [&str; 4] = [WORK_SMTP, WORK_DEPOSIT, WORK_TNEF, WORK_ARCHIVE];

/// The marker type of the work rooms: a drone or worker holds `create` on it in its work room.
pub const REPORT: &str = "mail:Report";
/// What `may` is asked at the work room of the object reported on.
pub(crate) const MAY_REPORT: &str = "create@mail:Report";

/// The way module that deposits drafts over IMAP or DavMail.
pub const DEPOSIT_WAY: &str = "mail-imap-proposal";

/// Most items `prepareStock` handles in one call, and its default.
pub const STOCK_MAX: usize = 200;
pub const STOCK_DEFAULT: usize = 50;
/// Most levels `within` climbs the room tree.
const MAX_DEPTH: usize = 32;

/// The id of a room of the module.
pub fn room_id(host: &dyn Host, name: &str) -> Result<String, String> {
    host.rooms()?
        .get(name)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.no_room",
                "a room of the module is not known",
                json!({ "room": name, "hint": "let the operator sync the module: its rooms are made then" }),
            )
        })
}

/// The way of a mailbox reached as `access` (none: an IMAP password); none for `graph`, and from
/// 0.23.0 none for `imap-oauth`, which no way module deposits over. Whether a mailbox reached with
/// an IMAP password may be deposited in is a switch of the mailbox (`deposit::deposit_refusal`).
pub fn way_for_access(access: Option<&str>) -> Option<&'static str> {
    match access {
        None | Some("imap-password" | "davmail") => Some(DEPOSIT_WAY),
        _ => None,
    }
}

/// The work room of a way.
pub fn way_room(way: &str) -> Option<&'static str> {
    (way == DEPOSIT_WAY).then_some(WORK_DEPOSIT)
}

/// The rooms an object lies in, as its view names them (`rooms`, else `room`).
pub fn rooms_of(view: &Value) -> Vec<String> {
    let listed: Vec<String> = view
        .get("rooms")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    if !listed.is_empty() {
        return listed;
    }
    view.get("room")
        .and_then(Value::as_str)
        .map(|r| vec![r.to_string()])
        .unwrap_or_default()
}

/// The ids of the work rooms the kernel names (none when it names no module rooms).
pub(crate) fn work_ids(host: &dyn Host) -> Vec<String> {
    let Ok(rooms) = host.rooms() else {
        return vec![];
    };
    WORK_ROOMS
        .iter()
        .filter_map(|w| rooms.get(*w).and_then(Value::as_str).map(String::from))
        .collect()
}

/// The room of a mailbox or a mail, apart from the work rooms: for a mailbox the room it points to
/// (`room`), for a mail the room of its mailbox; otherwise (no such link) the first room it lies in
/// that is not a work room.
pub fn home_room(host: &dyn Host, view: &Value) -> Option<String> {
    if let Some(r) = refs(view, "room").into_iter().next() {
        return Some(r);
    }
    if part(view, MAIL).is_some()
        && let Some(mb) = refs(view, "mailbox").into_iter().next()
        && let Some((r, _)) = mailbox_room(host, &mb)
    {
        return Some(r);
    }
    let work = work_ids(host);
    rooms_of(view).into_iter().find(|r| !work.contains(r))
}

pub fn lies_in(view: &Value, room: &str) -> bool {
    rooms_of(view).iter().any(|r| r == room)
}

fn refs(view: &Value, end: &str) -> Vec<String> {
    view.get("references")
        .and_then(|r| r.get(end))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn attr<'a>(view: &'a Value, t: &str, k: &str) -> Option<&'a str> {
    part(view, t)
        .and_then(|a| a.get(k))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// What a report check found.
#[derive(Debug, PartialEq, Eq)]
pub enum Report {
    /// The object lies in the work room and the caller holds the room's marker.
    Ok,
    /// The object does not lie in the work room: nothing waits for a report.
    NotWaiting,
    /// The object waits, but not for the caller.
    Denied,
}

/// Whether the caller may report on `id` as the drone or worker of the work room `room`. The
/// placement is read as the carrier, so it does not depend on what the caller reads. The marker
/// is asked at the work room itself: the kernel answers a `create` at a room as an order creating
/// there would, also when the caller cannot read the room (a drone or worker assigned without a
/// room). Asked at the object it would mean a create like that object, in each of its rooms and as
/// a part of its whole, which a part (a deposit, an attachment) never passes.
pub fn report(host: &dyn Host, id: &str, room: &str) -> Result<Report, String> {
    let rid = room_id(host, room)?;
    let view = host.get_as_system(id)?;
    if !lies_in(&view, &rid) {
        return Ok(Report::NotWaiting);
    }
    if host.may(&rid, MAY_REPORT)? {
        return Ok(Report::Ok);
    }
    // a protection of the work room (or a room above it) takes the marker away: the kernel's
    // `room.protected` reaches the drone, not a refusal of the module; only a drone that reads
    // the object learns of it (else the answer would tell that the id lies in the work room)
    if host.get(id).is_ok()
        && let Some(e) = crate::protect::refusal_at_work_room(host, &rid, id, MAY_REPORT)
    {
        return Err(e);
    }
    Ok(Report::Denied)
}

/// Whether the caller holds the marker of the work room `room` (see `report`), whatever lies there:
/// for a late report on an object that has left the work room.
pub fn may_report(host: &dyn Host, room: &str) -> Result<bool, String> {
    let rid = room_id(host, room)?;
    host.may(&rid, MAY_REPORT)
}

/// The refusal of a report on an object that does not lie in the work room.
pub fn not_waiting(id: &str, room: &str) -> String {
    error(
        "mail.not_waiting",
        "nothing waits for this report",
        json!({ "id": id, "room": room, "hint": "nothing to report: the work was reported already or was never handed out" }),
    )
}

/// Whether `room` is `ancestor` or lies below it, read as the carrier. A room the carrier cannot
/// read, or a chain deeper than 32 rooms, counts as outside.
pub fn within(host: &dyn Host, room: &str, ancestor: &str) -> Result<bool, String> {
    let mut at = room.to_string();
    for _ in 0..MAX_DEPTH {
        if at == ancestor {
            return Ok(true);
        }
        let Ok(view) = host.get_as_system(&at) else {
            return Ok(false);
        };
        match refs(&view, "parent").into_iter().next() {
            Some(p) => at = p,
            None => return Ok(false),
        }
    }
    Ok(false)
}

/// The room of a mailbox the caller has read (`view`, the caller's view): what the mailbox points
/// to at `room`, read as the carrier, since the kernel hides a room from a caller without an
/// assignment in it; else what the caller's view shows.
pub(crate) fn mailbox_home(host: &dyn Host, id: &str, view: &Value) -> Option<String> {
    mailbox_room(host, id)
        .map(|(r, _)| r)
        .or_else(|| home_room(host, view))
}

/// Whether the caller may create (`art`, `create@…`) in a room the mailbox's mails go to. Asked at
/// the rooms, not at the mailbox: since WIT 0.10 `may(<mailbox>, "create@…")` means a create
/// beside the mailbox, in every room it lies in of its own, the work rooms included, where no
/// person holds rights. The room is the one the mailbox points to (`room`, read as the carrier),
/// else the room it lies in apart from the work rooms (the module room its mails would go to); the
/// rooms are that room, and `mail-private` for a mailbox of a mailbox connection, whose room lies
/// below the connection's room, outside the module's rooms (its mails are created in `mail-private`
/// and placed in its room; its channel names `mail-private` alone, see `channel::ingest_rooms`).
/// The caller may create when it may at any of them: a fetcher holds its rights in `mail-private`
/// only, the sender of a person's own mailbox may hold the marker at its room. A mailbox the carrier cannot
/// read, or that lies in no such room, gives `false`. Asked at a room, `may` answers as an order
/// creating there would, also when the caller cannot read the room.
pub fn may_create_at_mailbox(host: &dyn Host, mailbox: &str, art: &str) -> Result<bool, String> {
    let Ok(view) = host.get_as_system(mailbox) else {
        return Ok(false);
    };
    let Some(room) = home_room(host, &view) else {
        return Ok(false);
    };
    let mut rooms = vec![room.clone()];
    if crate::channel::of_connection(&view)
        && let Ok(private) = room_id(host, PRIVATE_ROOM)
        && private != room
    {
        rooms.push(private);
    }
    for r in rooms {
        if host.may(&r, art)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The room a mailbox points to, read as the carrier.
pub(crate) fn mailbox_room(host: &dyn Host, mailbox: &str) -> Option<(String, bool)> {
    let view = host.get_as_system(mailbox).ok()?;
    let room = refs(&view, "room").into_iter().next()?;
    Some((room, attr(&view, MAILBOX, "connection").is_some()))
}

/// The work room an object of a filter belongs to.
fn work_room_of(host: &dyn Host, filter: &str, view: &Value) -> Option<&'static str> {
    match filter {
        "reportable" | "sendWork" => Some(WORK_SMTP),
        "reachedOverImap" => Some(WORK_DEPOSIT),
        "needsDeposit" => attr(view, DEPOSIT, "way").and_then(way_room),
        _ => {
            let _ = host;
            None
        }
    }
}

/// Whether an object leaving `filter` still matches another filter of the same work room, so that
/// it stays there: `mail-work/smtp` holds the mails with an order (`sendWork`) and the mails queued
/// by earlier versions the drone may report on (`reportable`).
fn held_by_another(filter: &str, view: &Value) -> bool {
    match filter {
        "reportable" => crate::order::order_of(view)
            .is_some_and(|o| o.get("lane").is_some_and(|l| !l.is_null())),
        "sendWork" => {
            let a = crate::import::part(view, MAIL);
            let status = a.and_then(|a| a.get("sendStatus")).and_then(Value::as_str);
            let in_window =
                a.and_then(|a| a.get("inWindow")).and_then(Value::as_bool) != Some(false);
            matches!(status, Some("queued") | Some("cancelled")) && in_window
        }
        _ => false,
    }
}

/// `placeWork` (filter hook, `enter` and `leave`): see the module documentation.
pub fn place_work(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let Some(id) = params.get("id").and_then(Value::as_str) else {
        return Ok(json!({}));
    };
    if params.get("deleted").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({}));
    }
    let filter = params
        .get("filter")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim_start_matches('@');
    let filter = filter.strip_prefix("mail:").unwrap_or(filter);
    let Ok(view) = host.get_as_system(id) else {
        return Ok(json!({}));
    };
    let Some(room) = work_room_of(host, filter, &view) else {
        return Ok(json!({}));
    };
    let rid = room_id(host, room)?;
    let lies = lies_in(&view, &rid);
    let op = match params.get("on").and_then(Value::as_str) {
        Some("enter") if !lies => json!({ "op": "place", "id": id, "room": rid }),
        Some("leave") if lies && !held_by_another(filter, &view) => {
            json!({ "op": "remove", "id": id, "room": rid })
        }
        _ => return Ok(json!({})),
    };
    host.order_as_system(&json!([op]))?;
    Ok(json!({ "id": id, "room": room, "op": op["op"] }))
}

/// The operations that put a mail into the room of its mailbox `mailbox`. A mail of a connection's
/// mailbox (`private`) lies in `mail-private` as well and not in `mail`; any other mail leaves
/// `mail` and `mail-private` for its mailbox's room. A nested mail lies where its carrier lies and
/// is only placed. Attachments are parts of their mail and follow it.
pub(crate) fn follow_ops(
    host: &dyn Host,
    mail: &str,
    view: &Value,
    room: &str,
    private: bool,
) -> Result<Vec<Value>, String> {
    let mut ops = vec![];
    if !lies_in(view, room) {
        ops.push(json!({ "op": "place", "id": mail, "room": room }));
    }
    if !refs(view, "carrier").is_empty() {
        return Ok(ops);
    }
    let module = room_id(host, MODULE_ROOM)?;
    let private_room = room_id(host, PRIVATE_ROOM)?;
    if private && !lies_in(view, &private_room) {
        ops.push(json!({ "op": "place", "id": mail, "room": private_room }));
    }
    let mut gone = vec![module];
    if !private {
        gone.push(private_room);
    }
    for r in gone {
        if r != room && lies_in(view, &r) {
            ops.push(json!({ "op": "remove", "id": mail, "room": r }));
        }
    }
    Ok(ops)
}

/// `followMailbox` (hook after a link at the end `mailbox` of a mail): a linked mail is put into the
/// room of its mailbox and taken out of the module room. A `link` naming an existing mail by its id
/// (also one with `replace: true`) also takes it out of the rooms of other mailboxes it still lies in: the room of
/// the mailbox an `unlink` earlier in the order (or in an earlier order) ended. An unlink moves
/// nothing: the kernel's hooks cannot tell whether a later operation of the same order links the
/// mail again, and moving it out at once would hide a draft from a drafter who reads only the
/// mailbox rooms before the order links it. A mail without a mailbox stays where it lies.
pub fn follow_mailbox(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("on").and_then(Value::as_str) != Some("link") {
        return Ok(json!({}));
    }
    let (Some(mail), Some(mailbox)) = (
        params.get("id").and_then(Value::as_str),
        params.get("other").and_then(Value::as_str),
    ) else {
        return Ok(json!({}));
    };
    let Ok(view) = host.get_as_system(mail) else {
        return Ok(json!({}));
    };
    let Some((room, private)) = mailbox_room(host, mailbox) else {
        return Ok(json!({}));
    };
    let mut ops = follow_ops(host, mail, &view, &room, private)?;
    if relinked(params, mail) && refs(&view, "carrier").is_empty() {
        ops.extend(leave_other_mailboxes(host, mail, &view, &room));
    }
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(ops.clone()))?;
        align_rooms(host, mail)?;
    }
    Ok(json!({ "mail": mail, "ops": ops.len() }))
}

/// Whether the hook runs for a `link` operation that names the mail by its id: a mail that existed
/// before the order is relinked. Not for a mail created in the same order and named by its local
/// name (an import or a draft into a room the caller chose), nor for the links the kernel makes
/// for a new object (a clone: `op` is its `create`); the rooms such a mail was created in stay.
fn relinked(params: &Value, mail: &str) -> bool {
    let Some(op) = params.get("op") else {
        return false;
    };
    op.get("op").and_then(Value::as_str) == Some("link")
        && (op.get("from").and_then(Value::as_str) == Some(mail)
            || op.get("id").and_then(Value::as_str) == Some(mail))
}

/// The removes that take a mail (`view`) out of the rooms of mailboxes other than its own: rooms
/// of the kind `mail:mailbox` or that a mailbox points to, apart from `room` (the room of the
/// mailbox just linked), the rooms of the mailboxes it points to, the work rooms and the module's
/// rooms (`follow_ops` handles those).
fn leave_other_mailboxes(host: &dyn Host, mail: &str, view: &Value, room: &str) -> Vec<Value> {
    let mut keep: Vec<String> = vec![room.to_string()];
    for mb in refs(view, "mailbox") {
        if let Some((r, _)) = mailbox_room(host, &mb) {
            keep.push(r);
        }
    }
    keep.extend(work_ids(host));
    for name in [MODULE_ROOM, PRIVATE_ROOM] {
        if let Ok(r) = room_id(host, name) {
            keep.push(r);
        }
    }
    let mut ops = vec![];
    for r in rooms_of(view) {
        if keep.contains(&r) {
            continue;
        }
        let Ok(rv) = host.get_as_system(&r) else {
            continue;
        };
        if crate::mailbox::kind_of(&rv).as_deref() == Some(crate::ROOM_KIND)
            || !refs(&rv, "roomMailbox").is_empty()
        {
            ops.push(json!({ "op": "remove", "id": mail, "room": r }));
        }
    }
    ops
}

/// `settleClone` (hook after the create of a mail or a mail attachment, carrier): for a clone
/// (`clonedFrom`) only. The kernel makes the clone's top object first and its parts after it, each
/// running its own hooks, so every object settles itself:
/// - a cloned top mail is a new draft: it lies in the room of its mailbox as a draft created there
///   does after `followMailbox` (placed there, out of `mail` and, unless of a mailbox connection,
///   `mail-private`; a room the clone operation chose stays, as at a create; from kernel
///   0.13.0-beta.5 `followMailbox` runs for the clone's link at `mailbox` too, and whichever runs
///   second finds the mail in place), and was received
///   now: `receivedAt` and `documentDate` are set to the time of the clone, also when the clone
///   operation gave them (`receivedAt` is required, so no marker leaves it out);
/// - a nested mail gets the times and lies in the rooms of its carrier;
/// - an attachment lies in the rooms of its mail (the loose objects of `dms` follow it).
///
/// Writes nothing when everything is in place already.
pub fn settle_clone(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (Some(id), Some(_)) = (
        params.get("id").and_then(Value::as_str),
        crate::guard::cloned_from(params),
    ) else {
        return Ok(json!({}));
    };
    let Ok(view) = host.get_as_system(id) else {
        return Ok(json!({}));
    };
    let mut ops = vec![];
    let mut placed = 0;
    if let Some(attrs) = part(&view, MAIL) {
        let now = host.now();
        let (at, day) = (crate::archive::stamp(now), crate::parse::day(now));
        if attrs.get("receivedAt").and_then(Value::as_str) != Some(at.as_str())
            || attrs.get("documentDate").and_then(Value::as_str) != Some(day.as_str())
        {
            ops.push(json!({ "op": "update", "id": id, "types": { MAIL: { "receivedAt": at, "documentDate": day } } }));
        }
        let moves = match refs(&view, "carrier").into_iter().next() {
            Some(carrier) => follow_whole(host, id, &view, &carrier)?,
            None => match refs(&view, "mailbox").into_iter().next() {
                Some(mb) => match mailbox_room(host, &mb) {
                    Some((room, private)) => follow_ops(host, id, &view, &room, private)?,
                    None => vec![],
                },
                None => vec![],
            },
        };
        placed = moves.len();
        ops.extend(moves);
    } else if part(&view, crate::ATTACHMENT).is_some()
        && let Some(mail) = refs(&view, "mail").into_iter().next()
    {
        let moves = follow_whole(host, id, &view, &mail)?;
        placed = moves.len();
        ops.extend(moves);
    }
    if ops.is_empty() {
        return Ok(json!({}));
    }
    host.order_as_system(&Value::Array(ops))?;
    if placed > 0 {
        if part(&view, MAIL).is_some() {
            align_rooms(host, id)?;
        } else {
            align_ids(host, &[id.to_string()])?;
        }
    }
    Ok(json!({ "id": id, "placed": placed }))
}

/// The operations that put a part of a clone (`id`, read as `view`) into the rooms of its whole
/// (`whole`, read as the carrier): placed in each room of the whole it does not lie in (work rooms
/// aside). It is only placed, as a nested mail is at `followMailbox`: the kernel's view does not
/// show which placements are a part's own, and a wrong remove would abort the order.
fn follow_whole(
    host: &dyn Host,
    id: &str,
    view: &Value,
    whole: &str,
) -> Result<Vec<Value>, String> {
    let Ok(w) = host.get_as_system(whole) else {
        return Ok(vec![]);
    };
    let work = work_ids(host);
    let mut ops = vec![];
    for r in rooms_of(&w) {
        if !work.contains(&r) && !lies_in(view, &r) {
            ops.push(json!({ "op": "place", "id": id, "room": r }));
        }
    }
    Ok(ops)
}

/// The room alignment of `dms`: the loose objects of attachments (page images, unpacked parts)
/// follow the rooms of their attachment.
pub const ALIGN_ROOMS: &str = "dms:alignRooms";
/// Most attachment ids per call of the room alignment.
const ALIGN_BATCH: usize = 50;
/// Most repeated calls for one batch while the alignment answers `more`.
const MAX_ALIGN: usize = 10;
/// How deep embedded mails are followed for their attachments.
const ALIGN_DEPTH: usize = 4;

/// The attachments of a mail and of its embedded mails down to `ALIGN_DEPTH` levels, read as the
/// carrier.
fn attachments_deep(host: &dyn Host, mail: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut level = vec![mail.to_string()];
    for _ in 0..=ALIGN_DEPTH {
        let mut next = vec![];
        for m in &level {
            let Ok(v) = host.get_as_system(m) else {
                continue;
            };
            for a in refs(&v, "attachments") {
                if !out.contains(&a) {
                    out.push(a);
                }
            }
            next.extend(refs(&v, "embedded"));
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    out
}

/// After the module moved a mail: lets `dms` align the rooms of the loose objects of the mail's
/// attachments (also those of embedded mails), as the carrier, 50 ids per call; while a call
/// answers `more`, the next call takes its `next` unchanged as parameters, at most `MAX_ALIGN`
/// calls per batch (a safety limit: loose objects left then stay in the old rooms until a later
/// `dms:alignRooms` for the attachment heals them). A `dms` without the
/// operation (`dms.unknown_operation`) has nothing to align. The call is made only where the
/// kernel offers it (`Host::offers`): a failed call would abort the whole order.
pub fn align_rooms(host: &dyn Host, mail: &str) -> Result<(), String> {
    if !host.offers(ALIGN_ROOMS) {
        return Ok(());
    }
    align_ids(host, &attachments_deep(host, mail))
}

/// Lets `dms` align the rooms of the loose objects of documents `ids` (`dms:alignRooms`, as the
/// carrier), as `align_rooms` does (a write-protected document is left unaligned, see
/// `align_within`, on every path): 50 ids per call, each call repeated with its `next` (passed
/// unchanged) while it answers `more`, at most `MAX_ALIGN` times. Nothing to do without ids, or
/// where the kernel does not offer the operation.
pub fn align_ids(host: &dyn Host, ids: &[String]) -> Result<(), String> {
    align_within(host, ids, None).map(|_| ())
}

/// As `align_ids`, but only while `budget` (when given) is not spent: a batch is begun, and a call
/// repeated with its `next`, only then. Returns the ids left unaligned (the batch the budget ran
/// out in, and every batch after it, and the write-protected ones, which it does not hand to
/// `dms`); none without a budget and protection.
pub fn align_within(
    host: &dyn Host,
    ids: &[String],
    budget: Option<&Budget>,
) -> Result<Vec<String>, String> {
    if ids.is_empty() || !host.offers(ALIGN_ROOMS) {
        return Ok(vec![]);
    }
    // a write-protected document (kernel 0.13.0-beta.7, `protectedBy`) is not handed to `dms`,
    // whose refusal would abort the call: it counts as left unaligned, for a later alignment once
    // the protection is lifted
    let (ids, held): (Vec<String>, Vec<String>) = ids.iter().cloned().partition(|id| {
        host.get_as_system(id)
            .map(|v| crate::protect::protected_by(&v).is_none())
            .unwrap_or(true)
    });
    let mut left = align_batches(host, &ids, budget)?;
    left.extend(held);
    Ok(left)
}

/// The batches of `align_within` for documents none of which is write-protected.
fn align_batches(
    host: &dyn Host,
    ids: &[String],
    budget: Option<&Budget>,
) -> Result<Vec<String>, String> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let spent = || budget.is_some_and(|b| b.spent(host));
    for (i, batch) in ids.chunks(ALIGN_BATCH).enumerate() {
        if spent() {
            return Ok(ids[i * ALIGN_BATCH..].to_vec());
        }
        let mut params = json!({ "ids": batch });
        for n in 0..MAX_ALIGN {
            if n > 0 && spent() {
                return Ok(ids[i * ALIGN_BATCH..].to_vec());
            }
            match host.call_as_system(ALIGN_ROOMS, &params) {
                Ok(v) if v.get("more").and_then(Value::as_bool) == Some(true) => {
                    // a `more` without `next` would only repeat the same call
                    match v.get("next") {
                        Some(n) if n.is_object() => params = n.clone(),
                        _ => break,
                    }
                }
                Ok(_) => break,
                Err(e)
                    if crate::mailbox::error_id(&e).as_deref() == Some("dms.unknown_operation") =>
                {
                    return Ok(vec![]);
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(vec![])
}

/// How long an operation over the stock (`setup`, `prepareStock`, `freezeStock`) works on its
/// objects before it stops and answers with what is left (`more`, `next`): well below the
/// kernel's limit of 10 s per call, whose end would abort all of it.
pub const BUDGET_MS: i64 = 4000;

/// The deadline of module code: the kernel ends a call after 10 s.
pub const MODULE_DEADLINE_MS: i64 = 10_000;

/// The time budget of one call over the stock.
pub struct Budget {
    start: chrono::DateTime<chrono::Utc>,
    ms: i64,
}

impl Budget {
    pub fn start(host: &dyn Host) -> Budget {
        Budget::start_with(host, BUDGET_MS)
    }

    pub fn start_with(host: &dyn Host, ms: i64) -> Budget {
        Budget {
            start: host.now(),
            ms,
        }
    }

    /// Whether the budget is spent (a clock that went back counts as spent: better a short call
    /// than one the kernel ends).
    pub fn spent(&self, host: &dyn Host) -> bool {
        let ms = (host.now() - self.start).num_milliseconds();
        !(0..self.ms).contains(&ms)
    }

    /// How many milliseconds of the deadline of module code (`MODULE_DEADLINE_MS`, counted from
    /// the start of the budget, which a run starts when it begins) are left; none when the clock
    /// went back.
    pub fn deadline_left_ms(&self, host: &dyn Host) -> i64 {
        let ms = (host.now() - self.start).num_milliseconds();
        if ms < 0 { 0 } else { MODULE_DEADLINE_MS - ms }
    }

    /// Whether half of the budget is spent (as `spent`): a step that must leave time for work
    /// after it stops here.
    pub fn half_spent(&self, host: &dyn Host) -> bool {
        let ms = (host.now() - self.start).num_milliseconds();
        !(0..self.ms / 2).contains(&ms)
    }
}

/// What `give_room` did with a mailbox without a room.
enum Setup {
    Linked,
    Created,
    Skipped,
}

/// What `give_room` is to do with a mailbox without a room, found by reads alone (a read that
/// fails aborts nothing, an order or call that fails aborts the whole order): nothing (it has a
/// room, or lies nowhere), pass it over, link it to the room it lies in (`at`), or give it a new
/// room below the module room, moving it out of `at`. `refusal`: why `dms:adoptChannel` would
/// refuse the mailbox afterwards (then it gets its room but is not adopted here; the phase
/// `channel` reports it again).
enum Plan {
    Nothing,
    Skip,
    /// It lies outside the module room (e.g. directly in the root room): the module does not move
    /// it; it is reported as failed, so what is not taken over stays visible.
    Outside,
    Link {
        at: String,
        refusal: Option<&'static str>,
    },
    Create {
        at: String,
        name: String,
        refusal: Option<&'static str>,
    },
}

/// Plans the room of one mailbox without a `room`, read as the carrier: one that still lies in the
/// room `createMailbox` made with it is linked to it (as `linkMailboxRoom` does); any other gets a
/// new room below the module room and moves there out of the room it lies in apart from the work
/// rooms. Mailboxes of mailbox connections, and mailboxes outside the module room (where the
/// carrier cannot move them), are passed over.
fn plan_room(host: &dyn Host, id: &str, module_room: &str) -> Result<Plan, String> {
    let view = host.get_as_system(id)?;
    if !refs(&view, "room").is_empty() {
        return Ok(Plan::Nothing);
    }
    if attr(&view, MAILBOX, "connection").is_some() {
        return Ok(Plan::Skip);
    }
    let Some(at) = home_room(host, &view) else {
        return Ok(Plan::Nothing);
    };
    if !within(host, &at, module_room)? {
        return Ok(Plan::Outside);
    }
    if at != module_room && crate::mailbox::check_own_room(host, id, &view, &at, "").is_ok() {
        let refusal = crate::channel::adopt_refusal(host, id, &view, &at)?;
        return Ok(Plan::Link { at, refusal });
    }
    // the new room is readable, below the module room and of no other channel; the mailbox will
    // lie in it: only the carrier's write on the mailbox's own types is left to ask
    let refusal = crate::channel::write_refusal(host, id, &view)?;
    let name = attr(&view, MAILBOX, "name").unwrap_or(id).to_string();
    Ok(Plan::Create { at, name, refusal })
}

/// Does what `plan_room` planned, as the carrier, and lets `dms` adopt the mailbox at its room
/// unless it would refuse.
fn give_room(
    host: &dyn Host,
    id: &str,
    module_room: &str,
    plan: Plan,
) -> Result<Option<Setup>, String> {
    match plan {
        Plan::Nothing => Ok(None),
        Plan::Skip | Plan::Outside => Ok(Some(Setup::Skipped)),
        Plan::Link { at, refusal } => {
            host.order_as_system(&json!([
                { "op": "link", "reference": crate::LINK_MAILBOX_ROOM, "from": id, "to": at }
            ]))?;
            // with its room it becomes a channel of `dms`
            if refusal.is_none() {
                crate::channel::ensure(host, id, &at)?;
            }
            Ok(Some(Setup::Linked))
        }
        Plan::Create { at, name, refusal } => {
            crate::mailbox::only_mailbox(host, id)?;
            let room = crate::mailbox::room_for(host, id, &name, module_room, &at)?;
            if refusal.is_none() {
                crate::channel::ensure(host, id, &room)?;
            }
            Ok(Some(Setup::Created))
        }
    }
}

/// `setup` (lifecycle hooks `activate` and `upgrade`, as the carrier): the kernel runs it in orders
/// with a fixed time limit and holds the module back in the tenant until it succeeds, so it calls
/// no other module and its only work over the stock is the phase `roomKinds`: the rooms of
/// mailboxes made before the room kind get the kind `mail:mailbox`, in sections of at most
/// `KINDS_MAX` mailboxes (`room_kinds_section`). While mailboxes are left it answers `more: true`
/// with `state: {roomKinds: <cursor>, protectedRooms: <count so far>}` (the kernel calls it again
/// with that `state`), only after progress: each section starts behind the last mailbox the one
/// before looked at. The last section (without `more`) adds `report` (kernel feature
/// `hook-report`: the kernel logs it, and names it in the report of a sync run as a job): `{protectedRooms,
/// hint?}`, the rooms passed over for a protection in all sections, and that `prepareStock` (phase
/// `roomKinds`) gives them their kind once the protection is lifted.
/// What earlier versions left is unfinished work found by named filters and done by
/// `prepareStock` (mailboxes without a `room`: filter `roomToGive`, phase `mailboxRooms`;
/// mailboxes that are no channel of `dms` yet: filter `channelToAdopt`, phase `channel`), and a
/// mailbox becomes a channel too when it is created or moved to another room. Answers `{linked:
/// 0, created: 0, skipped: [], more, state?, report?, roomKinds, protectedRooms,
/// pendingMailboxRooms, pendingChannels}` (`roomKinds`: the rooms given their kind in this
/// section; `protectedRooms`: those passed over for a protection, or one that could not be read,
/// in this section):
/// `pendingMailboxRooms` is true when a mailbox without a `room` and without a connection is left
/// for `prepareStock` (one outside the module room, which `prepareStock` leaves, counts too);
/// `pendingChannels` when a mailbox with a room is no channel yet. The only write: the tenant's
/// `mail:CursorKey` when there is none yet (`crate::cursor::ensure_key_in_order`), in the order of
/// the hook (a transaction beside it is refused there), after asking first whether it can (see
/// `cursor::ensure_key_in_order_with`). When it cannot, the answer adds `cursorKey: {error}`, the
/// error is logged, and the first stock run that seals a cursor makes the key: the activation or
/// upgrade never fails over it.
pub fn setup(host: &dyn Host, params: &Value) -> Result<Value, String> {
    setup_with(host, params, |h| crate::cursor::ensure_key_in_order(h))
}

/// `setup`, the key made by `ensure_key`.
pub(crate) fn setup_with(
    host: &dyn Host,
    params: &Value,
    ensure_key: impl Fn(&dyn Host) -> Result<(), String>,
) -> Result<Value, String> {
    // a later section of the hook goes on with the phase `roomKinds` where the one before stopped
    let after = params
        .get("state")
        .and_then(|s| s.get("roomKinds"))
        .and_then(Value::as_str)
        .map(String::from);
    let first = params.get("state").is_none_or(Value::is_null);
    // the key the stock runs seal their cursors with, once per tenant, so that no run writes it;
    // passed over when it cannot be made (asked first, so nothing was written): the runs have the
    // fallback of making it with the first sealed cursor
    let key_error = if first {
        ensure_key(host).err().map(|e| {
            let id = crate::mailbox::error_id(&e).unwrap_or_default();
            eprintln!("mail: setup did not make the key of the sealed cursors ({id})");
            id
        })
    } else {
        None
    };
    let Section {
        given,
        protected,
        cursor,
        ..
    } = room_kinds_section(host, after.as_deref())?;
    // the rooms passed over for a protection in the sections before (kept in `state`)
    let protected_before = params
        .get("state")
        .and_then(|s| s.get("protectedRooms"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    // a reference in a query of module code only through a named filter alone
    let pending = |filter: &str| -> Result<bool, String> {
        let (page, _) =
            items(&host.query_as_system(MAILBOX, &json!({ "where": filter, "limit": 1 }))?);
        Ok(!page.is_empty())
    };
    let mut out = json!({ "linked": 0, "created": 0, "skipped": [], "more": cursor.is_some(),
        "roomKinds": given, "protectedRooms": protected,
        "pendingMailboxRooms": pending("@roomToGive")?, "pendingChannels": pending("@channelToAdopt")? });
    match cursor {
        Some(c) => {
            out["state"] =
                json!({ "roomKinds": c, "protectedRooms": protected_before + protected });
        }
        // the last section reports what the hook passed over (kernel 0.13.0-beta.7, feature
        // `hook-report`: the kernel logs it, and a sync job reports it)
        None => out["report"] = setup_report(protected_before + protected),
    }
    if let Some(id) = key_error {
        out["cursorKey"] = json!({ "error": id });
    }
    Ok(out)
}

/// The `report` of the last section of `setup`: the mailbox rooms the hook passed over for a
/// protection against writing over all its sections (`protectedRooms`), and what gives them their
/// kind.
fn setup_report(protected: usize) -> Value {
    let mut r = json!({ "protectedRooms": protected });
    if protected > 0 {
        r["hint"] = json!(
            "mailbox rooms protected against writing were passed over and have no room kind yet; once the protection is lifted, prepareStock (phase roomKinds) gives them their kind"
        );
    }
    r
}

/// The phase `roomKinds` of `prepareStock`: the rooms of mailboxes without the room kind that
/// `setup` passed over (protected then) get it now, as the carrier, outside the lifecycle hook
/// (kernel 0.13.0-beta.7, feature `room-kind-later`), for the mailboxes the caller may write and
/// the rooms the carrier created itself, at most `limit` (and `KINDS_MAX`) mailboxes per call. A
/// room still protected is passed over and counted (`protected`), one someone else created as
/// well (`notOwn`: the kernel gives it its kind only in the hook), and one where the carrier lacks
/// `create@base:Room` (`notOwn` too); the cursor moves on. Answers `{phase,
/// done, skipped, passed, protected, notOwn, next}`.
fn room_kinds_page(
    host: &dyn Host,
    after: &str,
    limit: usize,
    following: Option<&str>,
) -> Result<Value, String> {
    let me = host.system_account()?;
    let after = Some(after).filter(|a| !a.is_empty());
    let s = room_kinds_with(host, after, limit.min(KINDS_MAX), Some(&me))?;
    let next = match s.cursor {
        Some(c) => Some(format!("roomKinds:{c}")),
        None => following.map(|p| format!("{p}:")),
    };
    Ok(
        json!({ "phase": "roomKinds", "done": s.given, "skipped": s.skipped, "passed": 0,
        "protected": s.protected, "notOwn": s.foreign, "next": next }),
    )
}

/// Why the phase `leftRooms` lists a room: `dropMailboxRoom` left it standing.
pub const LEFT_ROOM_REASON: &str = "the room of a deleted mailbox stayed: another group or assignment lies there (its end needs the right to grant it), the module cannot see groups and assignments there (a room outside mail and mail-private), or something else still lies there or points to it; whoever may grant and delete there ends those and deletes the room";

/// The code of `reasons` in the phase `leftRooms` for a room in which nothing stands in the way
/// any more: whoever may delete it there deletes it.
pub const LEFT_ROOM_CLEAR: &str = "clear";

/// The phase `leftRooms` of `prepareStock`: the rooms of the kind `mail:mailbox` no live mailbox
/// points to, the rooms of deleted mailboxes that `dropMailboxRoom` left standing (another group
/// or assignment lies there, whose end needs a grant right; a room outside the module rooms; or
/// something else in the way). It changes nothing: `rooms` names those the caller reads, `reason`
/// says why such rooms stay, `reasons` gives the code for each of them as the module finds it now
/// (`room_stays`, or `clear`), `roomsOthers` counts the rest; whoever may grant and delete there ends what
/// is in the way and deletes them.
fn left_rooms_page(
    host: &dyn Host,
    after: &str,
    limit: usize,
    next_phase: Option<&str>,
) -> Result<Value, String> {
    let mut q = json!({ "where": "@mail:leftMailboxRoom", "limit": limit });
    if !after.is_empty() {
        q["after"] = json!(after);
    }
    let (page, next) = items(&host.query_as_system(crate::ROOM, &q)?);
    let ids: Vec<Value> = page
        .iter()
        .filter_map(|r| r.get("id").cloned())
        .filter(Value::is_string)
        .collect();
    let (rooms, others) = crate::cursor::readable_ids(host, &ids);
    // why each room the caller reads stays, asked again now as `dropMailboxRoom` asks it
    let reasons: Map<String, Value> = rooms
        .iter()
        .filter_map(Value::as_str)
        .map(|r| {
            let why = crate::mailbox::room_stays(host, r, "");
            (
                r.to_string(),
                json!(why.as_deref().unwrap_or(LEFT_ROOM_CLEAR)),
            )
        })
        .collect();
    let next = match next {
        Some(id) => Some(format!("leftRooms:{id}")),
        None => next_phase.map(|p| format!("{p}:")),
    };
    Ok(
        json!({ "phase": "leftRooms", "done": 0, "skipped": 0, "passed": ids.len(),
        "rooms": rooms, "reason": LEFT_ROOM_REASON, "reasons": reasons, "roomsOthers": others,
        "next": next }),
    )
}

/// Most mailboxes one section of the lifecycle hook `setup` gives the room kind (phase
/// `roomKinds`).
pub const KINDS_MAX: usize = 50;

/// One section of the phase `roomKinds` of `setup`: the rooms of mailboxes made before the room
/// kind `mail:mailbox` get it, as the carrier, by an `update` of `{"base:Room": {"kind"}}` (the
/// kernel lets only the module's lifecycle hook give an existing room its kind; it makes the room a
/// folder as well and keeps its id, its placements, its assignments and its mails). Nothing else
/// changes: nobody is seated and no assignment ends. Pages through `@roomWithoutKind` after the
/// mailbox `after`, at most `KINDS_MAX` mailboxes and within the time budget. A room that is a
/// module room, that the carrier cannot read, that has a kind already or that another mailbox
/// points to as well is passed over. So is a room protected against writing (kernel
/// 0.13.0-beta.6; its protection read as the carrier, which reads the room), whose update the
/// kernel would refuse with `room.protected` and so hold back the whole upgrade: it is counted
/// (`protected`); `prepareStock` gives it the kind in its phase `roomKinds` once the protection is
/// lifted (the kernel lets the carrier give a room it created its kind outside the lifecycle hook
/// from 0.13.0-beta.7), and until then the phase `seats` refuses it with the reason `room`. The
/// hook is idempotent: a later run gives the kind only to rooms still without one. A room whose
/// protection cannot be read is passed over the same way. Returns `Section`: the rooms given their
/// kind, those passed over for a protection, and the last mailbox looked at when more are left
/// (`None` when the phase is through). The cursor moves on with every call that returns one, so a
/// section never asks for another without progress.
fn room_kinds_section(host: &dyn Host, after: Option<&str>) -> Result<Section, String> {
    room_kinds_with(host, after, KINDS_MAX, None)
}

/// `room_kinds_section` for `limit` mailboxes; with `stock` (the phase `roomKinds` of
/// `prepareStock`, outside the lifecycle hook) only for mailboxes the caller may write and rooms
/// the carrier created itself, whose kind the kernel lets the carrier give outside the hook
/// (kernel 0.13.0-beta.7, feature `room-kind-later`); `stock` is the carrier's account.
fn room_kinds_with(
    host: &dyn Host,
    after: Option<&str>,
    limit: usize,
    stock: Option<&str>,
) -> Result<Section, String> {
    let mut q = json!({ "where": "@roomWithoutKind", "limit": limit });
    if let Some(a) = after {
        q["after"] = json!(a);
    }
    let (page, next) = items(&host.query_as_system(MAILBOX, &q)?);
    let module_rooms: Vec<String> = host
        .rooms()
        .ok()
        .and_then(|r| r.as_object().cloned())
        .map(|o| {
            o.values()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let budget = Budget::start(host);
    let mut given = 0;
    let mut protected = 0;
    let (mut skipped, mut foreign) = (0, 0);
    let mut last: Option<String> = None;
    let mut stopped = false;
    let mut ops: Vec<Value> = vec![];
    let mut kinded: Vec<String> = vec![];
    let mut writable: Map<String, Value> = Map::new();
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if last.is_some() && budget.spent(host) {
            stopped = true;
            break;
        }
        last = Some(id.to_string());
        let Ok(view) = host.get_as_system(id) else {
            continue;
        };
        let Some(room) = refs(&view, "room").into_iter().next() else {
            continue;
        };
        if module_rooms.contains(&room) || kinded.contains(&room) {
            continue;
        }
        // outside the hook only for mailboxes the caller may write
        if stock.is_some() {
            let may = match writable.get(id) {
                Some(v) => v.as_bool() == Some(true),
                None => {
                    let m = host.may(id, "write@mail:Mailbox")?;
                    writable.insert(id.to_string(), json!(m));
                    m
                }
            };
            // `may` says no for a write-protected mailbox as well (kernel 0.13.0-beta.7): that
            // one, or one in a protected room, is counted as protected
            if !may {
                if crate::protect::protected_by(&view).is_some()
                    || crate::protect::protected_as_system(host, &room) == Ok(true)
                {
                    protected += 1;
                    kinded.push(room);
                } else {
                    skipped += 1;
                }
                continue;
            }
        }
        let Ok(rv) = host.get_as_system(&room) else {
            continue;
        };
        // shared with another live mailbox (a deleted one keeps its links, but no longer counts)
        if crate::mailbox::kind_of(&rv).is_some()
            || refs(&rv, "roomMailbox")
                .iter()
                .any(|m| m != id && live(host, m))
        {
            continue;
        }
        // outside the hook the kernel gives the kind only to a room the carrier created itself
        // (`room.kind_fixed` otherwise, which would abort the order): one made by someone else
        // (a room a person linked the mailbox to) is counted, it gets its kind in an upgrade
        if let Some(me) = stock
            && rv.get("created_by").and_then(Value::as_str) != Some(me)
        {
            foreign += 1;
            kinded.push(room);
            continue;
        }
        // a protected room (or one below a protected room) is passed over: its update would be
        // refused and abort the section's order
        let protection = crate::protect::protected_as_system(host, &room);
        if protection != Ok(false) {
            let why = match protection {
                Ok(_) => "protected against writing".to_string(),
                Err(e) => format!(
                    "its protection cannot be read ({})",
                    crate::mailbox::error_id(&e).unwrap_or_default()
                ),
            };
            // the hook logs it (and reports it, `protectedRooms`); the stock run only counts it
            if stock.is_none() {
                eprintln!(
                    "mail: setup passed over the room {room} of mailbox {id}: {why}; prepareStock (phase roomKinds) gives it its kind once the protection is lifted"
                );
            }
            protected += 1;
            kinded.push(room);
            continue;
        }
        // outside the hook the kernel asks for what creating a room there needs
        // (`create@base:Room`), not `write`: a room the carrier may not do that in is counted
        // with those of others
        if stock.is_some() && !host.may_as_system(&room, "create@base:Room")? {
            foreign += 1;
            kinded.push(room);
            continue;
        }
        ops.push(json!({ "op": "update", "id": room, "types": { crate::ROOM: { "kind": crate::ROOM_KIND } } }));
        kinded.push(room);
        given += 1;
    }
    // one order for the section: a room the kernel refuses holds back the whole section (and the
    // upgrade), so the checks above pass over what the kernel would refuse
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    }
    // more only after progress: the cursor names a mailbox of this page, and the next call starts
    // behind it
    // (stopped by the budget: behind the last mailbox looked at; else where the kernel's page ends)
    let cursor = if stopped { last } else { next }.filter(|c| after != Some(c.as_str()));
    Ok(Section {
        given,
        protected,
        skipped,
        foreign,
        cursor,
    })
}

/// What one section of the phase `roomKinds` did (`room_kinds_section`).
struct Section {
    /// rooms given their kind
    given: usize,
    /// rooms passed over for a protection against writing (or one that could not be read)
    protected: usize,
    /// outside the hook: mailboxes the caller may not write
    skipped: usize,
    /// outside the hook: rooms someone else created (the kernel gives them their kind only in the
    /// lifecycle hook)
    foreign: usize,
    /// the last mailbox looked at when more are left
    cursor: Option<String>,
}

/// Whether the carrier reads `id` as a live object (a deleted mailbox keeps its links).
fn live(host: &dyn Host, id: &str) -> bool {
    host.get_as_system(id)
        .is_ok_and(|v| v.get("deleted").and_then(Value::as_bool) != Some(true))
}

/// Refuses a parameter a stock run does not know (`mail.bad_params` naming it), before anything is
/// read or written: a caller that misspells its cursor (`next` for `after`) would otherwise start
/// from the beginning on every call and never reach the end.
pub(crate) fn known_params(params: &Value, known: &[&str], op: &str) -> Result<(), String> {
    let Some(k) = params
        .as_object()
        .and_then(|o| o.keys().find(|k| !known.contains(&k.as_str())))
    else {
        return Ok(());
    };
    Err(error(
        "mail.bad_params",
        "unknown parameter",
        json!({ "param": k, "hint": format!("{op} takes {}", known.join(", ")) }),
    ))
}

/// Most mails the phase `rooms` of `prepareStock` moves per call.
const ROOMS_MAX: usize = 50;
/// Most pages the phase `rooms` of `prepareStock` reads per call (pages passed over whole, and the
/// last one).
const ROOMS_PAGES: usize = 40;

/// The phases of `prepareStock`, in order: the type and filter it pages through (a condition over
/// a reference only as a named filter alone, as the kernel allows in a query of module code).
const PHASES: [(&str, &str, &str); 17] = [
    ("folders", MAIL, "@localFolder"),
    ("mailboxRooms", MAILBOX, "@withoutRoom"),
    ("channel", MAILBOX, "@withoutChannel"),
    // the rooms of mailboxes that `setup` passed over for a protection get their room kind
    // (kernel 0.13.0-beta.7), before the seats are filled
    ("roomKinds", MAILBOX, "@roomWithoutKind"),
    // assignments of earlier versions at mailbox rooms become seats there, and own mailboxes get
    // their owner seated (`seats::seats_page`), once every mailbox has its room
    ("seats", MAILBOX, crate::seats::FILTER),
    ("mailboxes", MAILBOX, "@reachedOverImap"),
    // mailboxes the depositing drone may no longer deposit in (`deposit::deposit_refusal`) leave
    // its work room
    ("deniedMailboxes", MAILBOX, "@notDepositable"),
    ("rooms", MAIL, "@inMailbox"),
    // mailboxes linked to another room whose mails are not through yet (`movedFrom`): their mails
    // follow them as in `linkMailboxRoom` (`mailbox::pass_mails`)
    ("movedMailboxes", MAILBOX, "@mailsMoving"),
    ("smtp", MAIL, "@reportable"),
    ("ways", DEPOSIT, "way.empty()"),
    // queued deposits of mailboxes that may no longer be deposited in end (from 0.23.0:
    // `imap-oauth`, and an IMAP password without `depositWithPassword`), before the rest go to
    // the work room (`deposit::rights_page`)
    ("depositRights", DEPOSIT, "@needsDeposit"),
    ("deposits", DEPOSIT, "@needsDeposit"),
    // the candidates of `recheckStock` (the uncut ones are passed over), found by a scan over all
    // top mails whose pages are judged by size (`recheck_scan`): the size lies on no index
    ("recheck", MAIL, "@recheckScan"),
    // letterheads of earlier versions become template series of `tpl` (`letterhead::convert_page`),
    // then the drafts that point to them point to the series (`letterhead::move_drafts`)
    ("letterheads", crate::LETTERHEAD, "@stockLetterhead"),
    ("letterheadDrafts", MAIL, "@onOldLetterhead"),
    // rooms of the kind `mail:mailbox` whose mailbox is deleted (they stay for now): listed only;
    // a named filter without namespace means one of the queried type's module, `base` here
    ("leftRooms", crate::ROOM, "@mail:leftMailboxRoom"),
];

/// Mails one page of the scan of phase `recheck` of `prepareStock` reads (`@recheckScan`).
pub const RECHECK_SCAN: usize = 200;
/// Most pages of that scan one call reads while it finds no candidate.
pub const RECHECK_PAGES: usize = 25;

/// The scan of the phase `recheck`: the candidates (`recheck::scan_candidate`) of the page read
/// first (`page`, `next`) and, while it holds none, of the pages after it, at most `RECHECK_PAGES`
/// pages and while `budget` lasts, so that a call over a large stock with rare candidates moves
/// its cursor over many pages instead of letting one query over an unindexed size run out of
/// time. Returns the candidates (at most `limit`), where the next call goes on (after the last
/// candidate taken when `limit` ended the page, else the kernel's `next` of the last page read,
/// `None` at the end) and how many mails were passed over.
fn recheck_scan(
    host: &dyn Host,
    q: &mut Value,
    mut page: Vec<Value>,
    mut next: Option<String>,
    limit: usize,
    budget: &Budget,
) -> Result<(Vec<Value>, Option<String>, usize), String> {
    let mut found: Vec<Value> = vec![];
    let mut passed = 0;
    let mut pages = 1;
    loop {
        for item in &page {
            if found.len() >= limit {
                let last = found
                    .last()
                    .and_then(|f| f.get("id"))
                    .and_then(Value::as_str)
                    .map(String::from);
                return Ok((found, last, passed));
            }
            if crate::recheck::scan_candidate(item) {
                found.push(item.clone());
            } else {
                passed += 1;
            }
        }
        let Some(n) = next.clone() else {
            return Ok((found, None, passed));
        };
        if !found.is_empty() || pages >= RECHECK_PAGES || budget.spent(host) {
            return Ok((found, Some(n), passed));
        }
        q["after"] = json!(n);
        (page, next) = items(&host.query_as_system(MAIL, q)?);
        pages += 1;
    }
}

/// Whether the operations `ops` collected for one object from `from` on pass the protections
/// against writing (`protect::blocking`); when they do not, they are taken back, so that the
/// page's order is not refused for one object: the object waits for the protection to go.
fn unprotected(host: &dyn Host, ops: &mut Vec<Value>, from: usize) -> bool {
    if crate::protect::blocking(host, &ops[from..]).is_none() {
        return true;
    }
    ops.truncate(from);
    false
}

/// Whether a mail of the query (with its references) already lies where phase `rooms` would put
/// it: in the room of its mailbox, in `mail-private` exactly when its mailbox is a connection's,
/// and in no other room but the work rooms (not in the module room, nor in a room its mailbox lay
/// in before). A part (`carrier`) or a mail without the data is not judged here. The rooms of
/// mailboxes are kept in `cache` (`[room, private]`, or null without a room).
fn in_place(
    host: &dyn Host,
    item: &Value,
    rooms: &crate::relocate::Rooms,
    cache: &mut Map<String, Value>,
) -> bool {
    if item.get("rooms").is_none() || item.get("references").is_none() {
        return false;
    }
    if !refs(item, "carrier").is_empty() {
        return false;
    }
    let Some(mb) = refs(item, "mailbox").into_iter().next() else {
        return false;
    };
    let entry = cache
        .entry(mb.clone())
        .or_insert_with(|| match mailbox_room(host, &mb) {
            Some((r, p)) => json!([r, p]),
            None => Value::Null,
        });
    let (Some(room), Some(private)) = (entry[0].as_str(), entry[1].as_bool()) else {
        return false;
    };
    rooms.in_place(item, room, private)
}

/// The mailbox an object of a phase belongs to (a mailbox itself, the mailbox of a mail, of the
/// mail of an attachment or a deposit), read as the carrier. `Err` when an end on the way holds
/// more than one target (in the middle of an order): the object is skipped.
fn mailbox_of(
    host: &dyn Host,
    t: &str,
    view: &Value,
) -> Result<Option<String>, crate::freeze::Ambiguous> {
    use crate::freeze::one_ref;
    let mail_end = match t {
        MAILBOX => return Ok(view.get("id").and_then(Value::as_str).map(String::from)),
        MAIL => return one_ref(view, "mailbox"),
        crate::ARCHIVE_TASK => "source",
        _ => "mail",
    };
    let Some(mail) = one_ref(view, mail_end)? else {
        return Ok(None);
    };
    match host.get_as_system(&mail) {
        Ok(m) => one_ref(&m, "mailbox"),
        Err(_) => Ok(None),
    }
}

/// `prepareStock {limit?, after?}`: brings mailboxes, mails, attachments and deposits stored by
/// earlier versions into their rooms, as `placeWork` and `followMailbox` would have:
/// first open received mails under a localized or prefixed drafts or trash folder (`Entwürfe`,
/// `INBOX.Drafts`, `Papierkorb`, …) get `Drafts` or `Trash` (the names the module writes; they
/// freeze like every folder);
/// mailboxes without a room get one; mailboxes without `dms:Channel` become channels of `dms`
/// (phase `channel`: `dms:adoptChannel` with their room and the rooms their import creates in;
/// those without a room are skipped and counted); mailboxes the depositing drone reaches
/// into `mail-work/imap-proposal`, and those it may not deposit in (`deposit::deposit_refusal`) out
/// of it (phase `deniedMailboxes`); mails into the room of their mailbox (out of `mail`; those of
/// mailbox connections into `mail-private` as well), at most 50 per call (the loose `dms`
/// objects of their attachments are aligned with `dms:alignRooms`), and out of the rooms their
/// mailbox lay in before, with their followers and the parts and images of `dms` (`relocate`; a
/// chain of `dms:alignRooms` the budget leaves half done goes on in the next call, its state in
/// the sealed cursor `rooms:<id>|<state>`); mails in `reportable`, `needsArchivePdf` and TNEF attachments in `needsTnef` (of received
/// or sent mails) into their work rooms; `way` on deposits from the `access` they were made for;
/// queued deposits of mailboxes that may not be deposited in end (phase `depositRights`,
/// `deposit::rights_page`); queued deposits into the work room of their way. It handles up to `limit` objects (default 50,
/// at most 200) of one phase per call and answers `{next, phase, done, skipped}`; call it again
/// with `after` = `next` until `next` is null. Only objects of mailboxes the caller may write are
/// touched (others count in `skipped`); the tenant administrator may write all. The phase `seats`
/// (after `channel`) moves the assignments of `mail:reader`, `mail:drafter` and `mail:sender` at
/// mailbox rooms onto the seats `informed`, `handler` and `responsible`, and seats the person of
/// an own mailbox on `owner`, in the caller's name, in the call's one transaction (`seats::seats_page`). It
/// goes by the caller's grant at each room, not by the mailbox's `write`, counts rooms, not
/// objects (`unchecked`: rooms where the caller may not grant and sees nothing, not examined),
/// and takes at most 25 rooms and 90 operations per call; it is meant for the tenant
/// administrator. Running it again changes nothing. A cursor that names an object the caller cannot read
/// is handed out sealed (`crate::cursor`), documents left unaligned only when the caller reads
/// them (`alignLeft`, the others counted in `alignLeftOthers`).
pub fn prepare_stock(host: &dyn Host, params: &Value) -> Result<Value, String> {
    const OP: &str = "prepareStock";
    known_params(params, &["limit", "after"], OP)?;
    let after = crate::cursor::open(
        host,
        OP,
        "after",
        params.get("after").and_then(Value::as_str),
        crate::cursor::after_phase,
    )?;
    let mut out = prepare_page(host, params, after.as_deref().unwrap_or("folders:"))
        .map_err(|e| crate::cursor::error_for_caller(host, e))?;
    let next = out.get("next").and_then(Value::as_str).map(String::from);
    out["next"] = crate::cursor::hand_out(
        host,
        OP,
        "after",
        next.as_deref(),
        crate::cursor::after_phase,
    )?;
    crate::cursor::align_left_for_caller(host, &mut out);
    crate::cursor::failures_for_caller(host, &mut out);
    Ok(out)
}

fn prepare_page(host: &dyn Host, params: &Value, cursor: &str) -> Result<Value, String> {
    let limit = match params.get("limit") {
        None | Some(Value::Null) => STOCK_DEFAULT,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=STOCK_MAX as u64).contains(n))
            .ok_or_else(|| {
                error(
                    "mail.bad_params",
                    "limit must be a whole number from 1 to 200",
                    json!({ "param": "limit", "hint": "leave it out for 50" }),
                )
            })? as usize,
    };
    let (phase, after) = cursor.split_once(':').unwrap_or((cursor, ""));
    let Some(n) = PHASES.iter().position(|(p, _, _)| *p == phase) else {
        return Err(error(
            "mail.bad_params",
            "after is not a cursor of prepareStock",
            json!({ "param": "after", "hint": "give the next of the previous answer, or leave it out to start" }),
        ));
    };
    // phase `rooms` hands out the move of a mail left half done after the mail (`<id>|<state>`,
    // always sealed: the state names no object the caller could read)
    let (after, pending) = match after.split_once('|') {
        Some((a, p)) if phase == "rooms" || phase == "movedMailboxes" => (
            a,
            Some(serde_json::from_str::<Value>(p).map_err(|_| {
                error(
                    "mail.bad_params",
                    "after is not a cursor of prepareStock",
                    json!({ "param": "after", "hint": "give the next of the previous answer, or leave it out to start" }),
                )
            })?),
        ),
        _ => (after, None),
    };
    let (_, t, filter) = PHASES[n];
    let following = PHASES.get(n + 1).map(|(p, _, _)| *p);
    if phase == "letterheads" {
        return crate::letterhead::convert_page(host, after, limit, following);
    }
    if phase == "movedMailboxes" {
        return moved_page(host, after, pending, limit, following);
    }
    if phase == "letterheadDrafts" {
        return crate::letterhead::move_drafts(host, after, limit, following);
    }
    if phase == "leftRooms" {
        return left_rooms_page(host, after, limit, following);
    }
    if phase == "roomKinds" {
        return room_kinds_page(host, after, limit, following);
    }
    if phase == "seats" {
        return crate::seats::seats_page(host, after, limit, following);
    }
    if phase == "depositRights" {
        return crate::deposit::rights_page(host, after, limit, following);
    }
    let limit = if phase == "rooms" {
        limit.min(ROOMS_MAX)
    } else {
        limit
    };
    let module_room = room_id(host, MODULE_ROOM)?;
    let mut aligned: Vec<String> = vec![];
    // in phase `rooms` the alignments after the loop take their time too
    let budget = Budget::start_with(
        host,
        if phase == "rooms" {
            BUDGET_MS / 2
        } else {
            BUDGET_MS
        },
    );
    // phase `rooms`: mails that leave the rooms their mailbox lay in before (`relocate`)
    let mut tally = crate::relocate::Tally::default();
    let mut rooms = crate::relocate::Rooms::new(host)?;
    // a chain left half done goes on first; after a large mail's chain, or with the budget
    // spent, the call ends there
    if let Some(p) = pending {
        let (left, heavy) = crate::relocate::resume(host, &p, &budget, &mut tally)?;
        if left.is_some() || heavy || budget.spent(host) {
            let next = match left {
                Some(l) => format!("{phase}:{after}|{l}"),
                None => format!("{phase}:{after}"),
            };
            return Ok(
                json!({ "phase": phase, "done": 0, "skipped": 0, "passed": 0,
                "next": next, "mails": tally.answer(host) }),
            );
        }
    }
    // the state of a move the budget left half done, the mails moved in this call, and the rooms
    // the mailboxes met lay in before (`movedFrom`)
    let mut half_done: Option<Value> = None;
    let mut moves = 0;
    let mut marks: Map<String, Value> = Map::new();
    let mut q =
        json!({ "where": filter, "limit": if phase == "recheck" { RECHECK_SCAN } else { limit } });
    if !after.is_empty() {
        q["after"] = json!(after);
    }
    // in phase `rooms` the objects come with their references, so a mail already in place is
    // passed over without reading it again (most of a stock)
    if phase == "rooms" || phase == "recheck" {
        q["references"] = json!(true);
    }
    let (mut page, mut next) = items(&host.query_as_system(t, &q)?);
    let mut mailbox_rooms: Map<String, Value> = Map::new();
    // the last object handled, when the time budget ends the page early
    let mut last: Option<String> = None;
    let mut stopped = false;
    let mut passed = 0;
    // phase `rooms`: a page whose mails all lie in place already (most of a large stock) is passed
    // over and the next one read in the same call, while the budget lasts and at most
    // `ROOMS_PAGES` pages, so that a stock of a hundred thousand mails takes tens of calls rather
    // than thousands. The cursor moves past each page passed over
    let mut pages = 1;
    while phase == "rooms"
        && pages < ROOMS_PAGES
        && !page.is_empty()
        && !budget.spent(host)
        && page
            .iter()
            .all(|i| in_place(host, i, &rooms, &mut mailbox_rooms))
    {
        let Some(n) = next.clone() else {
            break;
        };
        passed += page.len();
        last = Some(n.clone());
        q["after"] = json!(n);
        (page, next) = items(&host.query_as_system(t, &q)?);
        pages += 1;
    }
    // phase `recheck`: the scan keeps the candidates of its pages, reading on over pages without
    // any while the budget lasts
    if phase == "recheck" {
        let scan = recheck_scan(host, &mut q, page, next, limit, &budget)?;
        (page, next) = (scan.0, scan.1);
        passed += scan.2;
    }
    let mut writable: Map<String, Value> = Map::new();
    let (mut done, mut skipped) = (0, 0);
    // objects passed over for a protection against writing (kernel 0.13.0-beta.7)
    let mut protected = 0;
    // phases `channel` and `mailboxRooms`: mailboxes passed over or that `dms:adoptChannel` would
    // refuse, and the first of them
    let mut failed = 0;
    let mut first_failure: Option<Value> = None;
    // phase `channel`: mailboxes whose move is left half done, and the documents it left unaligned
    let mut moving = 0;
    let mut align_left: Vec<String> = vec![];
    let mut ops: Vec<Value> = vec![];
    // top mails given `waitsFor` in this call
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        // the kernel's query answers whole objects: a mail already in place (phase `rooms`) or
        // whose folder needs no new name (phase `folders`) is passed over without reading it
        // again (most of a large stock); passing over costs nothing, so it does not count against
        // the budget, which the query itself may have spent
        // a mailbox not met before in phase `rooms` costs a read: only while the budget lasts
        if phase == "rooms"
            && last.is_some()
            && refs(item, "mailbox")
                .first()
                .is_some_and(|mb| !mailbox_rooms.contains_key(mb))
            && budget.spent(host)
        {
            stopped = true;
            break;
        }
        let pass = match phase {
            "rooms" => in_place(host, item, &rooms, &mut mailbox_rooms),
            "folders" => {
                item.get("parts").is_some() && crate::freeze::renamed_folder(item).is_none()
            }
            // a mail that has its re-check already, or an uncut one (`recheckStock` leaves out
            // the mails with `cutRound`, which the candidates' filter does not test)
            "recheck" => {
                (item.get("references").is_some() && !refs(item, "recheck").is_empty())
                    || (item.get("parts").is_some() && crate::uncut::is_uncut(item))
            }
            _ => false,
        };
        if pass {
            last = Some(id.to_string());
            passed += 1;
            continue;
        }
        if last.is_some() && budget.spent(host) {
            stopped = true;
            break;
        }
        // the object before this one: where the next call goes on when this one is left half done
        let before = last.replace(id.to_string());
        // in the phases over mailboxes, one that cannot be read is reported and passed over, so
        // the phase moves on (a read that fails aborts nothing)
        let view = match host.get_as_system(id) {
            Ok(v) => v,
            Err(e) if phase == "mailboxRooms" || phase == "channel" => {
                failed += 1;
                first_failure.get_or_insert_with(
                    || json!({ "mailbox": id, "error": crate::mailbox::error_id(&e) }),
                );
                continue;
            }
            Err(e) => return Err(e),
        };
        // a write-protected object (kernel 0.13.0-beta.7, `protectedBy`) is passed over and
        // counted: the kernel would refuse any write or placement of it and abort the page's
        // order; a later run finds it again once the protection is lifted
        if crate::protect::protected_by(&view).is_some() {
            protected += 1;
            continue;
        }
        // the operations of this object start here: those a protected room would refuse are
        // taken back (`unprotected`)
        let ops_before = ops.len();
        // phase recheck: the re-check a mail needs, none for one that has it or needs none (nor
        // for one its view shows too small: the page did not name its size)
        if phase == "recheck" && !crate::recheck::scan_candidate(&view) {
            passed += 1;
            continue;
        }
        let recheck = if phase == "recheck" {
            match crate::recheck::stock_ops(host, id, &view, &format!("rc{done}"))? {
                Some(o) => o,
                None => {
                    passed += 1;
                    continue;
                }
            }
        } else {
            vec![]
        };
        // an object one of whose ends on the way to its mailbox holds two targets (in the middle
        // of an order) is skipped and counted
        let Ok(mb) = mailbox_of(host, t, &view) else {
            skipped += 1;
            continue;
        };
        let Some(mb) = mb else {
            // a mail imported into a room without a mailbox: renamed if the caller may write it,
            // as `freezeStock` decides for it
            if phase == "folders"
                && host.may(id, "write@mail:Mail")?
                && let Some(k) = crate::freeze::renamed_folder(&view)
            {
                ops.push(json!({ "op": "update", "id": id, "types": { MAIL: { "folder": k } } }));
                if unprotected(host, &mut ops, ops_before) {
                    done += 1;
                } else {
                    protected += 1;
                }
                continue;
            }
            // a mail imported into a room without a mailbox gets its re-check if the caller may
            // write it
            if phase == "recheck" && host.may(id, "write@mail:Mail")? {
                ops.extend(recheck);
                if unprotected(host, &mut ops, ops_before) {
                    done += 1;
                } else {
                    protected += 1;
                }
                continue;
            }
            skipped += 1;
            continue;
        };
        let may = match writable.get(&mb) {
            Some(v) => v.as_bool() == Some(true),
            None => {
                let m = host.may(&mb, "write@mail:Mailbox")?;
                writable.insert(mb.clone(), json!(m));
                m
            }
        };
        // `may` says no for a write-protected mailbox as well (kernel 0.13.0-beta.7): counted as
        // protected, not as skipped
        if !may {
            if crate::protect::write_protected(host, &mb) {
                protected += 1;
            } else {
                skipped += 1;
            }
            continue;
        }
        let mut place = |room: &str| -> Result<(), String> {
            let rid = room_id(host, room)?;
            if !lies_in(&view, &rid) {
                ops.push(json!({ "op": "place", "id": id, "room": rid }));
            }
            Ok(())
        };
        match phase {
            // a received open mail under a localized drafts or trash folder gets the name the
            // module knows, so `freezeStock` leaves it open
            "folders" => {
                let known = crate::freeze::renamed_folder(&view);
                match known {
                    Some(k)
                        if !crate::freeze::is_frozen(&view)
                            && crate::freeze::mail_attr(&view, "sendStatus").is_none() =>
                    {
                        ops.push(
                            json!({ "op": "update", "id": id, "types": { MAIL: { "folder": k } } }),
                        );
                    }
                    _ => {
                        skipped += 1;
                        continue;
                    }
                }
            }
            // a mailbox whose room cannot be planned (a read failed) is passed over and reported,
            // so the phase moves on; one `dms:adoptChannel` would refuse gets its room and is
            // reported (the phase `channel` reports it again)
            "mailboxRooms" => {
                let plan = match plan_room(host, id, &module_room) {
                    Ok(p) => p,
                    Err(e) => {
                        failed += 1;
                        first_failure.get_or_insert_with(
                            || json!({ "mailbox": id, "error": crate::mailbox::error_id(&e) }),
                        );
                        continue;
                    }
                };
                if let Plan::Outside = plan {
                    failed += 1;
                    first_failure.get_or_insert_with(|| {
                        json!({ "mailbox": id, "error": "mail.mailbox_outside_module", "reason": "outside_module_room" })
                    });
                    continue;
                }
                // the room the mailbox is linked to, or below which its room is made, protected
                // against writing: the link or the room and `dms:adoptChannel` would be refused and
                // abort the run; passed over and counted (only there), for a run after the protection
                if let Plan::Link { at, .. } | Plan::Create { at, .. } = &plan
                    && crate::protect::protected_as_system(host, at) != Ok(false)
                {
                    protected += 1;
                    continue;
                }
                if let Plan::Link {
                    refusal: Some(r), ..
                }
                | Plan::Create {
                    refusal: Some(r), ..
                } = &plan
                {
                    failed += 1;
                    first_failure.get_or_insert_with(|| crate::channel::failure(id, r));
                }
                match give_room(host, id, &module_room, plan)? {
                    Some(Setup::Linked | Setup::Created) => {}
                    _ => {
                        skipped += 1;
                        continue;
                    }
                }
            }
            // a mailbox of an earlier version becomes a channel of `dms` (which attaches
            // `dms:Channel`); one without a room cannot be a channel yet
            // one `dms:adoptChannel` would refuse is passed over and reported (a failed call
            // would abort the whole run); it stays in the filter for a later run
            "channel" => {
                let Some(room) = refs(&view, "room").into_iter().next() else {
                    skipped += 1;
                    continue;
                };
                // a mailbox room protected against writing: `dms` would refuse to move the
                // channel's documents there; passed over and counted, for a run after it
                if crate::protect::protected_as_system(host, &room) != Ok(false) {
                    protected += 1;
                    continue;
                }
                // asked before every call that would adopt or set the lists again (a refused
                // call aborts the whole run); a channel whose lists fit is not called at all
                if !(crate::channel::adopted(host, &view, &room)? && !crate::channel::moving(&view))
                    && let Some(reason) = crate::channel::adopt_refusal(host, id, &view, &room)?
                {
                    failed += 1;
                    first_failure.get_or_insert_with(|| crate::channel::failure(id, reason));
                    continue;
                }
                // a move of the channel's documents under way goes on, within the budget
                let Some(answer) = crate::channel::ensure_moving(host, id, &room, &budget)? else {
                    skipped += 1;
                    continue;
                };
                // a move left half done that made progress: the next call begins with this
                // mailbox again (it stays in `withoutChannel` while `formerRooms` are left)
                let progress = answer.get("moved").and_then(Value::as_u64).unwrap_or(0) > 0
                    || answer
                        .get("align")
                        .and_then(Value::as_array)
                        .is_some_and(|a| !a.is_empty());
                // the documents the move could not align within the budget: `dms:upgradeStock`
                // or `dms:alignRooms` with these ids finishes them, a call again does not
                for d in answer
                    .get("alignLeft")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if !align_left.iter().any(|a| a == d) {
                        align_left.push(d.to_string());
                    }
                }
                // a mailbox whose move is left half done is not `done`: it counts in `moving`.
                // Only a move `dms` has pages left of (`next`) brings the next call back to it;
                // documents left unaligned alone do not (see `alignLeft`)
                if answer.get("more").and_then(Value::as_bool) == Some(true) {
                    moving += 1;
                    if progress && answer.get("next").is_some() {
                        last = before;
                        stopped = true;
                        break;
                    }
                    continue;
                }
            }
            "mailboxes" => place(WORK_DEPOSIT)?,
            "deniedMailboxes" => {
                let rid = room_id(host, WORK_DEPOSIT)?;
                // done only where it is taken out of the work room; one that does not lie there
                // (any more) is passed over, so a run again finds nothing to do
                if !lies_in(&view, &rid) {
                    passed += 1;
                    continue;
                }
                ops.push(json!({ "op": "remove", "id": id, "room": rid }));
            }
            "rooms" => match mailbox_room(host, &mb) {
                Some((room, private)) => {
                    let marked: Vec<String> = match marks.get(&mb) {
                        Some(m) => serde_json::from_value(m.clone()).unwrap_or_default(),
                        None => {
                            let m = host
                                .get_as_system(&mb)
                                .map(|v| crate::relocate::moved_from(&v))
                                .unwrap_or_default();
                            marks.insert(mb.clone(), json!(m));
                            m
                        }
                    };
                    // the mails of a mailbox linked to another room go in the phase
                    // `movedMailboxes`, as `linkMailboxRoom` moves them
                    if !marked.is_empty() {
                        passed += 1;
                        continue;
                    }
                    let left_before = tally.left_count();
                    match crate::relocate::plan(
                        host,
                        id,
                        &view,
                        &room,
                        private,
                        &[],
                        false,
                        &mut rooms,
                        &mut tally,
                    )? {
                        // a mail the carrier may not move (a type it may not place or remove
                        // outside the module room): left as it is and named in `left`, so the
                        // page's order is not refused for it
                        None if tally.left_count() > left_before => {
                            skipped += 1;
                            continue;
                        }
                        // a mail in no room its mailbox lay in before: as `followMailbox` would
                        None => {
                            ops.extend(follow_ops(host, id, &view, &room, private)?);
                            // every mail of the page, so a run again after a failed alignment
                            // still aligns
                            aligned.push(id.to_string());
                        }
                        // a mail left behind by a move of its mailbox: moved and aligned in an
                        // order of its own. A further one is begun only while half the budget is
                        // left; a large one only as the first work of a call (nothing collected
                        // for the page's order or alignments yet), which ends after its order
                        Some(plan) => {
                            let busy = moves > 0 || !ops.is_empty() || !aligned.is_empty();
                            if (plan.heavy && busy) || (moves > 0 && budget.half_spent(host)) {
                                last = before;
                                stopped = true;
                                break;
                            }
                            moves += 1;
                            let heavy = plan.heavy;
                            let out = crate::relocate::carry_out(host, plan, &budget, &mut tally)?;
                            half_done = out.state;
                            // left as it is for a protection: counted there, not as done
                            if out.protected {
                                protected += 1;
                                continue;
                            }
                            if half_done.is_some() || heavy {
                                done += 1;
                                stopped = true;
                                break;
                            }
                        }
                    }
                }
                None => {
                    skipped += 1;
                    continue;
                }
            },
            "smtp" => place(WORK_SMTP)?,
            "recheck" => ops.extend(recheck),
            "ways" => {
                let access = attr(&view, DEPOSIT, "access");
                if let Some(w) = way_for_access(access) {
                    ops.push(
                        json!({ "op": "update", "id": id, "types": { DEPOSIT: { "way": w } } }),
                    );
                }
            }
            "deposits" => {
                let way = attr(&view, DEPOSIT, "way")
                    .map(String::from)
                    .or_else(|| way_for_access(attr(&view, DEPOSIT, "access")).map(String::from));
                if let Some(room) = way.as_deref().and_then(way_room) {
                    place(room)?
                }
            }
            _ => {}
        }
        // a placing phase that found the object in place already wrote nothing: passed, not done
        if matches!(phase, "mailboxes" | "smtp" | "deposits") && ops.len() == ops_before {
            passed += 1;
            continue;
        }
        if !unprotected(host, &mut ops, ops_before) {
            aligned.retain(|a| a != id);
            protected += 1;
            continue;
        }
        done += 1;
    }
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    }
    for mail in aligned {
        align_rooms(host, &mail)?;
    }
    let next = match (stopped, last, next) {
        // a move left half done goes on with the mail's state, after the mail
        (true, Some(id), _) if half_done.is_some() => Some(format!(
            "{phase}:{id}|{}",
            half_done.take().unwrap_or_default()
        )),
        (true, Some(id), _) | (false, _, Some(id)) => Some(format!("{phase}:{id}")),
        // stopped at the first object of the page: the next call begins where this one did
        (true, None, _) => Some(format!("{phase}:{after}")),
        _ => PHASES.get(n + 1).map(|(p, _, _)| format!("{p}:")),
    };
    let mut out =
        json!({ "phase": phase, "done": done, "skipped": skipped, "passed": passed, "next": next });
    if protected > 0 {
        out["protected"] = json!(protected);
    }
    if phase == "channel" || phase == "mailboxRooms" {
        out["failed"] = json!(failed);
        if let Some(mut f) = first_failure {
            // the carrier reads every mailbox: only one the caller can read is named
            if f["mailbox"].as_str().is_some_and(|m| host.get(m).is_err()) {
                f["mailbox"] = Value::Null;
            }
            out["firstFailure"] = f;
        }
    }
    if !tally.is_empty() {
        out["mails"] = tally.answer(host);
    }
    if phase == "channel" {
        out["moving"] = json!(moving);
        if !align_left.is_empty() {
            out["alignLeft"] = json!(align_left);
        }
    }
    Ok(out)
}

/// The phase `movedMailboxes` of `prepareStock`: for each mailbox with `movedFrom` the caller may
/// write, the pass over its mails `linkMailboxRoom` makes (`mailbox::pass_mails`): mails still in
/// a room of `movedFrom` move, mails in place are aligned again, and a pass through to the end
/// empties `movedFrom`. A pass the budget leaves goes on in the next call (the cursor
/// `movedMailboxes:<mailbox before>|<state>`, always sealed); a further mailbox is begun only while
/// half the budget is left.
fn moved_page(
    host: &dyn Host,
    after: &str,
    mut pending: Option<Value>,
    limit: usize,
    following: Option<&str>,
) -> Result<Value, String> {
    const PHASE: &str = "movedMailboxes";
    let budget = Budget::start(host);
    let mut q = json!({ "where": "@mailsMoving", "limit": limit });
    if !after.is_empty() {
        q["after"] = json!(after);
    }
    let (page, next) = items(&host.query_as_system(MAILBOX, &q)?);
    let mut tally = crate::relocate::Tally::default();
    let (mut done, mut skipped, mut passed, mut protected) = (0, 0, 0, 0);
    let mut busy = false;
    let mut before = after.to_string();
    let mut stopped: Option<String> = None;
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if busy && budget.half_spent(host) {
            stopped = Some(format!("{PHASE}:{before}"));
            break;
        }
        let view = match host.get_as_system(id) {
            Ok(v) if host.may(id, "write@mail:Mailbox")? => v,
            // `may` says no for a write-protected mailbox as well (kernel 0.13.0-beta.7), and for
            // one in a protected room the caller's rights lie in: counted as protected for a
            // caller who reads the mailbox, its mails wait with the mark for the protection to go
            Ok(_) if crate::protect::mailbox_protection(host, id, id).is_some() => {
                protected += 1;
                before = id.to_string();
                continue;
            }
            _ => {
                skipped += 1;
                before = id.to_string();
                continue;
            }
        };
        let marked = crate::relocate::moved_from(&view);
        let Some(room) = refs(&view, "room")
            .into_iter()
            .next()
            .filter(|_| !marked.is_empty())
        else {
            passed += 1;
            before = id.to_string();
            continue;
        };
        let state = pending
            .take()
            .filter(|p| p.get("mailbox").and_then(Value::as_str) == Some(id));
        let pass = crate::mailbox::pass_mails(
            host,
            id,
            &room,
            &marked,
            state.as_ref(),
            busy,
            &budget,
            &mut tally,
        )?;
        busy |= pass.worked;
        if let Some(st) = pass.state {
            stopped = Some(format!("{PHASE}:{before}|{st}"));
            break;
        }
        done += 1;
        before = id.to_string();
    }
    let next = match (stopped, next) {
        (Some(c), _) => Some(c),
        (None, Some(n)) => Some(format!("{PHASE}:{n}")),
        (None, None) => following.map(|p| format!("{p}:")),
    };
    let mut out =
        json!({ "phase": PHASE, "done": done, "skipped": skipped, "passed": passed, "next": next });
    if protected > 0 {
        out["protected"] = json!(protected);
    }
    if !tally.is_empty() {
        out["mails"] = tally.answer(host);
    }
    Ok(out)
}
