//! Mailboxes as inbound channels of `dms`. `mail:Mailbox` is a facet of `dms:Channel`: one object
//! carries both. A new mailbox is created by the carrier `system` with its channel part (`name`,
//! `kind` `mailbox`, `state` `active`; no room link, no ingest lists, no channel readers), and in
//! the same operation, once the mailbox lies in its own room, `dms:adoptChannel` (called as the
//! carrier) links the channel's room and sets what an importer must be allowed to create
//! (`ingestTypes`) and where (`ingestRooms`). Whenever the room of a mailbox changes the module
//! calls it again, so the lists follow. Mailboxes of earlier versions become channels the same
//! way: `dms` attaches `dms:Channel` itself (the module may not attach it), from the phase
//! `channel` of `prepareStock` (the lifecycle hook `setup` only reports them as `pendingChannels`).
//!
//! The channel's `state` decides two things: `import` refuses a `paused` channel
//! (`dms.channel_paused`) and a `retired` one (`dms.channel_retired`), with the same error ids as
//! the `import` of `dms`; sending (`send`, `sendRendered`, `sendJob`) refuses only a `retired` one
//! (`mail.mailbox_retired`): `paused` stops only the inbound direction.

use serde_json::{Value, json};

use crate::import::part;
use crate::{ATTACHMENT, Host, MAIL, MAILBOX, error};

/// The channel type of `dms`, which `mail:Mailbox` requires.
pub const CHANNEL: &str = "dms:Channel";
/// Makes an object of another module a channel, or sets its ingest lists again (between modules
/// only, called as the module's carrier).
pub const ADOPT_CHANNEL: &str = "dms:adoptChannel";
/// Whether the caller may deliver into a channel (`{channel}` → `{ok}`), called in the caller's
/// identity.
pub const MAY_INGEST: &str = "dms:mayIngest";
/// The kind of channel a mailbox is.
pub const KIND_MAILBOX: &str = "mailbox";
/// What an importer creates in a mailbox: mails and their attachments.
pub const INGEST_TYPES: [&str; 2] = [MAIL, ATTACHMENT];
/// The end at which a channel points to its room.
pub const END_CHANNEL_ROOM: &str = "channelRoom";
/// The other end, at the room: the channels whose room it is.
pub const END_ROOM_CHANNELS: &str = "channel";
/// The error id a mailbox passed over by `prepareStock` is reported with.
pub const NOT_ADOPTABLE: &str = "mail.channel_not_adoptable";

/// The channel part a new mailbox is created with: its name, the kind, `active`. Nothing else: the
/// room and the lists are set by `dms:adoptChannel`, which only the carrier of `dms` may.
pub fn new_part(name: &str) -> Value {
    json!({ "name": name, "kind": KIND_MAILBOX, "state": "active" })
}

/// The state of a mailbox's channel, from a view that shows the `dms:Channel` part (none for a
/// mailbox not yet adopted, or a view without that part).
pub fn state(view: &Value) -> Option<String> {
    part(view, CHANNEL)
        .and_then(|a| a.get("state"))
        .and_then(Value::as_str)
        .map(String::from)
}

/// Whether a mailbox of a mailbox connection: its mails are created in `mail-private` and placed
/// in its room.
pub(crate) fn of_connection(view: &Value) -> bool {
    part(view, MAILBOX)
        .and_then(|a| a.get("connection"))
        .and_then(Value::as_str)
        .is_some_and(|c| !c.is_empty())
}

/// The rooms `import` creates mails and attachments in for a mailbox with room `room`: that room,
/// or only `mail-private` for a mailbox of a mailbox connection (its mails are created there and
/// placed in the mailbox's room by the carrier). `dms` lets deliver only who may create in every
/// room named, and an importer of a connection (`mail:fetcher`) holds its rights in `mail-private`,
/// not in the connection's room.
pub fn ingest_rooms(host: &dyn Host, room: &str, connection: bool) -> Result<Vec<String>, String> {
    if connection {
        return Ok(vec![crate::work::room_id(host, crate::work::PRIVATE_ROOM)?]);
    }
    Ok(vec![room.to_string()])
}

