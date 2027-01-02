//! The phase `seats` of `prepareStock`: people who reach a mailbox through an assignment made
//! before the room kind `mail:mailbox` (module 0.21 and earlier) are moved onto the seats of its
//! room.
//!
//! Per mailbox with a room of the kind `mail:mailbox`:
//! - each assignment of `mail:reader`, `mail:drafter` or `mail:sender` at the room: its holder is
//!   seated on the seat that gives the same rights (`informed`, `handler`, `responsible`), and
//!   the assignment ends;
//! - an own mailbox (`server` `client`, its room below `mail-private`) whose seat `owner` nobody
//!   holds: its person is seated on `owner`. The person is the one account that holds an
//!   assignment `createOwnMailbox` of an earlier version made there (`origin` `module:mail`, of
//!   `mail:reader` or `mail:importer`); those assignments end, since the seat gives what they gave.
//!
//! Seating and ending happen in one order of the caller per room, so the holder never loses the
//! mailbox between the two. The kernel checks that order in the caller's name (`grant` on
//! memberships and on assignments at the room, and the limits of granting), and a refused order
//! would abort the call: everything that could refuse it is asked first, and what fails a check
//! is left as it is and counted in `refused` by reason. These checks stand in for the kernel's
//! own; the phase is meant for the tenant administrator, who passes them all. A caller who may not
//! grant at a room sees there only what it reads: a room where it sees nothing is `unchecked`,
//! not done. A second run finds nothing left to do.

use serde_json::{Map, Value, json};

use crate::freeze::refs;
use crate::import::{items, part};
use crate::mailbox::{
    Holder, MAY_READ_MAILBOX, MAY_SEAT, SEAT_HANDLER, SEAT_INFORMED, SEAT_OWNER, SEAT_RESPONSIBLE,
    SERVER_CLIENT, holder_kind, kind_of,
};
use crate::work::{Budget, PRIVATE_ROOM, room_id, within};
use crate::{ASSIGNMENT, Host, MAILBOX, ROOM_KIND};

/// The named filter the phase pages through: mailboxes linked to a room.
pub const FILTER: &str = "@withRoom";
/// What the caller needs at a room to end an assignment there: `grant` on `base:Assignment`.
/// `may` knows no art `grant`: asked as the create of an assignment at the room, the kernel
/// answers with that grant right (as `MAY_SEAT` for memberships).
const MAY_END: &str = "create@base:Assignment";
/// Most operations one call writes (two per assignment moved), over all its rooms: the orders
/// stay short and the call well within the kernel's limit. A room that would need more is taken
/// up again by the next call.
const OPS_MAX: usize = 90;
/// Most rooms one call looks at (each costs several reads and a write).
const ROOMS_MAX: usize = 25;
/// Assignments read at one room per query; further pages follow while the call has room for
/// their moves.
const ASSIGNMENTS_PAGE: u32 = 200;
/// The origin the kernel gives an assignment made by this module's code.
const ORIGIN_MODULE: &str = "module:mail";
/// What one profile of an earlier version maps to: the seat with the same rights, and a right
/// the caller holds when it holds that seat's profile at the room (the kernel checks the limits
/// of granting over the seat's profiles; asked first, since its refusal would abort the whole
/// call). The reading right is asked of the mailbox, as `createMailbox` asks it.
const MOVED: [(&str, &str, &str); 3] = [
    ("mail:reader", SEAT_INFORMED, MAY_READ_MAILBOX),
    ("mail:drafter", SEAT_HANDLER, "create@mail:Mail"),
    ("mail:sender", SEAT_RESPONSIBLE, "create@mail:SendRight"),
];
/// The profiles `createOwnMailbox` of earlier versions gave the person at their own mailbox's
/// room; the seat `owner` gives both.
const OWN_PROFILES: [&str; 2] = ["mail:reader", "mail:importer"];
/// What the caller needs to seat the owner: the right of `seatOwner` beyond reading.
const MAY_OWNER: &str = "create@mail:Mail";

/// Why the phase left something as it is (`refused` in the answer, counted per reason).
pub const REASON: &str = "what the phase left as it is, by reason: grant (the caller may not grant memberships and assignments at the mailbox's room; whoever may grant there runs the phase), rights (the caller does not hold the seat's rights there itself), holder (no account or group the caller reads, or one that may not hold a seat, such as an agent a person invited or a deactivated account; its assignment stays until it is switched on again or moved by hand), mask or profileRooms (an assignment with a mask or fixed rooms; moved by hand), owner_unknown (an own mailbox whose person is not clear; seat them on owner by hand), room (a room the module cannot read, without the room kind, or whose seats it cannot read; the phase roomKinds gives a room of the module's own its kind once it is not protected), protected (a room protected against writing; run the phase again once the protection is lifted), more (more assignments at the room than one call could look at, none of them moved: run the phase again, else move them by hand)";
/// Why rooms counted in `unchecked` are not done.
pub const UNCHECKED: &str = "unchecked: rooms where the caller may not grant memberships and assignments and sees no assignment to move; they were not examined, and whoever may grant there (the tenant administrator) must run the phase";

