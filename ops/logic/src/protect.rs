//! Rooms protected against writing (kernel 0.13.0-beta.6). A protected room on the path of a
//! placement lets that placement count for reading only: every write there is refused by the
//! kernel with `room.protected` (403, `params.room` the protecting room, `params.art` the art),
//! and `may` answers `false` for it. The module asks `may` before it writes, to answer with an
//! error of its own instead of letting a refused order abort the call; under a protection that
//! check would turn the kernel's `room.protected` into a refusal of the module (`mail.not_a_mail`,
//! `mail.not_importer`, …), and a drone would take the protection for a missing right or a gone
//! object. So where such a check refuses, the module asks the kernel whether a room of the object
//! is protected (`room-protection`, in the caller's identity) and, when one is, answers the
//! kernel's `room.protected` instead.
//!
//! Only a caller who reads the object learns of the protection: one who does not gets the
//! module's refusal as before, which tells it nothing. The protection is read in the caller's
//! identity; the kernel answers it only to a caller who reads the room or may protect it, and a
//! drone or a clerk assigned without a room reads the mailbox but not its room. So for a room of
//! the module's own (below `mail` or `mail-private`) that the caller cannot ask about, the
//! module reads the protection as its carrier: whoever reads the object learns no more than the
//! kernel's own refusal of the write would tell. Any other room the caller cannot ask about counts
//! as not protected. Unlike the kernel, which gives a caller who would lack the right anyway its
//! usual refusal, the module cannot tell whether the caller would hold the right without the
//! protection: a caller who reads the object and lacks the right as well gets `room.protected`
//! too. Its `params` are the module's (`room`, `art`, `id`, `hint`), not the kernel's
//! (`type`, `op_index`). `room.protected` is transient: the drone reports again once the protection
//! is lifted, and never redoes the work outside (the append, the send, the rendering) because of it.

use serde_json::{Value, json};

use crate::Host;
use crate::import::part;
use crate::work::rooms_of;

/// The kernel's error id for a write into a protected room.
pub const PROTECTED: &str = "room.protected";

/// The kernel's refusal `room.protected` for a write of art `art` (as `may` takes it, `write@…`
/// or `create@…`; the refusal names the art alone) on object `id`, when the caller reads `id`
/// and one of the rooms it lies in (or the room itself, for a room) is protected; `None`
/// otherwise, and the caller answers with its own refusal.
pub(crate) fn refusal(host: &dyn Host, id: &str, art: &str) -> Option<String> {
    let view = host.get(id).ok()?;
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
    let art = art.split('@').next().unwrap_or(art);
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
            crate::error(
                PROTECTED,
                "the room is protected against writing",
                json!({ "room": by, "art": art, "id": id,
                    "hint": "report again once the protection is lifted; do not redo the work outside" }),
            )
        })
    })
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
