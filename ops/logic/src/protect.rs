//! Rooms protected against writing (kernel 0.13.0-beta.6, stricter from 0.13.0-beta.7). A
//! protected room on the path of a placement lets that placement count for reading only: every
//! write there is refused by the kernel with `room.protected` (403, `params.room` the protecting
//! room, `params.art` the art), and `may` answers `false` for it. From kernel 0.13.0-beta.7 only an
//! object's own placements (created, placed or moved there) lift a protection: an object none of
//! whose own placements lies outside a protected area, and that lies in one (also through its
//! whole or a placement rule), is write-protected. It is then neither written, frozen, hidden nor
//! placed or moved anywhere else, and its view names the protecting room in `protectedBy`
//! (feature `object-protected-by`), the same room for every caller and the same room a refusal
//! names.
//!
//! The module asks `may` before it writes, to answer with an error of its own instead of letting a
//! refused order abort the call; under a protection that check would turn the kernel's
//! `room.protected` into a refusal of the module (`mail.not_a_mail`, `mail.not_importer`, …), and
//! a drone would take the protection for a missing right or a gone object. So where such a check
//! refuses, the module reads `protectedBy` of the object and, when it is set, answers the kernel's
//! `room.protected` with that room instead. An object that is not write-protected still refuses a
//! caller whose rights lie only inside a protected area (the kernel answers `room.protected`
//! there too, without `protectedBy`): for such an object the module asks the kernel whether a
//! room of the object is protected (`room-protection`, in the caller's identity).
//!
//! Only a caller who reads the object learns of the protection: one who does not gets the
//! module's refusal as before, which tells it nothing. The protection of a room is read in the
//! caller's identity; the kernel answers it only to a caller who reads the room or may protect it,
//! and a drone or a clerk assigned without a room reads the mailbox but not its room. So for a
//! room of the module's own (below `mail` or `mail-private`) that the caller cannot ask about, the
//! module reads the protection as its carrier: whoever reads the object learns no more than the
//! kernel's own refusal of the write would tell. Any other room the caller cannot ask about counts
//! as not protected. Unlike the kernel, which gives a caller who would lack the right anyway its
//! usual refusal, the module cannot tell whether the caller would hold the right without the
//! protection: a caller who reads the object and lacks the right as well gets `room.protected`
//! too. Its `params` are the module's (`room`, `art`, `id`, `hint`), not the kernel's
//! (`type`, `op_index`). `room.protected` is transient: the drone reports again once the protection
//! is lifted, and never redoes the work outside (the append, the send, the rendering) because of it.
//!
//! The runs over the stock (`prepareStock`, `freezeReady`, `freezeStock`, `convertStock`, the
//! passes of `linkMailboxRoom`) write as the carrier and must not fail or stall at one protected
//! object: they pass over what `protected_by` or `blocking` finds, count it, move their cursor on,
//! and find it again once the protection is lifted.

use serde_json::{Value, json};

use crate::Host;
use crate::import::part;
use crate::work::rooms_of;

/// The kernel's error id for a write into a protected room.
pub const PROTECTED: &str = "room.protected";

/// Whether object `id` is write-protected (its `protectedBy`, read as the carrier). Asked where
/// `may` said no: from kernel 0.13.0-beta.7 it answers `false` for a write-protected object, so a
/// run tells a protection from a missing right by it and counts the object as `protected`.
pub(crate) fn write_protected(host: &dyn Host, id: &str) -> bool {
    host.get_as_system(id)
        .is_ok_and(|v| protected_by(&v).is_some())
}

/// The kernel's refusal `room.protected` for a write of art `art` (as `may` takes it, `write@…`
/// or `create@…`; the refusal names the art alone) on object `id`, when the caller reads `id`
/// and one of the rooms it lies in (or the room itself, for a room) is protected; `None`
/// otherwise, and the caller answers with its own refusal.
pub(crate) fn refusal(host: &dyn Host, id: &str, art: &str) -> Option<String> {
    let view = host.get(id).ok()?;
    // write-protected: the kernel names the room, the same for every caller
    if let Some(by) = protected_by(&view) {
        return Some(protected_error(by, art, id));
    }
    // not write-protected, but the caller's rights may lie only inside a protected area
    let rooms = if part(&view, crate::ROOM).is_some() {
        vec![id.to_string()]
    } else {
        rooms_of(&view)
    };
    refusal_at(host, &rooms, id, art)
}

