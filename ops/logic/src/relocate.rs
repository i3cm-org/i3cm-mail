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
//! Which rooms a mail leaves: a mailbox linked to another room by `linkMailboxRoom` keeps the rooms
//! it lay in before in `movedFrom` until its mails are through, and only those are left (a mail
//! someone placed in another room on purpose stays there). For a mailbox without that mark (moved
//! by an earlier version) a room counts when the mail lies there by a placement of its own, the
//! room was made by the module's carrier and no mailbox points to it now. The room of the mailbox,
//! the module room `mail`, `mail-private` and the work rooms never count. A mail with a `carrier`
//! is a part and follows its whole. At most `MAX_FROM` rooms are left per move; a mail in more is
//! taken out of the rest by the next pass.
//!
//! Outside the module room the carrier may place and remove only the types of `ROOT_TYPES`: a
//! mail or follower that carries another type is not moved there and is named in `left`.
//!
//! The work is paged by time: a further mail is begun only while half of the call's budget is
//! left, and a chain of `dms:alignRooms` is followed only while the budget lasts; what is left is
//! handed back as a state that the next call takes up first. A large mail (more than `LARGE` parts
//! and images of `dms` at one of its attachments, or an end the kernel lists only in part) is moved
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
/// The ends of a document at which `dms` hangs its parts, images and loose objects.
const DMS_ENDS: [&str; 4] = ["parts", "images", "looseParts", "looseImages"];
/// Parts, images and loose objects of `dms` at one attachment of a mail above which the mail is
/// large (see the module documentation).
pub const LARGE: usize = 250;
/// Most rooms one `dms:alignRooms` takes in `from`, and so most rooms a mail leaves per move.
pub const MAX_FROM: usize = 16;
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
pub const ROOT_TYPES: [&str; 19] = [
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
];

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

/// Whether the kernel lists end `end` of `view` only in part (`referencesTruncated`).
fn truncated(view: &Value, end: &str) -> bool {
    view.get("referencesTruncated")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|e| e.as_str() == Some(end)))
}

