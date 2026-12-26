//! Mails follow their mailbox into another room. `dms` moves the documents of a channel when the
//! channel's room changes, but only the documents linked to the channel; mails and attachments
//! are documents of this module's own subtypes and are never linked to it. So the module moves
//! them itself, as the carrier `system`, following the recipe of `dms` for documents of a module's
//! own types (dms 0.7.0-alpha.22 and later):
//!
//! 1. In one order, the mail is placed in the room of its mailbox and removed from the rooms it
//!    lay in before (`former`), together with what `followMailbox` would change (`mail`, and
//!    `mail-private` unless the mailbox is a connection's). Its followers of the module's own types
//!    (attachments, nested mails, the archive PDF, the deposit, at every level) lose their own
//!    placements in those rooms: they lie where their mail lies, through their whole.
//! 2. Then `dms:alignRooms {id, from, room}` is called for the mail, for each nested mail and for
//!    each attachment (the walk of `dms` does not reach them: they hang at the mail through
//!    references of this module), and each chain is followed with its `next`, passed unchanged,
//!    until no `more`. The parts, images and loose objects of `dms` below them leave the old rooms.
//!    What `dms` leaves (`followers.skipped`) is collected over all answers.
//!
//! A room counts as one the mail lay in before when the mail lies there by a placement of its own,
//! the room was made by the module's carrier (the rooms of mailboxes are; a room someone else made
//! is never left) and no mailbox points to it now; the room of the mailbox, the module room `mail`,
//! `mail-private` and the work rooms never count. A mail with a `carrier` is a part and follows its
//! whole.
//!
//! The work is paged by time: a mail is begun only while half of the call's budget is left (the
//! first of a call always), and a chain of `dms:alignRooms` is followed only while the budget
//! lasts; what is left is handed back as a state (`Pending`) that the next call takes up first. A
//! large mail (more than `LARGE` parts and images of `dms` at its attachments) is moved in a call of
//! its own and ends the call: the kernel moves the parts of a whole within the order, outside the
//! module's clock.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::freeze::refs;
use crate::work::{ALIGN_ROOMS, Budget, MODULE_ROOM, PRIVATE_ROOM, room_id, rooms_of, work_ids};
use crate::{Host, error};

/// How deep nested mails are followed for their followers (as the room alignment of a moved mail).
const DEPTH: usize = 4;
/// The ends of a mail at which its followers of the module's own types hang.
const FOLLOWER_ENDS: [&str; 4] = ["attachments", "embedded", "archivePdf", "deposit"];
/// The ends of a document at which `dms` hangs its parts, images and loose objects.
const DMS_ENDS: [&str; 4] = ["parts", "images", "looseParts", "looseImages"];
/// Parts, images and loose objects of `dms` at the attachments of a mail (one level, as its view
/// names them) above which the mail is moved in a call of its own.
pub const LARGE: usize = 250;
/// Most rooms one `dms:alignRooms` takes in `from`.
const MAX_FROM: usize = 16;
/// Most names of followers `dms` passed over (`skipped`) an answer keeps; `skippedCount` counts
/// them all.
pub const MAX_NAMES: usize = crate::channel::MAX_SKIPPED_NAMES;

/// The rooms an object lies in by a placement of its own (`placements` with `origin` `own`); none
/// when the view names no placements.
fn own_rooms(view: &Value) -> Option<Vec<String>> {
    let list = view.get("placements")?.as_array()?;
    let mut out: Vec<String> = vec![];
    for p in list {
        if p.get("origin").and_then(Value::as_str) != Some("own") {
            continue;
        }
        if let Some(r) = p.get("room").and_then(Value::as_str)
            && !out.iter().any(|o| o == r)
        {
            out.push(r.to_string());
        }
    }
    Some(out)
}

/// The rooms of the module and what is known of other rooms, read once per call.
pub(crate) struct Rooms {
    module: String,
    private: String,
    work: Vec<String>,
    former: HashMap<String, bool>,
    inside: HashMap<String, bool>,
}

