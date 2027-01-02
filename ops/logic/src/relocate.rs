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
//!    placements in those rooms: they lie where their mail lies, through their whole. The objects
//!    that point to the mail without being its parts (archive PDFs by `source`, `mail:Source`,
//!    `mail:DeliveryEvent`, `mail:Recheck`) lie in rooms of their own: each one that lay in a room
//!    the mail leaves is placed in the mailbox's room and removed from that room.
//! 2. Then `dms:alignRooms {id, from, room}` is called for the mail, for each nested mail and for
//!    each attachment (the walk of `dms` does not reach them: they hang at the mail through
//!    references of this module), and each chain is followed with its `next`, passed unchanged,
//!    until no `more`. The parts, images and loose objects of `dms` below them leave the old rooms.
//!    What `dms` leaves (`followers.skipped`) is collected over all answers. `from` takes at most
//!    `MAX_FROM` rooms: a mail that left more is aligned once per group of rooms.
//!
//! Which rooms a mail leaves: a mailbox linked to another room by `linkMailboxRoom` keeps the rooms
//! it lay in before in `movedFrom` until its mails are through, and only those are left (a mail
//! someone placed in another room on purpose stays there). For a mailbox without that mark (moved
//! by an earlier version) a room counts when the mail lies there by a placement of its own, the
//! room was made by the module's carrier and no mailbox points to it now. The room of the mailbox,
//! the module room `mail`, `mail-private`, the work rooms and a room the carrier cannot read (or
//! that is gone) never count. A mail with a `carrier` is a part and follows its whole. At most
//! `MAX_ROOMS` rooms are left per move; a mail in more is named in `left` and taken out of the
//! rest by the next pass.
//!
//! Outside the module room the carrier may place and remove only the types of `ROOT_TYPES`: a
//! mail or follower that carries another type is not moved there and is named in `left`.
//!
//! The work is paged by time: a further mail is begun only while half of the call's budget is
//! left, and a chain of `dms:alignRooms` is followed only while the budget lasts; what is left is
//! handed back as a state that the next call takes up first. A large mail (more than `LARGE` parts
//! and images of `dms` at its attachments and nested mails together, or an end the kernel lists
//! only in part) is moved
//! only as the first work of a call, and that call does nothing after its order: the kernel moves
//! the parts of a whole within the order, outside the module's clock. Its alignment begins with
//! the next call.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::freeze::refs;
use crate::work::{ALIGN_ROOMS, Budget, MODULE_ROOM, PRIVATE_ROOM, room_id, rooms_of, work_ids};
use crate::{DOCUMENT, Host, MAILBOX, error};

/// How deep nested mails are followed for their followers.
const DEPTH: usize = 4;
/// The ends of a mail at which its followers of the module's own types hang.
const FOLLOWER_ENDS: [&str; 4] = ["attachments", "embedded", "archivePdf", "deposit"];
/// The ends of a mail at which objects of the module's own types point to it without being its
/// parts: they lie in rooms of their own and are moved one by one.
const LOOSE_ENDS: [&str; 4] = ["archiveCopies", "sources", "deliveryEvents", "recheck"];
/// The ends of a document at which `dms` hangs its parts, images and loose objects.
const DMS_ENDS: [&str; 4] = ["parts", "images", "looseParts", "looseImages"];
/// Parts, images and loose objects of `dms` at a mail, its attachments and nested mails together
/// above which the mail is large (see the module documentation).
pub const LARGE: usize = 250;
/// Most rooms one `dms:alignRooms` takes in `from`.
pub const MAX_FROM: usize = 16;
/// Most rooms a mail leaves per move (aligned in groups of `MAX_FROM`).
pub const MAX_ROOMS: usize = 64;
/// Ids read per call of `ends`, and most ids of one end read at all.
const ENDS_PAGE: u32 = 500;
const MAX_ENDS: usize = 5000;
/// Most documents a state names to align; the rest is found again from the mail (`last`).
pub const MAX_REST: usize = 50;
/// Most names of followers `dms` passed over (`skipped`) an answer keeps; `skippedCount` counts
/// them all.
pub const MAX_NAMES: usize = crate::channel::MAX_SKIPPED_NAMES;
/// The types the carrier may place and remove outside the module room (the rule at the root
/// room in `i3cm/module.ts`).
pub const ROOT_TYPES: [&str; 23] = [
    "mail:Mailbox",
    "dms:Channel",
    "mail:Mail",
    "mail:SendOrder",
    "mail:SendLog",
    "mail:Imported",
    "mail:ArchiveOrder",
    "mail:RecheckOrder",
    "mail:CutRecord",
    "mail:SendOrderFailure",
    "mail:ArchiveOrderFailure",
    "mail:RecheckOrderFailure",
    "mail:CutRecordFailure",
    "mail:MailAttachment",
    "mail:TnefOrder",
    "mail:TnefOrderFailure",
    "mail:ArchivePdf",
    "mail:ArchivePdfFailure",
    "mail:Deposit",
    "mail:Source",
    "mail:DeliveryEvent",
    "mail:Recheck",
    "mail:RecheckFailure",
];