/// Calls `dms:adoptChannel` as the carrier for mailbox `id` (name `name`) in room `room`, with the
/// mail types and the rooms its import creates in. Only where the kernel offers the operation (a
/// failed call aborts the whole order); returns whether it was called. One call: a move of the
/// channel's documents it begins (a mailbox moved to another room) goes on in `linkMailboxRoom`
/// or the phase `channel` of `prepareStock`.
pub fn adopt(
    host: &dyn Host,
    id: &str,
    name: &str,
    room: &str,
    connection: bool,
) -> Result<bool, String> {
    let budget = crate::work::Budget::start(host);
    Ok(adopt_answer(host, id, name, room, connection, &budget, false)?.is_some())
}

/// Most calls of `dms:adoptChannel` per adoption while it answers `more` (a channel moved to
/// another room: `dms` takes its documents out of the old room one page of 100 per call). What is
/// left then is taken up by the next adoption of the mailbox in `linkMailboxRoom` or the phase
/// `channel` of `prepareStock`, which go on with a channel whose `formerRooms` are not empty
/// (`moving`).
pub const MAX_ADOPT_CALLS: usize = 10;

/// Most names of documents `dms:adoptChannel` passed over (`skipped`) an answer keeps, summed over
/// its calls; `skippedCount` counts them all.
pub const MAX_SKIPPED_NAMES: usize = 100;

/// As `adopt`, but returns the answer of `dms:adoptChannel` (none where it was not called). With
/// `follow`, while it answers `more` (dms 0.7.0-alpha.6 and later, a channel moved to another room)
/// the call is repeated with its `next`, passed unchanged, at most `MAX_ADOPT_CALLS` times and
/// only while half of `budget` is left; the documents each answer names in `align` (with loose
/// images or parts) are then aligned (`dms:alignRooms`) while `budget` lasts. The answer is the
/// first one (`rehomed`), with `moved` and `skippedCount` summed over the calls, `skipped` the
/// names of all calls (at most `MAX_SKIPPED_NAMES`), `align` all documents named, `alignLeft`
/// those the budget left unaligned, and `more` (with `next` when calls of `dms:adoptChannel` are
/// left) when anything is left.
fn adopt_answer(
    host: &dyn Host,
    id: &str,
    name: &str,
    room: &str,
    connection: bool,
    budget: &crate::work::Budget,
    follow: bool,
) -> Result<Option<Value>, String> {
    if !host.offers(ADOPT_CHANNEL) {
        return Ok(None);
    }
    let mut params = json!({
        "id": id, "kind": KIND_MAILBOX, "name": name, "room": room,
        "ingestTypes": INGEST_TYPES, "ingestRooms": ingest_rooms(host, room, connection)?,
    });
    let mut first: Option<Value> = None;
    let (mut moved, mut skipped) = (0, 0);
    let mut skipped_names: Vec<Value> = vec![];
    let mut align: Vec<String> = vec![];
    let mut left: Option<Value> = None;
    for n in 0..MAX_ADOPT_CALLS {
        if n > 0 && budget.half_spent(host) {
            break;
        }
        let answer = host.call_as_system(ADOPT_CHANNEL, &params)?;
        moved += answer.get("moved").and_then(Value::as_u64).unwrap_or(0);
        skipped += answer
            .get("skippedCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        for s in answer
            .get("skipped")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if skipped_names.len() < MAX_SKIPPED_NAMES && !skipped_names.contains(s) {
                skipped_names.push(s.clone());
            }
        }
        for d in answer
            .get("align")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !align.iter().any(|a| a == d) {
                align.push(d.to_string());
            }
        }
        let more = answer.get("more").and_then(Value::as_bool) == Some(true);
        let next = answer.get("next").filter(|n| n.is_object()).cloned();
        first.get_or_insert(answer);
        match (more, next) {
            // the parameters of the next call, as `dms` handed them out
            (true, Some(n)) => {
                left = Some(n.clone());
                params = n;
                if !follow {
                    break;
                }
            }
            // a `more` without `next` would only repeat the same call
            _ => {
                left = None;
                break;
            }
        }
    }
    let align_left = crate::work::align_within(host, &align, Some(budget))?;
    if !align_left.is_empty() {
        eprintln!(
            "mail: the move of mailbox {id} left {} document(s) unaligned",
            align_left.len()
        );
    }
    let mut out = first.unwrap_or_else(|| json!({}));
    if moved > 0 || skipped > 0 || !align.is_empty() || left.is_some() {
        out["moved"] = json!(moved);
        out["skippedCount"] = json!(skipped);
        if out.get("skipped").is_some() || !skipped_names.is_empty() {
            out["skipped"] = json!(skipped_names);
        }
        out["align"] = json!(align);
        if !align_left.is_empty() {
            out["alignLeft"] = json!(align_left);
        }
        out["more"] = json!(left.is_some() || !align_left.is_empty());
        match left {
            Some(n) => out["next"] = n,
            None => {
                if let Some(o) = out.as_object_mut() {
                    o.remove("next");
                }
            }
        }
    }
    Ok(Some(out))
}