/// What one mailbox room needs: the operations of the caller's order and what they do.
#[derive(Default)]
struct Plan {
    ops: Vec<Value>,
    seated: usize,
    ended: usize,
    refused: Vec<&'static str>,
    /// something at the room is left for a later call (the call's operations ran out, or pages
    /// of assignments were not read): the next call takes the room up again if this one moved some
    left: bool,
    /// the caller may not grant at the room and sees nothing to move there: not examined
    unchecked: bool,
}

/// One page of the phase `seats` of `prepareStock`: mailboxes with a room after `after`, at most
/// `limit` (and `ROOMS_MAX`) per call, `OPS_MAX` operations and the time budget. Each room is
/// written right after it was planned, all within the call's one transaction. Answers `{phase, done, skipped, passed,
/// unchecked, next, seated, ended, refused, firstRefusal?, reason?}`: `done` the rooms changed,
/// `skipped` the rooms where something was refused and nothing changed, `passed` the rooms with
/// nothing to do (only for a caller who may grant there), `unchecked` the rooms not examined
/// (`UNCHECKED`), `seated` the holders seated, `ended` the assignments ended, `refused` the count
/// per reason (`REASON`), and `firstRefusal` `{mailbox, reason}` of the first one (`mailbox` null
/// when the caller cannot read it).
pub(crate) fn seats_page(
    host: &dyn Host,
    after: &str,
    limit: usize,
    following: Option<&str>,
) -> Result<Value, String> {
    let budget = Budget::start(host);
    let private = room_id(host, PRIVATE_ROOM)?;
    let limit = limit.min(ROOMS_MAX);
    let mut q = json!({ "where": FILTER, "limit": limit, "references": true });
    if !after.is_empty() {
        q["after"] = json!(after);
    }
    let (page, next) = items(&host.query_as_system(MAILBOX, &q)?);
    let mut written = 0;
    let (mut done, mut skipped, mut passed, mut unchecked, mut seated, mut ended) =
        (0, 0, 0, 0, 0, 0);
    let mut refused: Map<String, Value> = Map::new();
    let mut first: Option<(String, &'static str)> = None;
    let mut last: Option<String> = None;
    let mut stopped = false;
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if last.is_some() && (budget.spent(host) || written + 2 > OPS_MAX) {
            stopped = true;
            break;
        }
        let before = last.replace(id.to_string());
        let Some(room) = refs(item, "room").into_iter().next() else {
            passed += 1;
            continue;
        };
        let plan = plan_room(host, id, item, &room, &private, OPS_MAX - written, &budget)?;
        for r in &plan.refused {
            let n = refused.get(*r).and_then(Value::as_u64).unwrap_or(0);
            refused.insert((*r).into(), json!(n + 1));
            first.get_or_insert_with(|| (id.to_string(), r));
        }
        let changed = !plan.ops.is_empty();
        if changed {
            // in the caller's name: the kernel checks the caller's grant rights and their limits;
            // written per room, but in the call's one transaction: a refusal at a later room
            // undoes this one as well, and the call answers with the error and its old cursor
            written += plan.ops.len();
            host.order(&Value::Array(plan.ops))?;
            done += 1;
            seated += plan.seated;
            ended += plan.ended;
        } else if plan.unchecked {
            unchecked += 1;
        } else if plan.refused.is_empty() {
            passed += 1;
        } else {
            skipped += 1;
        }
        // a room with more left than this call reached: the next call begins with it again, as
        // long as this one moved some (never `next` without progress)
        if plan.left && changed {
            last = before;
            stopped = true;
            break;
        }
    }
    let next = match (stopped, last, next) {
        (true, Some(id), _) | (false, _, Some(id)) => Some(format!("seats:{id}")),
        (true, None, _) => Some(format!("seats:{after}")),
        _ => following.map(|p| format!("{p}:")),
    };
    let mut out = json!({ "phase": "seats", "done": done, "skipped": skipped, "passed": passed,
        "unchecked": unchecked, "next": next, "seated": seated, "ended": ended,
        "refused": refused });
    let mut reasons: Vec<&str> = vec![];
    if let Some((mb, reason)) = first {
        // the carrier reads every mailbox: only one the caller can read is named
        let named = host.get(&mb).is_ok().then_some(mb);
        out["firstRefusal"] = json!({ "mailbox": named, "reason": reason });
        reasons.push(REASON);
    }
    if unchecked > 0 {
        reasons.push(UNCHECKED);
    }
    if !reasons.is_empty() {
        out["reason"] = json!(reasons.join("; "));
    }
    Ok(out)
}