/// `refusal` for the rooms `rooms` an object of the caller's (`id`) would be written in, for
/// a create in a mailbox's room (`import`); the caller has read `id` already.
pub(crate) fn refusal_at(host: &dyn Host, rooms: &[String], id: &str, art: &str) -> Option<String> {
    refused_at(host, rooms, id, art, false)
}

/// `room.protected` for a caller who reads mailbox `mailbox` (`view`) and was refused a create of
/// art `art` there: a protected room the mailbox's mails go to (its room, and `mail-private` for
/// a mailbox of a mailbox connection), as `import` finds it. The kernel counts a right under a
/// protection only along a path outside protected rooms, so a caller whose rights lie only inside
/// the protected area is refused there. `params.id` is `named`, the id the caller gave (the
/// mailbox, or the mail of `addSource`): a reader of the mailbox learns that the mailbox is
/// protected, and no id it did not give. `None` when no such room is protected; the caller
/// answers with its own refusal.
pub(crate) fn mailbox_refusal(
    host: &dyn Host,
    mailbox: &str,
    view: &Value,
    art: &str,
    named: &str,
) -> Option<String> {
    let home = crate::work::mailbox_home(host, mailbox, view)?;
    let mut rooms = vec![home];
    if crate::channel::of_connection(view)
        && let Ok(p) = crate::work::room_id(host, crate::work::PRIVATE_ROOM)
    {
        rooms.push(p);
    }
    refusal_at(host, &rooms, named, art)
}

/// `room.protected` for a caller who reads mailbox `id` and was refused a write of art `art` at
/// it: a protected room the mailbox lies in (read as the carrier, the module's work rooms left
/// out, where no person holds rights) or the room it points to. Asked only after `may` said no,
/// so never where the kernel would allow the write. A mailbox that also lies in an unprotected
/// room carries no `protectedBy`, yet a caller whose rights lie only inside a protected room is
/// refused: the kernel counts a right under a protection only along a path outside protected
/// rooms. A caller that checks `protectedBy` asks it first.
pub(crate) fn mailbox_write_refusal(host: &dyn Host, id: &str, art: &str) -> Option<String> {
    mailbox_write_refusal_named(host, id, art, id)
}

/// `room.protected` for a caller that `may` refused `write@mail:Mailbox` at mailbox `mailbox`,
/// when it reads the mailbox: the mailbox is write-protected (`protectedBy`), or a protected room
/// it lies in or points to keeps the caller's right from counting (`mailbox_write_refusal`).
/// `params.id` is `named`, the id the caller gave (the mailbox, or a mail of it the caller reads
/// as well). `None` for a caller who does not read the mailbox, or when no protection is found:
/// the caller answers with its own refusal, and a run counts the object as `skipped`.
pub(crate) fn mailbox_protection(host: &dyn Host, mailbox: &str, named: &str) -> Option<String> {
    let view = host.get(mailbox).ok()?;
    if let Some(by) = protected_by(&view) {
        return Some(protected_error(by, "write", named));
    }
    mailbox_write_refusal_named(host, mailbox, "write@mail:Mailbox", named)
}

fn mailbox_write_refusal_named(
    host: &dyn Host,
    id: &str,
    art: &str,
    named: &str,
) -> Option<String> {
    let sys = host.get_as_system(id).ok()?;
    let work = crate::work::work_ids(host);
    let mut rooms: Vec<String> = crate::work::mailbox_room(host, id)
        .map(|(r, _)| vec![r])
        .unwrap_or_default();
    for r in rooms_of(&sys) {
        if !work.contains(&r) && !rooms.contains(&r) {
            rooms.push(r);
        }
    }
    refusal_at(host, &rooms, named, art)
}

/// `refusal_at` for a work room of the module (`room`, its id), whose protection the carrier
/// `system` reads (it holds `protect` on the module's own rooms; a drone need not read the room
/// it reports in). Asked only where the drone's marker there was refused: the protection of a
/// room of the module's own tells nothing about the objects in it.
pub(crate) fn refusal_at_work_room(
    host: &dyn Host,
    room: &str,
    id: &str,
    art: &str,
) -> Option<String> {
    refused_at(host, &[room.to_string()], id, art, true)
}