/// Every id at end `end` of object `id` (`view`, read as the carrier): the view's list, or, for an
/// end the kernel lists only in part, the end read page by page (at most `MAX_ENDS` ids).
fn all_refs(host: &dyn Host, id: &str, view: &Value, end: &str) -> Result<Vec<String>, String> {
    if !truncated(view, end) {
        return Ok(refs(view, end));
    }
    let mut out: Vec<String> = vec![];
    while out.len() < MAX_ENDS {
        let page = host.ends_as_system(id, end, out.len() as u32, ENDS_PAGE)?;
        let short = page.len() < ENDS_PAGE as usize;
        out.extend(page);
        if short {
            break;
        }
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

    fn of_module(&self, room: &str) -> bool {
        room == self.module || room == self.private || self.work.iter().any(|w| w == room)
    }

    /// Whether `room` is one a mailbox lay in before: one of `marked` (its `movedFrom`), or, for a
    /// mailbox without the mark, a room the module's carrier made that no mailbox points to now
    /// (read as the carrier; a room it cannot read does not count). Never a room of the module.
    fn former(&mut self, host: &dyn Host, room: &str, marked: &[String]) -> Result<bool, String> {
        if self.of_module(room) {
            return Ok(false);
        }
        if !marked.is_empty() {
            return Ok(marked.iter().any(|m| m == room));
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

/// The followers of the module's own types of mail `mail` (read as the carrier, at every level
/// down to `DEPTH` nested mails, ends the kernel lists in part read page by page), the documents
/// to align after a move (the mail, then its attachments and nested mails in the order found) and
/// whether one of its attachments is large.
type Found = (Vec<(String, Value)>, Vec<String>, bool);

fn followers(host: &dyn Host, mail: &str, view: &Value) -> Result<Found, String> {
    let mut out: Vec<(String, Value)> = vec![];
    let mut targets = vec![mail.to_string()];
    let mut heavy = false;
    let mut seen = vec![mail.to_string()];
    let mut level = vec![(mail.to_string(), view.clone())];
    for depth in 0..=DEPTH {
        let mut next = vec![];
        for (m, v) in &level {
            for end in FOLLOWER_ENDS {
                for f in all_refs(host, m, v, end)? {
                    if seen.contains(&f) {
                        continue;
                    }
                    seen.push(f.clone());
                    let Ok(fv) = host.get_as_system(&f) else {
                        continue;
                    };
                    match end {
                        "attachments" => {
                            let weight: usize = DMS_ENDS.iter().map(|e| refs(&fv, e).len()).sum();
                            if weight > LARGE || DMS_ENDS.iter().any(|e| truncated(&fv, e)) {
                                heavy = true;
                            }
                            targets.push(f.clone());
                        }
                        "embedded" => {
                            targets.push(f.clone());
                            if depth < DEPTH {
                                next.push((f.clone(), fv.clone()));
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
    Ok((out, targets, heavy))
}

/// What there is to do for top mail `mail` (`view`, read as the carrier) of a mailbox in `room`
/// (`private`: a mailbox of a connection) that lay in `marked` before (its `movedFrom`, empty for a
/// mailbox without the mark), or none when it lies in no room the mailbox lay in before. With
/// `align_in_place` (a mailbox with the mark) a mail already in place is aligned again from the
/// marked rooms, so that a run that lost its state finds what is left. A mail that carries a type
/// the carrier may not place or remove where it would have to (`ROOT_TYPES`) is not moved and is
/// named in `left` (`plan` none); so are own placements of followers it may not end.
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
    // a top mail has no whole: without `placements` every room it lies in is its own
    let own = own_rooms(view).unwrap_or_else(|| rooms_of(view));
    let mut former = vec![];
    for r in &own {
        if r != room && rooms.former(host, r, marked)? {
            former.push(r.clone());
        }
    }
    if former.is_empty() {
        if !(align_in_place && !marked.is_empty()) {
            return Ok(None);
        }
        let (_, targets, heavy) = followers(host, mail, view)?;
        let mut from = marked.to_vec();
        from.truncate(MAX_FROM);
        return Ok(Some(Plan {
            mail: mail.to_string(),
            room: room.to_string(),
            ops: vec![],
            from,
            targets,
            heavy,
            left: vec![],
        }));
    }
    let mut ops = crate::work::follow_ops(host, mail, view, room, private)?;
    let mut from: Vec<String> = ops
        .iter()
        .filter(|o| o["op"] == "remove" && o["id"] == mail)
        .filter_map(|o| o["room"].as_str().map(String::from))
        .collect();
    // as many rooms as one alignment takes; the rest go with the next pass
    for r in former {
        if from.len() >= MAX_FROM {
            break;
        }
        if !from.contains(&r) {
            ops.push(json!({ "op": "remove", "id": mail, "room": r }));
            from.push(r);
        }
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
    let mut left = vec![];
    for (id, fv) in &list {
        let Some(own) = own_rooms(fv) else {
            continue;
        };
        for r in own.iter().filter(|r| from.contains(r)) {
            if rooms.inside(host, r)? || movable_outside(fv) {
                ops.push(json!({ "op": "remove", "id": id, "room": r }));
            } else {
                left.push(json!({ "id": id, "room": r, "reason": "type_outside_module_room" }));
            }
        }
    }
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

    /// Whether anything was left that a later pass will not take along by itself.
    pub(crate) fn left_any(&self) -> bool {
        !self.left.is_empty()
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

/// A chain of alignments left half done: the mail, its rooms, the documents still to align (at
/// most `MAX_REST`; `last`: the rest are those the mail has after that one, found again), the
/// `next` of the chain under way, and whether the mail is large.
struct Chain {
    mail: String,
    room: String,
    from: Vec<String>,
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
        if let Some(n) = self.next {
            s["next"] = n;
        }
        s
    }
}

/// What a call did with a mail: its state when the chain is left half done (`None`: through).
pub(crate) struct Outcome {
    pub state: Option<Value>,
}

/// Moves the mail of `plan` and its followers (one order), then aligns them (`align`). A mail the
/// carrier may not remove is left as it is (asked first: a refused order aborts the whole request)
/// and named in `left`. A large mail is only moved: its chain comes back untouched, for the next
/// call.
pub(crate) fn carry_out(
    host: &dyn Host,
    plan: Plan,
    budget: &Budget,
    tally: &mut Tally,
) -> Result<Outcome, String> {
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
            return Ok(Outcome { state: None });
        }
    }
    let chain = Chain {
        mail: plan.mail,
        room: plan.room,
        from: plan.from,
        rest: plan.targets,
        last: None,
        next: None,
        heavy: plan.heavy,
    };
    if plan.ops.is_empty() {
        tally.aligned += 1;
    } else {
        host.order_as_system(&Value::Array(plan.ops))?;
        tally.moved += 1;
        tally.left.extend(plan.left);
        if chain.heavy {
            // the kernel moved the parts of the whole in that order: nothing more in this call
            return Ok(Outcome {
                state: Some(chain.state()),
            });
        }
    }
    Ok(Outcome {
        state: align(host, chain, budget, tally, true)?,
    })
}

/// Follows the chains of `dms:alignRooms` for the documents of `chain`, each call with `next`
/// unchanged while it answers `more`; after the documents named, those the mail has after `last`.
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
            // the documents after `last`, found again from the mail
            let Some(last) = chain.last.take() else {
                return Ok(None);
            };
            let Ok(view) = host.get_as_system(&chain.mail) else {
                return Ok(None);
            };
            let (_, targets, _) = followers(host, &chain.mail, &view)?;
            chain.rest = match targets.iter().position(|t| *t == last) {
                Some(i) => targets[i + 1..].to_vec(),
                None => vec![],
            };
            continue;
        }
        if calls > 0 && budget.spent(host) {
            return Ok(Some(chain.state()));
        }
        let p = chain.next.take().unwrap_or_else(
            || json!({ "id": chain.rest[0], "from": chain.from, "room": chain.room }),
        );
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
        rest: strings("rest")?,
        last: state.get("last").and_then(Value::as_str).map(String::from),
        next: state.get("next").filter(|n| n.is_object()).cloned(),
        heavy: state.get("heavy").and_then(Value::as_bool) == Some(true),
    };
    let heavy = chain.heavy;
    Ok((align(host, chain, budget, tally, true)?, heavy))
}