/// The rooms an object lies in by a placement of its own (`placements` with `origin` `own`); none
/// when the view names no placements.
pub(crate) fn own_rooms(view: &Value) -> Option<Vec<String>> {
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

/// Whether the kernel lists end `end` of `view` only in part (`referencesTruncated`).
fn truncated(view: &Value, end: &str) -> bool {
    view.get("referencesTruncated")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|e| e.as_str() == Some(end)))
}

/// Every id at end `end` of object `id` (`view`, read as the carrier): the view's list, or, for an
/// end the kernel lists only in part, the end read page by page (at most `MAX_ENDS` positions). The
/// kernel leaves out ids the carrier cannot read after it took the page, so a short page is not the
/// end: the next page begins `ENDS_PAGE` positions further, and only an empty page ends the end.
fn all_refs(host: &dyn Host, id: &str, view: &Value, end: &str) -> Result<Vec<String>, String> {
    if !truncated(view, end) {
        return Ok(refs(view, end));
    }
    let mut out: Vec<String> = vec![];
    let mut offset = 0;
    while (offset as usize) < MAX_ENDS {
        let page = host.ends_as_system(id, end, offset, ENDS_PAGE)?;
        if page.is_empty() {
            break;
        }
        out.extend(page);
        offset += ENDS_PAGE;
    }
    Ok(out)
}

/// The explicit types of an object (`dms:Document`, the supertype of mails and attachments, is
/// implied).
fn types_of(view: &Value) -> Vec<String> {
    view.get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("type").and_then(Value::as_str))
        .filter(|t| *t != DOCUMENT)
        .map(String::from)
        .collect()
}

/// Whether the carrier may place and remove an object of these types outside the module room.
fn movable_outside(view: &Value) -> bool {
    types_of(view)
        .iter()
        .all(|t| ROOT_TYPES.contains(&t.as_str()))
}