fn refused_at(
    host: &dyn Host,
    rooms: &[String],
    id: &str,
    art: &str,
    as_system: bool,
) -> Option<String> {
    rooms.iter().find_map(|room| {
        let p = if as_system {
            host.room_protection_as_system(room)
        } else {
            host.room_protection(room).or_else(|e| {
                if module_own(host, room) {
                    host.room_protection_as_system(room)
                } else {
                    Err(e)
                }
            })
        }
        .ok()?;
        (p.get("protected").and_then(Value::as_bool) == Some(true)).then(|| {
            let by = p
                .get("protectedBy")
                .and_then(Value::as_str)
                .unwrap_or(room.as_str());
            protected_error(by, art, id)
        })
    })
}

/// The module's `room.protected` for a write of art `art` (the art alone, `write@…` cut) on `id`,
/// `by` the protecting room.
pub(crate) fn protected_error(by: &str, art: &str, id: &str) -> String {
    let art = art.split('@').next().unwrap_or(art);
    crate::error(
        PROTECTED,
        "the room is protected against writing",
        json!({ "room": by, "art": art, "id": id,
            "hint": "report again once the protection is lifted; do not redo the work outside" }),
    )
}

/// The protected room that keeps the object of `view` from being written (`protectedBy`, kernel
/// 0.13.0-beta.7, feature `object-protected-by`); `None` when it is not write-protected.
pub(crate) fn protected_by(view: &Value) -> Option<&str> {
    view.get("protectedBy").and_then(Value::as_str)
}

/// Whether the kernel refused a write with `room.protected`.
pub(crate) fn is_protected(e: &str) -> bool {
    crate::mailbox::error_id(e).as_deref() == Some(PROTECTED)
}

/// The protected room that would make the kernel refuse operations `ops` of the carrier, or
/// `None`: an object an operation names (`id`) that is write-protected (its `protectedBy`, read
/// as the carrier), or a room an operation creates in, places into, removes from or moves out
/// of that is protected (or whose protection cannot be read now). Local names of the same order
/// are no objects yet and pass (`room.unknown`). For the runs over the stock, which pass over such
/// an object instead of letting the refusal abort their order.
pub(crate) fn blocking(host: &dyn Host, ops: &[Value]) -> Option<String> {
    let mut objects: Vec<String> = vec![];
    let mut rooms: Vec<String> = vec![];
    for op in ops {
        if let Some(id) = op.get("id").and_then(Value::as_str)
            && !objects.iter().any(|o| o == id)
        {
            objects.push(id.to_string());
            if let Ok(v) = host.get_as_system(id)
                && let Some(by) = protected_by(&v)
            {
                return Some(by.to_string());
            }
        }
        let kind = op.get("op").and_then(Value::as_str).unwrap_or("");
        if !matches!(kind, "create" | "place" | "remove" | "move") {
            continue;
        }
        for key in ["room", "from"] {
            let Some(r) = op.get(key).and_then(Value::as_str) else {
                continue;
            };
            if rooms.iter().any(|o| o == r) {
                continue;
            }
            rooms.push(r.to_string());
            match protected_as_system(host, r) {
                Ok(false) => {}
                // a local name of the order is no room yet
                Err(e) if crate::mailbox::error_id(&e).as_deref() == Some("room.unknown") => {}
                _ => return Some(r.to_string()),
            }
        }
    }
    None
}

/// Whether `room` is one of the module's own rooms: `mail`, `mail-private` or a room below them,
/// read as the carrier.
fn module_own(host: &dyn Host, room: &str) -> bool {
    [crate::work::MODULE_ROOM, crate::work::PRIVATE_ROOM]
        .iter()
        .any(|name| {
            crate::work::room_id(host, name)
                .and_then(|r| crate::work::within(host, room, &r))
                .unwrap_or(false)
        })
}

/// Whether `room` is protected against writing (by itself or a room above it), read as the
/// carrier: for a write of the module's own, such as a lifecycle hook's, that would otherwise be
/// refused by the kernel and abort its order. `Err` when the protection cannot be read.
pub(crate) fn protected_as_system(host: &dyn Host, room: &str) -> Result<bool, String> {
    host.room_protection_as_system(room)
        .map(|p| p.get("protected").and_then(Value::as_bool) == Some(true))
}

/// The module's refusal `refused`, or `room.protected` when `refusal` finds a protection.
pub(crate) fn or_refused(host: &dyn Host, id: &str, art: &str, refused: String) -> String {
    refusal(host, id, art).unwrap_or(refused)
}