impl Rooms {
    pub(crate) fn new(host: &dyn Host) -> Result<Rooms, String> {
        Ok(Rooms {
            module: room_id(host, MODULE_ROOM)?,
            private: room_id(host, PRIVATE_ROOM)?,
            work: work_ids(host),
            former: HashMap::new(),
            inside: HashMap::new(),
        })
    }

    /// Whether `room` may be a room a mailbox lay in before: not a room of the module, made by
    /// the module's carrier, and no mailbox points to it now (read as the carrier; a room it
    /// cannot read does not count).
    fn former(&mut self, host: &dyn Host, room: &str) -> Result<bool, String> {
        if room == self.module || room == self.private || self.work.iter().any(|w| w == room) {
            return Ok(false);
        }
        if let Some(f) = self.former.get(room) {
            return Ok(*f);
        }
        let f = match host.get_as_system(room) {
            Ok(v) => {
                crate::mailbox::made_by_module(host, &v)? && refs(&v, "roomMailbox").is_empty()
            }
            Err(_) => false,
        };
        self.former.insert(room.to_string(), f);
        Ok(f)
    }

    /// Whether `room` lies within the module room `mail`, where the carrier may place and remove
    /// every type (elsewhere only the types of mails and mailboxes).
    fn inside(&mut self, host: &dyn Host, room: &str) -> Result<bool, String> {
        if let Some(i) = self.inside.get(room) {
            return Ok(*i);
        }
        let i = crate::work::within(host, room, &self.module)?;
        self.inside.insert(room.to_string(), i);
        Ok(i)
    }

    /// Whether a mail lies in `room` only where it belongs (the room of its mailbox, `room`;
    /// `mail-private` exactly for a mailbox of a connection; the work rooms), as far as the rooms
    /// its view names tell (no read).
    pub(crate) fn in_place(&self, view: &Value, room: &str, private: bool) -> bool {
        let rooms = rooms_of(view);
        rooms.iter().any(|r| r == room)
            && rooms.contains(&self.private) == private
            && rooms
                .iter()
                .all(|r| r == room || *r == self.private || self.work.contains(r))
    }
}

/// What `plan` found to do for one mail.
pub(crate) struct Plan {
    mail: String,
    room: String,
    ops: Vec<Value>,
    from: Vec<String>,
    targets: Vec<String>,
    /// whether the mail is moved in a call of its own (see `LARGE`)
    pub heavy: bool,
    left: Vec<Value>,
}