/// An assignment of an earlier version at a mailbox room.
struct Old {
    id: String,
    profile: String,
    holder: String,
    origin: String,
    /// why it stays as it is (`mask`, `profileRooms`)
    kept: Option<&'static str>,
}

/// The assignments of earlier versions at a room (the query's objects): those of the profiles
/// the phase moves, and of `mail:importer` at an own mailbox (`own`).
fn old_assignments(assignments: &[Value], own: bool) -> Vec<Old> {
    let mut old = vec![];
    for a in assignments {
        let Some(id) = a.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(attrs) = part(a, ASSIGNMENT) else {
            continue;
        };
        let profile = attrs.get("profile").and_then(Value::as_str).unwrap_or("");
        let moved = MOVED.iter().any(|(p, _, _)| *p == profile);
        if !moved && !(own && profile == "mail:importer") {
            continue;
        }
        let Some(holder) = refs(a, "holder").into_iter().next() else {
            continue;
        };
        let set = |k: &str| {
            attrs.get(k).is_some_and(|v| match v {
                Value::Null => false,
                Value::String(s) => !s.is_empty(),
                Value::Array(l) => !l.is_empty(),
                // the kernel answers `profileRooms` of an assignment without fixed rooms as `false`
                Value::Bool(b) => *b,
                _ => true,
            })
        };
        let kept = if set("mask") {
            Some("mask")
        } else if set("profileRooms") {
            Some("profileRooms")
        } else {
            None
        };
        old.push(Old {
            id: id.to_string(),
            profile: profile.to_string(),
            holder,
            origin: attrs
                .get("origin")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            kept,
        });
    }
    old
}