/// The rooms a mailbox lay in before it was linked to another room (`movedFrom`), read from its
/// view.
pub fn moved_from(view: &Value) -> Vec<String> {
    crate::import::part(view, MAILBOX)
        .and_then(|a| a.get("movedFrom"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect()
}

/// The rooms of the module and what is known of other rooms, read once per call.
pub(crate) struct Rooms {
    module: String,
    private: String,
    work: Vec<String>,
    former: HashMap<String, bool>,
    inside: HashMap<String, bool>,
    usable: HashMap<String, bool>,
}

impl Rooms {
    pub(crate) fn new(host: &dyn Host) -> Result<Rooms, String> {
        Ok(Rooms {
            module: room_id(host, MODULE_ROOM)?,
            private: room_id(host, PRIVATE_ROOM)?,
            work: work_ids(host),
            former: HashMap::new(),
            inside: HashMap::new(),
            usable: HashMap::new(),
        })
    }

    fn of_module(&self, room: &str) -> bool {
        room == self.module || room == self.private || self.work.iter().any(|w| w == room)
    }

    /// Whether `room` is one a mailbox without the mark lay in before: a room the module's carrier
    /// made that no mailbox points to now (read as the carrier; a room it cannot read does not
    /// count). Never a room of the module.
    fn former(&mut self, host: &dyn Host, room: &str) -> Result<bool, String> {
        if self.of_module(room) {
            return Ok(false);
        }
        if let Some(f) = self.former.get(room) {
            return Ok(*f);
        }
        let f = match host.get_as_system(room) {
            Ok(v) => {
                crate::import::part(&v, crate::ROOM).is_some()
                    && crate::mailbox::made_by_module(host, &v)?
                    && refs(&v, "roomMailbox").is_empty()
            }
            Err(_) => false,
        };
        self.former.insert(room.to_string(), f);
        Ok(f)
    }

    /// Whether `room` is a room the carrier reads (one that is gone or unreadable is never left:
    /// `dms:alignRooms` refuses it in `from`).
    fn usable(&mut self, host: &dyn Host, room: &str) -> bool {
        if let Some(u) = self.usable.get(room) {
            return *u;
        }
        let u = host
            .get_as_system(room)
            .is_ok_and(|v| crate::import::part(&v, crate::ROOM).is_some());
        self.usable.insert(room.to_string(), u);
        u
    }

    /// The rooms of `marked` a mail of a mailbox in `room` leaves: without `room` and the rooms of
    /// the module, and only rooms the carrier reads, in the order of `marked`.
    pub(crate) fn marks(&mut self, host: &dyn Host, marked: &[String], room: &str) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for r in marked {
            if r != room && !self.of_module(r) && !out.contains(r) && self.usable(host, r) {
                out.push(r.clone());
            }
        }
        out
    }

    /// Whether `room` lies within the module room `mail`, where the carrier may place and remove
    /// every type (elsewhere only `ROOT_TYPES`).
    fn inside(&mut self, host: &dyn Host, room: &str) -> Result<bool, String> {
        if let Some(i) = self.inside.get(room) {
            return Ok(*i);
        }
        let i = crate::work::within(host, room, &self.module)?;
        self.inside.insert(room.to_string(), i);
        Ok(i)
    }

    /// Whether a mail lies only where it belongs (the room of its mailbox, `room`; `mail-private`
    /// exactly for a mailbox of a connection; the work rooms), as far as the rooms its view names
    /// tell (no read).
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
    /// whether the mail is large (see the module documentation)
    pub heavy: bool,
    left: Vec<Value>,
}

/// A follower of a mail: its id, its view (read as the carrier) and whether it points to the mail
/// without being its part (`LOOSE_ENDS`: it lies in rooms of its own).
type Follower = (String, Value, bool);

/// The followers of the module's own types of mail `mail` (read as the carrier, at every level
/// down to `DEPTH` nested mails, ends the kernel lists in part read page by page), the documents
/// to align after a move (the mail, then its attachments and nested mails in the order found) and
/// whether the mail is large: more than `LARGE` parts, images and loose objects of `dms` at the
/// mail, its attachments and nested mails together, or such an end the kernel lists only in part.
type Found = (Vec<Follower>, Vec<String>, bool);

fn followers(host: &dyn Host, mail: &str, view: &Value) -> Result<Found, String> {
    let mut out: Vec<Follower> = vec![];
    let mut targets = vec![mail.to_string()];
    let weigh = |v: &Value| -> (usize, bool) {
        (
            DMS_ENDS.iter().map(|e| refs(v, e).len()).sum(),
            DMS_ENDS.iter().any(|e| truncated(v, e)),
        )
    };
    let (mut weight, mut heavy) = weigh(view);
    let mut seen = vec![mail.to_string()];
    let mut level = vec![(mail.to_string(), view.clone())];
    for depth in 0..=DEPTH {
        let mut next = vec![];
        for (m, v) in &level {
            for end in FOLLOWER_ENDS.iter().chain(LOOSE_ENDS.iter()) {
                for f in all_refs(host, m, v, end)? {
                    if seen.contains(&f) {
                        continue;
                    }
                    seen.push(f.clone());
                    let Ok(fv) = host.get_as_system(&f) else {
                        continue;
                    };
                    if *end == "attachments" || *end == "embedded" {
                        let (w, cut) = weigh(&fv);
                        weight += w;
                        heavy |= cut;
                        targets.push(f.clone());
                        if *end == "embedded" && depth < DEPTH {
                            next.push((f.clone(), fv.clone()));
                        }
                    }
                    out.push((f, fv, LOOSE_ENDS.contains(end)));
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    Ok((out, targets, heavy || weight > LARGE))
}

/// The operations that take the followers of a mail out of the rooms `from` it leaves for `room`:
/// a follower that is a part loses its own placements there (it lies where its whole lies); one
/// that points to the mail without being its part is placed in `room` first, where it is not yet.
/// A follower the carrier may not place or remove where it would have to (`ROOT_TYPES`) is not
/// touched and named in `left`.
fn follower_ops(
    host: &dyn Host,
    list: &[Follower],
    from: &[String],
    room: &str,
    rooms: &mut Rooms,
    ops: &mut Vec<Value>,
    left: &mut Vec<Value>,
) -> Result<(), String> {
    for (id, fv, loose) in list {
        let Some(own) = own_rooms(fv) else {
            continue;
        };
        let leave: Vec<&String> = own.iter().filter(|r| from.contains(r)).collect();
        if leave.is_empty() {
            continue;
        }
        let place = *loose && !rooms_of(fv).iter().any(|r| r == room);
        let mut refused = None;
        for r in leave
            .iter()
            .map(|r| r.as_str())
            .chain(place.then_some(room))
        {
            if !rooms.inside(host, r)? && !movable_outside(fv) {
                refused = Some(r.to_string());
                break;
            }
        }
        if let Some(r) = refused {
            left.push(json!({ "id": id, "room": r, "reason": "type_outside_module_room" }));
            continue;
        }
        if place {
            ops.push(json!({ "op": "place", "id": id, "room": room }));
        }
        for r in leave {
            ops.push(json!({ "op": "remove", "id": id, "room": r }));
        }
    }
    Ok(())
}

/// What there is to do for top mail `mail` (`view`, read as the carrier) of a mailbox in `room`
/// (`private`: a mailbox of a connection) that lay in `marked` before (its `movedFrom`, empty for a
/// mailbox without the mark), or none when it lies in no room the mailbox lay in before. With
/// `align_in_place` (a mailbox with the mark) a mail already in place is aligned again from the
/// marked rooms, and its followers still there are taken out, so that a run that lost its state
/// finds what is left. A mail that carries a type the carrier may not place or remove where it
/// would have to (`ROOT_TYPES`) is not moved and is named in `left` (`plan` none); so are followers
/// it may not move.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    host: &dyn Host,
    mail: &str,
    view: &Value,
    room: &str,
    private: bool,
    marked: &[String],
    align_in_place: bool,
    rooms: &mut Rooms,
    tally: &mut Tally,
) -> Result<Option<Plan>, String> {
    if !refs(view, "carrier").is_empty() {
        return Ok(None);
    }
    let marks = rooms.marks(host, marked, room);
    // a top mail has no whole: without `placements` every room it lies in is its own
    let own = own_rooms(view).unwrap_or_else(|| rooms_of(view));
    let mut former = vec![];
    for r in &own {
        let counts = if marked.is_empty() {
            r != room && rooms.former(host, r)?
        } else {
            marks.contains(r)
        };
        if counts {
            former.push(r.clone());
        }
    }
    let mut left = vec![];
    if former.is_empty() {
        if !(align_in_place && !marks.is_empty()) {
            return Ok(None);
        }
        let (list, targets, heavy) = followers(host, mail, view)?;
        let mut from = marks;
        if from.len() > MAX_ROOMS {
            from.truncate(MAX_ROOMS);
            left.push(json!({ "id": mail, "reason": "rooms_left_for_next_pass" }));
        }
        let mut ops = vec![];
        follower_ops(host, &list, &from, room, rooms, &mut ops, &mut left)?;
        return Ok(Some(Plan {
            mail: mail.to_string(),
            room: room.to_string(),
            ops,
            from,
            targets,
            heavy,
            left,
        }));
    }
    let mut ops = crate::work::follow_ops(host, mail, view, room, private)?;
    let mut from: Vec<String> = ops
        .iter()
        .filter(|o| o["op"] == "remove" && o["id"] == mail)
        .filter_map(|o| o["room"].as_str().map(String::from))
        .filter(|r| r != room)
        .collect();
    from.retain(|r| rooms.usable(host, r));
    // as many rooms as one move takes; the rest go with the next pass
    for r in former {
        if from.contains(&r) {
            continue;
        }
        if from.len() >= MAX_ROOMS {
            left.push(json!({ "id": mail, "reason": "rooms_left_for_next_pass" }));
            break;
        }
        ops.push(json!({ "op": "remove", "id": mail, "room": r }));
        from.push(r);
    }
    // the carrier's rights outside the module room cover the types of `ROOT_TYPES` only
    let mut touched: Vec<String> = from.clone();
    touched.push(room.to_string());
    for r in &touched {
        if !rooms.inside(host, r)? && !movable_outside(view) {
            tally
                .left
                .push(json!({ "id": mail, "room": r, "reason": "type_outside_module_room" }));
            return Ok(None);
        }
    }
    let (list, targets, heavy) = followers(host, mail, view)?;
    follower_ops(host, &list, &from, room, rooms, &mut ops, &mut left)?;
    Ok(Some(Plan {
        mail: mail.to_string(),
        room: room.to_string(),
        ops,
        from,
        targets,
        heavy,
        left,
    }))
}

/// What the moves of one call came to, for its answer.
#[derive(Default)]
pub(crate) struct Tally {
    moved: u64,
    aligned: u64,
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
        self.moved == 0 && self.aligned == 0 && self.left.is_empty() && self.skipped_count == 0
    }

    /// How many objects were left so far (a pass compares it before and after its mails).
    pub(crate) fn left_count(&self) -> usize {
        self.left.len()
    }

    /// The tally for the caller: `{moved, aligned?, left?, leftOthers?, skipped?, skippedCount?,
    /// skippedOthers?}`, naming only objects the caller reads (`skipped` names ids, or names
    /// `dms` gives).
    pub(crate) fn answer(&self, host: &dyn Host) -> Value {
        let mut out = json!({ "moved": self.moved });
        if self.aligned > 0 {
            out["aligned"] = json!(self.aligned);
        }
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

/// A chain of alignments left half done: the mail, its rooms (`from`, aligned in groups of
/// `MAX_FROM`; `from_at` the first of the group under way), the documents still to align (at most
/// `MAX_REST`; `last`: the rest are those the mail has after that one, found again), the `next` of
/// the chain under way, and whether the mail is large.
struct Chain {
    mail: String,
    room: String,
    from: Vec<String>,
    from_at: usize,
    rest: Vec<String>,
    last: Option<String>,
    next: Option<Value>,
    heavy: bool,
}

impl Chain {
    fn state(mut self) -> Value {
        if self.rest.len() > MAX_REST {
            self.rest.truncate(MAX_REST);
            self.last = self.rest.last().cloned();
        }
        let mut s = json!({ "mail": self.mail, "room": self.room, "from": self.from,
            "rest": self.rest, "heavy": self.heavy });
        if let Some(l) = self.last {
            s["last"] = json!(l);
        }
        if self.from_at > 0 {
            s["fromAt"] = json!(self.from_at);
        }
        if let Some(n) = self.next {
            s["next"] = n;
        }
        s
    }
}

/// What a call did with a mail: its state when the chain is left half done (`None`: through).
pub(crate) struct Outcome {
    pub state: Option<Value>,
    /// the mail was left as it is for a protection against writing
    pub protected: bool,
}

/// Moves the mail of `plan` and its followers (one order), then aligns them (`align`). A mail the
/// carrier may not remove is left as it is (asked first: a refused order aborts the whole request)
/// and named in `left`; so is a mail whose move a protection against writing would refuse
/// (`protect::blocking`, reason `protected`, `room` the protecting room), which a later pass moves
/// once the protection is lifted. A large mail is only moved: its chain comes back untouched, for
/// the next call.
pub(crate) fn carry_out(
    host: &dyn Host,
    plan: Plan,
    budget: &Budget,
    tally: &mut Tally,
) -> Result<Outcome, String> {
    // a mail or follower that is write-protected, or a room the move places into or removes from
    // that is protected (kernel 0.13.0-beta.7: a write-protected object is not placed anywhere
    // else): the mail is left as it is, named in `left`, and the pass goes on
    if let Some(by) = crate::protect::blocking(host, &plan.ops) {
        tally
            .left
            .push(json!({ "id": plan.mail, "room": by, "reason": "protected" }));
        return Ok(Outcome {
            state: None,
            protected: true,
        });
    }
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
            return Ok(Outcome {
                state: None,
                protected: false,
            });
        }
    }
    let chain = Chain {
        mail: plan.mail,
        room: plan.room,
        from: plan.from,
        from_at: 0,
        rest: plan.targets,
        last: None,
        next: None,
        heavy: plan.heavy,
    };
    tally.left.extend(plan.left);
    if plan.ops.is_empty() {
        tally.aligned += 1;
    } else {
        host.order_as_system(&Value::Array(plan.ops))?;
        tally.moved += 1;
        if chain.heavy {
            // the kernel moved the parts of the whole in that order: nothing more in this call
            return Ok(Outcome {
                state: Some(chain.state()),
                protected: false,
            });
        }
    }
    Ok(Outcome {
        state: align(host, chain, budget, tally, true)?,
        protected: false,
    })
}

/// Follows the chains of `dms:alignRooms` for the documents of `chain`, each call with `next`
/// unchanged while it answers `more`; after the documents named, those the mail has after `last`;
/// then all of them again for the next group of `MAX_FROM` rooms.
/// A call is made only while `budget` lasts (the first of a call always, with `first`); returns the
/// state to go on from when the budget ends. Nothing to do where the kernel does not offer the
/// operation.
fn align(
    host: &dyn Host,
    mut chain: Chain,
    budget: &Budget,
    tally: &mut Tally,
    first: bool,
) -> Result<Option<Value>, String> {
    if !host.offers(ALIGN_ROOMS) || chain.from.is_empty() {
        return Ok(None);
    }
    let mut calls = usize::from(!first);
    loop {
        if chain.rest.is_empty() {
            // the documents after `last`, or all for the next group of rooms, found again from
            // the mail
            let last = chain.last.take();
            if last.is_none() {
                if chain.from_at + MAX_FROM >= chain.from.len() {
                    return Ok(None);
                }
                chain.from_at += MAX_FROM;
            }
            let Ok(view) = host.get_as_system(&chain.mail) else {
                return Ok(None);
            };
            let (_, targets, _) = followers(host, &chain.mail, &view)?;
            chain.rest = match last {
                // `last` gone meanwhile: the group is aligned again from the start, so nothing of
                // it is dropped
                Some(l) => match targets.iter().position(|t| *t == l) {
                    Some(i) => targets[i + 1..].to_vec(),
                    None => targets,
                },
                None => targets,
            };
            continue;
        }
        if calls > 0 && budget.spent(host) {
            return Ok(Some(chain.state()));
        }
        // a write-protected document (kernel 0.13.0-beta.7, `protectedBy`) is left where it is and
        // named in `left`: `dms` would refuse it and the refusal abort the call; a later pass, or
        // `dms:alignRooms`, aligns it once the protection is lifted
        if chain.next.is_none()
            && let Some(by) = host
                .get_as_system(&chain.rest[0])
                .ok()
                .and_then(|v| crate::protect::protected_by(&v).map(String::from))
        {
            let id = chain.rest.remove(0);
            tally
                .left
                .push(json!({ "id": id, "room": by, "reason": "protected" }));
            continue;
        }
        let group = &chain.from[chain.from_at..chain.from.len().min(chain.from_at + MAX_FROM)];
        let p = chain
            .next
            .take()
            .unwrap_or_else(|| json!({ "id": chain.rest[0], "from": group, "room": chain.room }));
        let answer = host.call_as_system(ALIGN_ROOMS, &p)?;
        calls += 1;
        tally.note(&answer);
        match (
            answer.get("more").and_then(Value::as_bool) == Some(true),
            answer.get("next").filter(|n| n.is_object()),
        ) {
            (true, Some(n)) => chain.next = Some(n.clone()),
            // done, or a `more` without `next`, which would only repeat the same call
            _ => {
                chain.rest.remove(0);
            }
        }
    }
}

/// Takes up a chain left half done (`state`, as handed out): the documents it names, then those
/// the mail has after `last`, from the `next` of the chain under way. Returns the state left and
/// whether the mail is large (then the call does no further mail).
pub(crate) fn resume(
    host: &dyn Host,
    state: &Value,
    budget: &Budget,
    tally: &mut Tally,
) -> Result<(Option<Value>, bool), String> {
    let bad = || {
        error(
            "mail.bad_params",
            "the state of a move is not one the module handed out",
            json!({ "hint": "give the cursor of the previous answer as it is, or leave it out to start" }),
        )
    };
    let strings = |key: &str| -> Result<Vec<String>, String> {
        Ok(state
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(bad)?
            .iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect())
    };
    let chain = Chain {
        mail: state
            .get("mail")
            .and_then(Value::as_str)
            .ok_or_else(bad)?
            .to_string(),
        room: state
            .get("room")
            .and_then(Value::as_str)
            .ok_or_else(bad)?
            .to_string(),
        from: strings("from")?,
        from_at: state.get("fromAt").and_then(Value::as_u64).unwrap_or(0) as usize,
        rest: strings("rest")?,
        last: state.get("last").and_then(Value::as_str).map(String::from),
        next: state.get("next").filter(|n| n.is_object()).cloned(),
        heavy: state.get("heavy").and_then(Value::as_bool) == Some(true),
    };
    if chain.from_at > 0 && chain.from_at >= chain.from.len() {
        return Err(bad());
    }
    let heavy = chain.heavy;
    Ok((align(host, chain, budget, tally, true)?, heavy))
}