/// The followers of the module's own types of mail `mail` (read as the carrier, at every level
/// down to `DEPTH` nested mails), the documents to align after a move (the mail, its nested mails
/// and its attachments, in that order of discovery) and the weight of the `dms` objects at its
/// attachments.
fn followers(
    host: &dyn Host,
    mail: &str,
    view: &Value,
) -> (Vec<(String, Value)>, Vec<String>, usize) {
    let mut out: Vec<(String, Value)> = vec![];
    let mut targets = vec![mail.to_string()];
    let mut weight = 0;
    let mut seen = vec![mail.to_string()];
    let mut level = vec![view.clone()];
    for depth in 0..=DEPTH {
        let mut next = vec![];
        for v in &level {
            for end in FOLLOWER_ENDS {
                for f in refs(v, end) {
                    if seen.contains(&f) {
                        continue;
                    }
                    seen.push(f.clone());
                    let Ok(fv) = host.get_as_system(&f) else {
                        continue;
                    };
                    match end {
                        "attachments" => {
                            weight += DMS_ENDS.iter().map(|e| refs(&fv, e).len()).sum::<usize>();
                            targets.push(f.clone());
                        }
                        "embedded" => {
                            targets.push(f.clone());
                            if depth < DEPTH {
                                next.push(fv.clone());
                            }
                        }
                        _ => {}
                    }
                    out.push((f, fv));
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    (out, targets, weight)
}

/// What there is to do for top mail `mail` (`view`, read as the carrier) of a mailbox in `room`
/// (`private`: a mailbox of a connection), or none when it lies in no room it lay in before. The
/// placements of followers outside the module room are left (the carrier holds no right on their
/// types there) and named in `left`.
pub(crate) fn plan(
    host: &dyn Host,
    mail: &str,
    view: &Value,
    room: &str,
    private: bool,
    rooms: &mut Rooms,
) -> Result<Option<Plan>, String> {
    if !refs(view, "carrier").is_empty() {
        return Ok(None);
    }
    // a top mail has no whole: without `placements` every room it lies in is its own
    let own = own_rooms(view).unwrap_or_else(|| rooms_of(view));
    let mut former = vec![];
    for r in &own {
        if r != room && rooms.former(host, r)? {
            former.push(r.clone());
        }
    }
    if former.is_empty() {
        return Ok(None);
    }
    let mut ops = crate::work::follow_ops(host, mail, view, room, private)?;
    for r in &former {
        let op = json!({ "op": "remove", "id": mail, "room": r });
        if !ops.contains(&op) {
            ops.push(op);
        }
    }
    // the rooms the mail leaves: those its followers leave too
    let mut from: Vec<String> = ops
        .iter()
        .filter(|o| o["op"] == "remove" && o["id"] == mail)
        .filter_map(|o| o["room"].as_str().map(String::from))
        .collect();
    from.truncate(MAX_FROM);
    let (list, targets, weight) = followers(host, mail, view);
    let mut left = vec![];
    for (id, fv) in &list {
        let Some(own) = own_rooms(fv) else {
            continue;
        };
        for r in own.iter().filter(|r| from.contains(r)) {
            if rooms.inside(host, r)? {
                ops.push(json!({ "op": "remove", "id": id, "room": r }));
            } else {
                left.push(json!({ "id": id, "room": r, "reason": "outside_module_room" }));
            }
        }
    }
    Ok(Some(Plan {
        mail: mail.to_string(),
        room: room.to_string(),
        ops,
        from,
        targets,
        heavy: weight > LARGE,
        left,
    }))
}

/// What the moves of one call came to, for its answer.
#[derive(Default)]
pub(crate) struct Tally {
    moved: u64,
    left: Vec<Value>,
    skipped: Vec<Value>,
    skipped_count: u64,
}

impl Tally {
    fn note(&mut self, answer: &Value) {
        let Some(f) = answer.get("followers") else {
            return;
        };
        let names: Vec<Value> = f
            .get("skipped")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        self.skipped_count += f
            .get("skippedCount")
            .and_then(Value::as_u64)
            .unwrap_or(names.len() as u64);
        for s in names {
            if self.skipped.len() < MAX_NAMES && !self.skipped.contains(&s) {
                self.skipped.push(s);
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.moved == 0 && self.left.is_empty() && self.skipped_count == 0
    }

    /// The tally for the caller: `{moved, left?, leftOthers?, skipped?, skippedCount?}`, naming
    /// only objects the caller reads (`skipped` names ids, or names `dms` gives).
    pub(crate) fn answer(&self, host: &dyn Host) -> Value {
        let mut out = json!({ "moved": self.moved });
        if !self.left.is_empty() {
            let mut named = vec![];
            let mut others = 0;
            for l in &self.left {
                match l.get("id").and_then(Value::as_str) {
                    Some(id) if host.get(id).is_ok() => named.push(l.clone()),
                    _ => others += 1,
                }
            }
            out["left"] = json!(named);
            if others > 0 {
                out["leftOthers"] = json!(others);
            }
        }
        if self.skipped_count > 0 {
            let (named, others) = crate::cursor::readable_ids(host, &self.skipped);
            out["skipped"] = json!(named);
            out["skippedCount"] = json!(self.skipped_count);
            if others > 0 {
                out["skippedOthers"] = json!(others);
            }
        }
        out
    }
}

/// Moves the mail of `plan` and its followers, then aligns them (`align`). A mail the carrier may
/// not remove is left as it is (asked first: a refused order aborts the whole request) and named
/// in `left`. Returns the state of a chain the budget left half done.
pub(crate) fn carry_out(
    host: &dyn Host,
    plan: Plan,
    budget: &Budget,
    tally: &mut Tally,
) -> Result<Option<Value>, String> {
    let mut asked: Vec<&str> = vec![];
    for o in &plan.ops {
        let Some(id) = o["id"].as_str() else {
            continue;
        };
        if asked.contains(&id) {
            continue;
        }
        asked.push(id);
        if !host.may_as_system(id, "remove")? {
            tally
                .left
                .push(json!({ "id": plan.mail, "reason": "not_removable" }));
            return Ok(None);
        }
    }
    host.order_as_system(&Value::Array(plan.ops))?;
    tally.moved += 1;
    tally.left.extend(plan.left);
    align(
        host,
        &plan.mail,
        &plan.targets,
        &plan.from,
        &plan.room,
        0,
        None,
        budget,
        tally,
    )
}

/// Follows the chains of `dms:alignRooms` for `targets` from `step` on (`params`: the `next` of the
/// chain under way), each call with `next` unchanged while it answers `more`. A further call is
/// made only while `budget` lasts (the first always); returns the state to go on from when it does
/// not. Nothing to do where the kernel does not offer the operation.
#[allow(clippy::too_many_arguments)]
fn align(
    host: &dyn Host,
    mail: &str,
    targets: &[String],
    from: &[String],
    room: &str,
    mut step: usize,
    mut params: Option<Value>,
    budget: &Budget,
    tally: &mut Tally,
) -> Result<Option<Value>, String> {
    if !host.offers(ALIGN_ROOMS) || from.is_empty() {
        return Ok(None);
    }
    let mut calls = 0;
    while step < targets.len() {
        let p = params
            .take()
            .unwrap_or_else(|| json!({ "id": targets[step], "from": from, "room": room }));
        if calls > 0 && budget.spent(host) {
            return Ok(Some(
                json!({ "mail": mail, "room": room, "from": from, "step": step, "next": p }),
            ));
        }
        let answer = host.call_as_system(ALIGN_ROOMS, &p)?;
        calls += 1;
        tally.note(&answer);
        match (
            answer.get("more").and_then(Value::as_bool) == Some(true),
            answer.get("next").filter(|n| n.is_object()),
        ) {
            (true, Some(n)) => params = Some(n.clone()),
            // done, or a `more` without `next`, which would only repeat the same call
            _ => step += 1,
        }
    }
    Ok(None)
}

/// Takes up a chain left half done (`state`, as `align` handed it out): the documents to align are
/// found again from the mail, and the chain goes on at its step with its `next`. A mail gone since
/// is passed over.
pub(crate) fn resume(
    host: &dyn Host,
    state: &Value,
    budget: &Budget,
    tally: &mut Tally,
) -> Result<Option<Value>, String> {
    let bad = || {
        error(
            "mail.bad_params",
            "the state of a move is not one the module handed out",
            json!({ "hint": "give the cursor of the previous answer as it is, or leave it out to start" }),
        )
    };
    let mail = state.get("mail").and_then(Value::as_str).ok_or_else(bad)?;
    let room = state.get("room").and_then(Value::as_str).ok_or_else(bad)?;
    let step = state.get("step").and_then(Value::as_u64).ok_or_else(bad)? as usize;
    let from: Vec<String> = state
        .get("from")
        .and_then(Value::as_array)
        .ok_or_else(bad)?
        .iter()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    let next = state.get("next").filter(|n| n.is_object()).cloned();
    let Ok(view) = host.get_as_system(mail) else {
        return Ok(None);
    };
    let (_, targets, _) = followers(host, mail, &view);
    align(host, mail, &targets, &from, room, step, next, budget, tally)
}
