//! Mailboxes as inbound channels of `dms`. `mail:Mailbox` is a facet of `dms:Channel`: one object
//! carries both. A new mailbox is created by the carrier `system` with its channel part (`name`,
//! `kind` `mailbox`, `state` `active`; no room link, no ingest lists, no channel readers), and in
//! the same operation, once the mailbox lies in its own room, `dms:adoptChannel` (called as the
//! carrier) links the channel's room and sets what an importer must be allowed to create
//! (`ingestTypes`) and where (`ingestRooms`). Whenever the room of a mailbox changes the module
//! calls it again, so the lists follow. Mailboxes of earlier versions become channels the same
//! way: `dms` attaches `dms:Channel` itself (the module may not attach it), from the lifecycle hook
//! `setup` and the phase `channel` of `prepareStock`.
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
/// The error id a mailbox passed over by `setup` or `prepareStock` is reported with.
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
fn of_connection(view: &Value) -> bool {
    part(view, MAILBOX)
        .and_then(|a| a.get("connection"))
        .and_then(Value::as_str)
        .is_some_and(|c| !c.is_empty())
}

/// The rooms `import` creates mails and attachments in for a mailbox with room `room`: that room,
/// and `mail-private` for a mailbox of a mailbox connection.
pub fn ingest_rooms(host: &dyn Host, room: &str, connection: bool) -> Result<Vec<String>, String> {
    let mut rooms = vec![room.to_string()];
    if connection {
        let private = crate::work::room_id(host, crate::work::PRIVATE_ROOM)?;
        if private != room {
            rooms.push(private);
        }
    }
    Ok(rooms)
}

/// Calls `dms:adoptChannel` as the carrier for mailbox `id` (name `name`) in room `room`, with the
/// mail types and the rooms its import creates in. Only where the kernel offers the operation (a
/// failed call aborts the whole order); returns whether it was called.
pub fn adopt(
    host: &dyn Host,
    id: &str,
    name: &str,
    room: &str,
    connection: bool,
) -> Result<bool, String> {
    if !host.offers(ADOPT_CHANNEL) {
        return Ok(false);
    }
    let params = json!({
        "id": id, "kind": KIND_MAILBOX, "name": name, "room": room,
        "ingestTypes": INGEST_TYPES, "ingestRooms": ingest_rooms(host, room, connection)?,
    });
    host.call_as_system(ADOPT_CHANNEL, &params)?;
    Ok(true)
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
/// a mailbox in `room` needs.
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

/// Adopts mailbox `id` in room `room` unless it is a channel with the right lists already (read
/// as the carrier): a repeat call changes nothing then. Returns whether it called.
pub fn ensure(host: &dyn Host, id: &str, room: &str) -> Result<bool, String> {
    if !host.offers(ADOPT_CHANNEL) {
        return Ok(false);
    }
    let view = host.get_as_system(id)?;
    if adopted(host, &view, room)? {
        return Ok(false);
    }
    let name = part(&view, MAILBOX)
        .and_then(|a| a.get("name"))
        .and_then(Value::as_str)
        .unwrap_or(id)
        .to_string();
    adopt(host, id, &name, room, of_connection(&view))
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

/// Most mailboxes `setup` adopts in one call.
pub const SETUP_PAGE: usize = 50;

/// Why `dms:adoptChannel` would refuse to make mailbox `id` (`view`, read as the carrier) a channel
/// at its room `room`, as far as the module can tell before calling; `None` when it knows of no
/// refusal. A call that fails aborts the whole order, also when the module catches the error, so a
/// run over many mailboxes (the lifecycle hook `setup`, the phase `channel` of `prepareStock`)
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

/// A mailbox passed over because `dms:adoptChannel` would refuse it, for an answer.
pub fn failure(id: &str, reason: &str) -> Value {
    json!({ "mailbox": id, "error": NOT_ADOPTABLE, "reason": reason })
}

/// What one call of `adopt_stock` did.
#[derive(Debug, Default)]
pub struct AdoptRun {
    /// Mailboxes made channels.
    pub adopted: usize,
    /// Mailboxes passed over because `dms:adoptChannel` would refuse them (`adopt_refusal`); they
    /// stay in `channelToAdopt` for the phase `channel` of `prepareStock`.
    pub failed: usize,
    /// The first of them (`failure`).
    pub first_failure: Option<Value>,
    /// The last mailbox handled: the next call starts after it.
    pub after: Option<String>,
    /// Whether mailboxes are left after `after`.
    pub more: bool,
}

/// The step of the lifecycle hook `setup`: mailboxes of earlier versions that have a room but no
/// `dms:Channel` yet (filter `channelToAdopt`), after the mailbox `after`, become channels, as the
/// carrier, at most `SETUP_PAGE` per call and within the time budget. A mailbox `dms:adoptChannel`
/// would refuse (`adopt_refusal`) is passed over and counted (`failed`), never called: a failed
/// call would fail the hook, and the kernel then holds the module back in the tenant. `more` only
/// when mailboxes are left and this call handled at least one, so `after` moved on: the kernel
/// calls `setup` again at once while it answers `more`, and each call starts after the last
/// mailbox handled, so a page of passed-over mailboxes never comes back.
pub fn adopt_stock(host: &dyn Host, after: Option<&str>) -> Result<AdoptRun, String> {
    let mut run = AdoptRun::default();
    if !host.offers(ADOPT_CHANNEL) {
        return Ok(run);
    }
    let budget = crate::work::Budget::start(host);
    let mut q = json!({ "where": "@channelToAdopt", "limit": SETUP_PAGE });
    if let Some(a) = after.filter(|a| !a.is_empty()) {
        q["after"] = json!(a);
    }
    let (page, next) = crate::import::items(&host.query_as_system(MAILBOX, &q)?);
    let mut stopped = false;
    for (n, item) in page.iter().enumerate() {
        if n > 0 && budget.spent(host) {
            stopped = true;
            break;
        }
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        run.after = Some(id.to_string());
        let view = host.get_as_system(id)?;
        if part(&view, CHANNEL).is_some() {
            continue;
        }
        let Some(room) = crate::freeze::refs(&view, "room").into_iter().next() else {
            continue;
        };
        if let Some(reason) = adopt_refusal(host, id, &view, &room)? {
            run.failed += 1;
            run.first_failure.get_or_insert_with(|| failure(id, reason));
            continue;
        }
        let name = part(&view, MAILBOX)
            .and_then(|a| a.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        adopt(host, id, &name, &room, of_connection(&view))?;
        if host
            .get_as_system(id)
            .is_ok_and(|v| part(&v, CHANNEL).is_some())
        {
            run.adopted += 1;
        }
    }
    run.more = (stopped || next.is_some()) && run.after.is_some();
    Ok(run)
}