/// The operations that move the assignments of earlier versions at the room `room` of mailbox
/// `mailbox` (`item`, the query's object with references and parts) onto its seats, at most `cap`
/// of them, and what is refused there. Reads the room and its seats as the carrier, the
/// assignments and holders in the caller's view (the order runs in the caller's name and finds
/// only what the caller reads).
fn plan_room(
    host: &dyn Host,
    mailbox: &str,
    item: &Value,
    room: &str,
    private: &str,
    cap: usize,
    budget: &Budget,
) -> Result<Plan, String> {
    let mut plan = Plan::default();
    // a room without the kind has no seats (`seat.unknown` would abort the order)
    let Ok(rv) = host.get_as_system(room) else {
        plan.refused.push("room");
        return Ok(plan);
    };
    if kind_of(&rv).as_deref() != Some(ROOM_KIND) {
        plan.refused.push("room");
        return Ok(plan);
    }
    // a room protected against writing (or whose protection cannot be read now) takes no seat and
    // ends no assignment (`room.protected`, art `grant`, would abort the call's transaction): it
    // is left for a call after the protection is lifted
    if crate::protect::protected_as_system(host, room) != Ok(false) {
        plan.refused.push("protected");
        return Ok(plan);
    }
    // the caller grants at the room, memberships and assignments alike
    let grant = host.may(room, MAY_SEAT)? && host.may(room, MAY_END)?;
    let own = part(item, MAILBOX)
        .and_then(|a| a.get("server"))
        .and_then(Value::as_str)
        == Some(SERVER_CLIENT)
        && within(host, room, private)?;
    // what lies at the room, as the caller reads it: page on while the call has room for the
    // moves found (a caller who may not grant needs only to know whether there is any)
    let mut assignments: Vec<Value> = vec![];
    let mut cursor: Option<String> = None;
    loop {
        let mut f = json!({ "room": room, "references": true, "limit": ASSIGNMENTS_PAGE });
        if let Some(c) = &cursor {
            f["after"] = json!(c);
        }
        let (page, next) = items(&host.query(ASSIGNMENT, &f)?);
        assignments.extend(page);
        cursor = next;
        let movable = old_assignments(&assignments, own)
            .iter()
            .filter(|o| o.kept.is_none())
            .count();
        if cursor.is_none() || !grant || 2 * movable >= cap || budget.spent(host) {
            break;
        }
    }
    let old = old_assignments(&assignments, own);
    if !grant {
        // whoever may grant there runs the phase; with nothing in sight, the room is not examined
        if old.is_empty() && cursor.is_none() {
            plan.unchecked = true;
        } else {
            plan.refused.push("grant");
        }
        return Ok(plan);
    }
    plan.left = cursor.is_some();
    // the direct holders of each seat, as the carrier reads them; seats it cannot read leave
    // the room as it is (a holder seated again would change nothing, but the owner is judged by
    // who holds `owner`)
    let Some(holders) = seat_holders(host, room) else {
        plan.refused.push("room");
        plan.left = false;
        return Ok(plan);
    };
    // the owner of an own mailbox: the one seated, else the one account `createOwnMailbox` of
    // an earlier version gave its profiles there
    let mut owner: Option<String> = None;
    let mut seat_owner = false;
    // the people `createOwnMailbox` gave its profiles to, while none of them is the seated owner:
    // their profiles stay until the owner is clear (moved by hand), so nobody is half converted
    let mut candidates: Vec<String> = vec![];
    if own {
        owner = holders
            .iter()
            .find(|(s, _)| s == SEAT_OWNER)
            .map(|(_, h)| h.clone());
        if owner.is_none() {
            let mut people: Vec<&str> = old
                .iter()
                .filter(|o| {
                    o.origin == ORIGIN_MODULE
                        && o.kept.is_none()
                        && OWN_PROFILES.contains(&o.profile.as_str())
                })
                .map(|o| o.holder.as_str())
                .collect();
            people.sort_unstable();
            people.dedup();
            match people.as_slice() {
                [one] if holder_kind(host, one) == Some(Holder::Account) => {
                    owner = Some(one.to_string());
                    seat_owner = true;
                }
                // one, but not an account the caller reads
                [_] => plan.refused.push("holder"),
                _ => plan.refused.push("owner_unknown"),
            }
            candidates = people.into_iter().map(String::from).collect();
        }
    }
    if old.is_empty() && !seat_owner {
        return Ok(plan);
    }
    if seat_owner {
        if host.may(mailbox, MAY_READ_MAILBOX)? && host.may(room, MAY_OWNER)? {
            plan.ops
                .push(json!({ "op": "seat", "room": room, "seat": SEAT_OWNER, "holder": owner }));
            plan.seated += 1;
        } else {
            plan.refused.push("rights");
            owner = None;
        }
    }
    // the rights behind each seat the caller would hand on, asked once
    let mut may_seat: Map<String, Value> = Map::new();
    let mut new_seats: Vec<(&str, &str)> = vec![];
    for o in &old {
        if let Some(r) = o.kept {
            plan.refused.push(r);
            continue;
        }
        let owners = OWN_PROFILES.contains(&o.profile.as_str());
        // the owner's profiles of an earlier version: the seat `owner` gives what they gave
        if owners && owner.as_deref() == Some(o.holder.as_str()) {
            if plan.ops.len() + 1 > cap {
                plan.left = true;
                break;
            }
            plan.ops.push(json!({ "op": "delete", "id": o.id }));
            plan.ended += 1;
            continue;
        }
        // those of a person not seated on `owner` stay (see `candidates`)
        if owners && o.origin == ORIGIN_MODULE && candidates.contains(&o.holder) {
            continue;
        }
        let Some((_, seat, art)) = MOVED.iter().find(|(p, _, _)| *p == o.profile) else {
            // `mail:importer` of anyone but the owner stays
            continue;
        };
        if plan.ops.len() + 2 > cap {
            plan.left = true;
            break;
        }
        let allowed = match may_seat.get(*seat) {
            Some(v) => v.as_bool() == Some(true),
            None => {
                let target = if *art == MAY_READ_MAILBOX {
                    mailbox
                } else {
                    room
                };
                let m = host.may(target, art)?;
                may_seat.insert((*seat).into(), json!(m));
                m
            }
        };
        if !allowed {
            plan.refused.push("rights");
            continue;
        }
        let known = holders.iter().any(|(s, h)| s == seat && *h == o.holder)
            || new_seats.iter().any(|(s, h)| s == seat && *h == o.holder);
        if !known {
            if holder_kind(host, &o.holder).is_none() {
                plan.refused.push("holder");
                continue;
            }
            plan.ops
                .push(json!({ "op": "seat", "room": room, "seat": seat, "holder": o.holder }));
            plan.seated += 1;
            new_seats.push((seat, o.holder.as_str()));
        }
        plan.ops.push(json!({ "op": "delete", "id": o.id }));
        plan.ended += 1;
    }
    // left, and nothing moved: the call could not reach the assignments behind
    if plan.left && plan.ops.is_empty() {
        plan.refused.push("more");
        plan.left = false;
    }
    Ok(plan)
}

/// The direct holders of the seats of `room`, `(seat, holder)`, as the carrier reads them; `None`
/// when it cannot read them.
fn seat_holders(host: &dyn Host, room: &str) -> Option<Vec<(String, String)>> {
    let seats = host.seat_holders_as_system(room, None).ok()?;
    let list: Vec<(String, String)> = seats
        .get("seats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|s| {
            let name = s
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            s.get("holders")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|h| h.get("id").and_then(Value::as_str))
                .map(|h| (name.clone(), h.to_string()))
                .collect::<Vec<_>>()
        })
        .collect();
    Some(list)
}
