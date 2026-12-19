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

/// The step of the lifecycle hook `setup`: mailboxes of earlier versions that have a room but no
/// `dms:Channel` yet (filter `channelToAdopt`) become channels, as the carrier, at most
/// `SETUP_PAGE` per call and within the time budget. Returns `(adopted, more)`. `more` only when
/// this call made progress (a mailbox that carried no channel before and does after): the kernel
/// calls `setup` again at once while it answers `more`, so a call that adopted nothing never asks
/// for another.
pub fn adopt_stock(host: &dyn Host) -> Result<(usize, bool), String> {
    if !host.offers(ADOPT_CHANNEL) {
        return Ok((0, false));
    }
    let budget = crate::work::Budget::start(host);
    let (page, next) = crate::import::items(&host.query_as_system(
        MAILBOX,
        &json!({ "where": "@channelToAdopt", "limit": SETUP_PAGE }),
    )?);
    let mut done = 0;
    let mut stopped = false;
    for (n, item) in page.iter().enumerate() {
        if n > 0 && budget.spent(host) {
            stopped = true;
            break;
        }
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let view = host.get_as_system(id)?;
        if part(&view, CHANNEL).is_some() {
            continue;
        }
        let Some(room) = crate::freeze::refs(&view, "room").into_iter().next() else {
            continue;
        };
        let name = part(&view, MAILBOX)
            .and_then(|a| a.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        adopt(host, id, &name, &room, of_connection(&view))?;
        // progress only if the mailbox now is a channel: otherwise the next call would meet it again
        if host
            .get_as_system(id)
            .is_ok_and(|v| part(&v, CHANNEL).is_some())
        {
            done += 1;
        }
    }
    let left = stopped || next.is_some();
    Ok((done, left && done > 0))
}