fn strings(v: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = v
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether the mailbox (`view`, read as the carrier) is a channel with a room and the ingest lists
/// a mailbox in `room` needs. A move under way (`moving`) does not count here: the everyday callers
/// (creating mailboxes, `setup`) only make sure of the lists.
pub fn adopted(host: &dyn Host, view: &Value, room: &str) -> Result<bool, String> {
    let Some(c) = part(view, CHANNEL) else {
        return Ok(false);
    };
    let has_room = view
        .get("references")
        .and_then(|r| r.get(END_CHANNEL_ROOM))
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    let mut want_rooms = ingest_rooms(host, room, of_connection(view))?;
    want_rooms.sort();
    let mut want_types: Vec<String> = INGEST_TYPES.iter().map(|t| t.to_string()).collect();
    want_types.sort();
    Ok(has_room
        && strings(c.get("ingestRooms")) == want_rooms
        && strings(c.get("ingestTypes")) == want_types)
}

/// Whether a move of the mailbox's channel is under way (`formerRooms` of dms 0.7.0-alpha.6: the
/// rooms of a move whose documents are not through yet; `dms:adoptChannel` with the channel's room
/// goes on with them).
pub fn moving(view: &Value) -> bool {
    part(view, CHANNEL)
        .and_then(|c| c.get("formerRooms"))
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
}

/// Adopts mailbox `id` in room `room` unless it is a channel with the right lists already (read
/// as the carrier): a repeat call changes nothing then. A move under way is left to
/// `ensure_moving`. Returns whether it called.
pub fn ensure(host: &dyn Host, id: &str, room: &str) -> Result<bool, String> {
    if !host.offers(ADOPT_CHANNEL) {
        return Ok(false);
    }
    let view = host.get_as_system(id)?;
    if adopted(host, &view, room)? {
        return Ok(false);
    }
    let budget = crate::work::Budget::start(host);
    Ok(adopt_with(host, id, &view, room, &budget, false)?.is_some())
}

/// As `ensure`, but goes on with a move under way too (`moving`), calling `dms:adoptChannel` again
/// while it answers `more`, within `budget` (`adopt_answer`); returns its answer (none where it
/// was not called). Only `linkMailboxRoom` and the phase `channel` of `prepareStock` carry moves
/// on; an answer with `more` tells them to call again.
pub fn ensure_moving(
    host: &dyn Host,
    id: &str,
    room: &str,
    budget: &crate::work::Budget,
) -> Result<Option<Value>, String> {
    if !host.offers(ADOPT_CHANNEL) {
        return Ok(None);
    }
    let view = host.get_as_system(id)?;
    if adopted(host, &view, room)? && !moving(&view) {
        return Ok(None);
    }
    adopt_with(host, id, &view, room, budget, true)
}

fn adopt_with(
    host: &dyn Host,
    id: &str,
    view: &Value,
    room: &str,
    budget: &crate::work::Budget,
    follow: bool,
) -> Result<Option<Value>, String> {
    let name = part(view, MAILBOX)
        .and_then(|a| a.get("name"))
        .and_then(Value::as_str)
        .unwrap_or(id)
        .to_string();
    adopt_answer(host, id, &name, room, of_connection(view), budget, follow)
}

/// Whether an answer of `dms:adoptChannel` says it moved the channel's own room (`channelRoom`)
/// to the room given (`rehomed: true`).
pub fn rehomed(answer: Option<&Value>) -> bool {
    answer
        .and_then(|a| a.get("rehomed"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Sending from a mailbox whose channel is `retired` is refused (`mail.mailbox_retired`); a
/// `paused` channel still sends. The state is read as the carrier.
pub fn refuse_retired(host: &dyn Host, mailbox: &str) -> Result<(), String> {
    let st = host.get_as_system(mailbox).ok().and_then(|v| state(&v));
    if st.as_deref() == Some("retired") {
        return Err(error(
            "mail.mailbox_retired",
            "the mailbox is retired: nothing is sent from it any more",
            json!({ "mailbox": mailbox, "hint": "send from another mailbox, or let an administrator set the mailbox's channel active again" }),
        ));
    }
    Ok(())
}

/// The refusal of an import into a channel that is `paused` or `retired`, with the error ids of
/// `dms` (a client reads the same classes whichever import stores into the channel); none for
/// any other state.
pub fn refuse_import(mailbox: &str, state: Option<&str>) -> Result<(), String> {
    match state {
        Some("paused") => Err(error(
            "dms.channel_paused",
            "the mailbox is paused: it takes no mails for now",
            json!({ "id": mailbox, "hint": "try again later with the same item; an administrator resumes the channel" }),
        )),
        Some("retired") => Err(error(
            "dms.channel_retired",
            "the mailbox is retired: it takes no mails any more",
            json!({ "id": mailbox, "hint": "configure the importer with a mailbox in use" }),
        )),
        _ => Ok(()),
    }
}

/// Why `dms:adoptChannel` would refuse to make mailbox `id` (`view`, read as the carrier) a channel
/// at its room `room`, as far as the module can tell before calling; `None` when it knows of no
/// refusal. A call that fails aborts the whole order, also when the module catches the error, so a
/// run over many mailboxes (the phases `mailboxRooms` and `channel` of `prepareStock`)
/// asks first and passes over a mailbox that would be refused, instead of failing for all. The
/// checks follow those of `dms:adoptChannel`: the carrier may write each type of the mailbox
/// outside `dms` (`not_writable`); the mailbox lies in `room` (`not_in_room`); the carrier reads
/// `room` (`room_unreadable`), which lies below another room (`root_room`) and is the room of no
/// other channel (`room_of_another_channel`).
pub fn adopt_refusal(
    host: &dyn Host,
    id: &str,
    view: &Value,
    room: &str,
) -> Result<Option<&'static str>, String> {
    if let Some(r) = write_refusal(host, id, view)? {
        return Ok(Some(r));
    }
    if !crate::work::rooms_of(view).iter().any(|r| r == room) {
        return Ok(Some("not_in_room"));
    }
    let Ok(room_view) = host.get_as_system(room) else {
        return Ok(Some("room_unreadable"));
    };
    if crate::freeze::refs(&room_view, "parent").is_empty() {
        return Ok(Some("root_room"));
    }
    for c in crate::freeze::refs(&room_view, END_ROOM_CHANNELS) {
        if c != id
            && host.get_as_system(&c).is_ok_and(|v| {
                part(&v, CHANNEL).is_some()
                    && crate::freeze::refs(&v, END_CHANNEL_ROOM)
                        .iter()
                        .any(|r| r == room)
            })
        {
            return Ok(Some("room_of_another_channel"));
        }
    }
    Ok(None)
}

/// The first check of `adopt_refusal`: the carrier may write each type of the mailbox outside
/// `dms` (`not_writable`).
pub fn write_refusal(
    host: &dyn Host,
    id: &str,
    view: &Value,
) -> Result<Option<&'static str>, String> {
    let own: Vec<&str> = view
        .get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("type").and_then(Value::as_str))
        .filter(|t| !t.starts_with("dms:"))
        .collect();
    if own.is_empty() {
        return Ok(Some("not_writable"));
    }
    for t in own {
        if !host.may_as_system(id, &format!("write@{t}"))? {
            return Ok(Some("not_writable"));
        }
    }
    Ok(None)
}

/// A mailbox passed over because `dms:adoptChannel` would refuse it, for an answer.
pub fn failure(id: &str, reason: &str) -> Value {
    json!({ "mailbox": id, "error": NOT_ADOPTABLE, "reason": reason })
}
