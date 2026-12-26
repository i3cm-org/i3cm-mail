use std::cell::RefCell;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{TimeZone, Utc};
use serde_json::{Map, Value, json};

use crate::hash::{KeyInput, PartKey, mail_key};
use crate::parse::{MAX_EMBEDDED, MAX_OBJECTS, parse};
use crate::send::File;
use crate::*;

/// Upload handles and their bytes.
type Store = RefCell<Vec<(String, Vec<u8>)>>;

/// A document known to the fake kernel's `query` on `dms:Document`.
#[derive(Clone)]
struct Doc {
    id: String,
    room: String,
    key: String,
    created: String,
    duplicate_of: Option<String>,
}

const MODULE_ROOM_IDS: [&str; 6] = [
    "room-mail",
    ROOM_PRIVATE,
    ROOM_SMTP,
    ROOM_DEPOSIT,
    ROOM_TNEF,
    ROOM_ARCHIVE,
];

/// The path of a module room the fake kernel knows by id.
fn module_room_path(id: &str) -> Option<&'static str> {
    Some(match id {
        "room-mail" => "mail",
        ROOM_PRIVATE => "mail-private",
        ROOM_SMTP => "mail-work/smtp",
        ROOM_DEPOSIT => "mail-work/imap-proposal",
        ROOM_TNEF => "mail-work/tnef",
        ROOM_ARCHIVE => "mail-work/archive",
        _ => return None,
    })
}

/// The rights of one profile in `module.ts`: `(arts, types, room)` per right.
fn profile_rights(name: &str) -> Vec<(Vec<String>, Vec<String>, String)> {
    let src = include_str!("../../../i3cm/module.ts");
    let start = src.find("export const profiles").unwrap();
    let end = src[start..].find("export const carriers").unwrap() + start;
    let head = format!("{{ name: \"{name}\"");
    let at = src[start..end]
        .find(&head)
        .unwrap_or_else(|| panic!("no profile {name}"))
        + start;
    let stop = src[at + 1..end]
        .find("{ name: \"")
        .map_or(end, |i| i + at + 1);
    let list = |line: &str, key: &str| -> Vec<String> {
        let from = line.find(key).unwrap() + key.len();
        let to = line[from..].find(']').unwrap() + from;
        line[from..to]
            .split(',')
            .map(|x| x.trim().trim_matches('"').to_string())
            .filter(|x| !x.is_empty())
            .collect()
    };
    src[at..stop]
        .lines()
        .filter(|l| l.contains("sign: \"+\""))
        .map(|l| {
            let from = l.find("room: \"").unwrap() + 7;
            let room = l[from..from + l[from..].find('"').unwrap()].to_string();
            (list(l, "art: ["), list(l, "types: ["), room)
        })
        .collect()
}

/// Whether `keeper` holds `art` on type `t` at the module room `path` (a right at the root room
/// reaches every room).
fn keeper_holds(art: &str, t: &str, path: &str) -> bool {
    profile_rights("keeper").iter().any(|(arts, types, room)| {
        arts.iter().any(|a| a == art)
            && types.iter().any(|x| x == t || x == "*")
            && (room == path || room == "root")
    })
}

#[test]
fn the_carrier_may_freeze_every_type_a_finished_mail_carries() {
    // the kernel asks `freeze` on every type of the mail: its markers and logs stay with it, the
    // orders (no freeze) are detached before
    for room in ["mail", "mail-private"] {
        for t in [
            "mail:Mail",
            "mail:Imported",
            "mail:SendLog",
            "mail:ArchivePdf",
            "mail:DeliveryEvent",
            "dms:Document",
            // part types of other modules at a mail or an attachment
            "other:Note",
        ] {
            assert!(keeper_holds("freeze", t, room), "freeze {t} in {room}");
        }
    }
}

#[test]
fn the_carrier_may_freeze_a_mail_that_still_carries_its_cut_record() {
    // the kernel asks `freeze` on every type of the mail; the last cut report asks while the
    // record is still attached
    for room in ["mail", "mail-private"] {
        for t in ["mail:Mail", "mail:CutRecord", "dms:Document"] {
            assert!(keeper_holds("freeze", t, room), "freeze {t} in {room}");
        }
    }
}

#[test]
fn the_sending_drone_reads_the_mailbox_room_as_the_carrier() {
    // `sendJob` reads the room of the mail's mailbox as the carrier; without the impersonation it
    // runs in the drone's identity, which may not read rooms
    let src = include_str!("../../../i3cm/module.ts");
    assert!(src.contains("{ name: \"sendJob\", impersonates: [\"system\"] }"));
}

/// A host that records orders and answers reads from fixed data.
struct Fake {
    docs: Vec<Doc>,
    /// ids that `get` refuses (not readable)
    hidden: Vec<String>,
    /// ids whose `get` fails with another error `(id, error id)` (the kernel busy, say)
    get_fails: Vec<(String, String)>,
    /// objects the carrier cannot read (gone, or outside the room tree)
    system_hidden: Vec<String>,
    /// part types the caller's `get` leaves out (no read on them)
    hidden_parts: Vec<&'static str>,
    /// rooms the caller may not read: the kernel's read in its identity does not name them
    hidden_rooms: Vec<String>,
    mailboxes: Vec<Value>,
    views: RefCell<Vec<(String, Value)>>,
    orders: RefCell<Vec<Value>>,
    system_orders: RefCell<Vec<Value>>,
    /// orders of the carrier `owner` (assignments of `createOwnMailbox`)
    owner_orders: RefCell<Vec<Value>>,
    queries: RefCell<Vec<(String, Value)>>,
    /// upload handles the fake kernel knows; `None` = no upload support
    uploads: Option<Store>,
    /// texts `(id, text type, text)` and contents `(id, bytes)` the fake kernel returns
    texts: Vec<(String, String, String)>,
    /// whether the caller's `text` finds none (the carrier's still does)
    texts_hidden: bool,
    contents: Vec<(String, Vec<u8>)>,
    /// what `may` answers
    may: bool,
    /// answers `may` for `read@…` when set (else as `may`)
    may_read: Option<bool>,
    /// answers `may` for one object and right `(id, art)` before all else
    grants: Vec<(String, String, bool)>,
    /// rights `(room, create@T)` the caller holds at a room, as a kernel answers that asks at a
    /// room as an order creating there would
    room_grants: Vec<(String, String)>,
    /// an error `order_as_system` gives instead of applying; with `uploads_gone` the uploads are
    /// gone as well (deleted or expired meanwhile)
    fail_system_order: Option<String>,
    /// ids whose orders of the carrier the fake kernel refuses (`rights.denied`)
    refuse_ids: RefCell<Vec<String>>,
    /// `conflicts` the kernel names in the result of a carrier order
    conflicts: Option<Value>,
    uploads_gone: bool,
    /// the caller's account
    me: String,
    /// whether the caller is the module's carrier
    system: bool,
    /// answers of `query_as_system`: the first whose text stands in `where` gives its items
    found: RefCell<Vec<(String, Value)>>,
    /// whether calls of other modules' operations are offered, the calls made, and their answers
    /// in turn (then `{}`)
    offers: bool,
    calls: RefCell<Vec<(String, Value)>>,
    answers: RefCell<Vec<Result<Value, String>>>,
    /// calls of other modules' operations in the caller's identity, and their answers in turn
    /// (then `{}`)
    caller_calls: RefCell<Vec<(String, Value)>>,
    caller_answers: RefCell<Vec<Result<Value, String>>>,
    /// the work rooms (by id) an object lies in when its view names no `rooms`
    work: Vec<String>,
    /// what `may_as_system` answers (whether the carrier may freeze)
    system_may: bool,
    clock_ms: std::cell::Cell<i64>,
    tick_ms: i64,
    /// the local names the orders of the running operation created (the kernel keeps them for the
    /// whole open order, across `order` calls and identities); `next_operation` starts anew
    local_refs: RefCell<Vec<String>>,
    /// orders written so far (each scopes its local names with its own suffix)
    order_tags: RefCell<u32>,
    /// the first refused order of the request: it aborts the request (see `aborting`)
    aborted: RefCell<Option<String>>,
    /// the ids and local names of mailboxes created by the orders
    new_mailboxes: RefCell<Vec<String>>,
    /// a kernel without transactions for module code (`tx::alone` writes in the open order)
    no_tx: bool,
    /// transactions opened so far, and the orders of the open ones by id (applied at their end)
    tx_count: RefCell<u32>,
    tx_pending: RefCell<Vec<(String, Value)>>,
    /// what happened to transactions: `begin:<id>`, `end:<id>`, `rollback:<id>`, `abort:<id>`
    tx_log: RefCell<Vec<String>>,
    /// how many ends answer `order.retry` (the transaction stays open) before one goes through
    end_retries: std::cell::Cell<u32>,
    /// ids whose transactions the end refuses (as a hook of the end would; `integrity.violated`)
    refuse_end_ids: RefCell<Vec<String>>,
    /// a `tpl:publish` wrote in the open order of this call (a second one meets `order.retry`)
    published: std::cell::Cell<bool>,
    /// failed attempts reported with `fail` as the carrier (`(id, request)`), and their answers in
    /// turn (then `{"counted": true}`)
    failures: RefCell<Vec<(String, Value)>>,
    fail_answers: RefCell<Vec<Result<Value, String>>>,
    /// live references the fake kernel protects (kernel 0.13.0-beta.1): `(holder, type that
    /// declares the field, field, target)`; frozen holders are left out by the tests, as the kernel
    /// does not count them
    pointers: RefCell<Vec<(String, String, String, String)>>,
    /// parts and their wholes `(part, whole)`: deleted with the whole
    parts_of: Vec<(String, String)>,
    /// ids whose trial delete `blockers` refuses with this error id
    blockers_refuse: Vec<(String, String)>,
    /// error ids the next orders in a transaction fail with, one each
    tx_refusals: RefCell<Vec<String>>,
    /// a change to a stored view made when a transaction is refused: `(id, pointer, value)`
    tx_refusal_then: RefCell<Option<(String, String, Value)>>,
    /// the keys of the sealed cursors are not found (as a kernel whose read of them fails)
    cursor_keys_unreadable: bool,
    /// references the hook `releaseReferences` released right after a delete of the carrier
    hook_released: RefCell<Vec<(String, String, String)>>,
}

/// The account of the module's carrier `system` in the fake kernel.
const SYSTEM_ACCOUNT: &str = "acct-system";

/// The ids the fake kernel gives the module rooms.
/// The module's types marked `@noFreeze` that hang at mails and attachments.
const NO_FREEZE: [&str; 5] = [
    "mail:SendOrder",
    "mail:TnefOrder",
    "mail:ArchiveOrder",
    "mail:RecheckOrder",
    "mail:CutRecord",
];
const ROOM_PRIVATE: &str = "room-private";
const ROOM_SMTP: &str = "room-smtp";
const ROOM_DEPOSIT: &str = "room-deposit";
const ROOM_TNEF: &str = "room-tnef";
const ROOM_ARCHIVE: &str = "room-archive";

impl Fake {
    /// The caller may nothing: also not write the draft that `sending_host` lets it write.
    fn deny(&mut self) {
        self.may = false;
        self.grants.retain(|(i, a, g)| {
            !(*g && matches!(
                (i.as_str(), a.as_str()),
                ("d1", "write@mail:Mail" | "write@dms:Document")
                    | ("r1", "create@mail:Mail" | "create@mail:SendRight")
            ))
        });
    }

    fn new() -> Self {
        let mailbox = json!({ "id": "mb1", "room": "r1", "parts": [ { "type": MAILBOX, "attributes": { "name": "Accounting inbox", "server": "imap.example.org", "account": "acc", "smtpServer": "smtp.example.org" } } ] });
        Fake {
            docs: vec![],
            hidden: vec![],
            get_fails: vec![],
            system_hidden: vec![],
            hidden_parts: vec![],
            hidden_rooms: vec![],
            mailboxes: vec![],
            views: RefCell::new(vec![("mb1".into(), mailbox)]),
            orders: RefCell::new(vec![]),
            system_orders: RefCell::new(vec![]),
            owner_orders: RefCell::new(vec![]),
            queries: RefCell::new(vec![]),
            uploads: None,
            texts: vec![],
            texts_hidden: false,
            contents: vec![],
            may: false,
            may_read: None,
            // the caller may store mails in the mailbox (profile importer)
            grants: vec![
                ("r1".into(), "create@mail:Mail".into(), true),
                ("r1".into(), "create@mail:MailAttachment".into(), true),
            ],
            room_grants: vec![],
            fail_system_order: None,
            refuse_ids: RefCell::new(vec![]),
            conflicts: None,
            uploads_gone: false,
            me: "acct-person".into(),
            system: false,
            found: RefCell::new(vec![]),
            offers: false,
            calls: RefCell::new(vec![]),
            answers: RefCell::new(vec![]),
            caller_calls: RefCell::new(vec![]),
            caller_answers: RefCell::new(vec![]),
            work: [ROOM_SMTP, ROOM_DEPOSIT, ROOM_TNEF, ROOM_ARCHIVE]
                .iter()
                .map(|r| r.to_string())
                .collect(),
            system_may: true,
            clock_ms: std::cell::Cell::new(0),
            tick_ms: 0,
            local_refs: RefCell::new(vec![]),
            order_tags: RefCell::new(0),
            aborted: RefCell::new(None),
            new_mailboxes: RefCell::new(vec![]),
            no_tx: false,
            tx_count: RefCell::new(0),
            tx_pending: RefCell::new(vec![]),
            tx_log: RefCell::new(vec![]),
            end_retries: std::cell::Cell::new(0),
            refuse_end_ids: RefCell::new(vec![]),
            published: std::cell::Cell::new(false),
            failures: RefCell::new(vec![]),
            fail_answers: RefCell::new(vec![]),
            pointers: RefCell::new(vec![]),
            parts_of: vec![],
            blockers_refuse: vec![],
            tx_refusals: RefCell::new(vec![]),
            tx_refusal_then: RefCell::new(None),
            cursor_keys_unreadable: false,
            hook_released: RefCell::new(vec![]),
        }
    }

    /// A live reference of `holder` (field `field` declared by `type_`) to `target`.
    fn point(&self, holder: &str, type_: &str, field: &str, target: &str) {
        self.pointers
            .borrow_mut()
            .push((holder.into(), type_.into(), field.into(), target.into()));
    }

    /// What the orders so far delete, with `more`, and the parts of all of it.
    fn deleted_set(&self, more: &[String]) -> Vec<String> {
        let mut set: Vec<String> = self
            .ops()
            .iter()
            .filter(|o| o["op"] == "delete")
            .filter_map(|o| o["id"].as_str().map(String::from))
            .chain(more.iter().cloned())
            .collect();
        loop {
            let add: Vec<String> = self
                .parts_of
                .iter()
                .filter(|(p, w)| set.contains(w) && !set.contains(p))
                .map(|(p, _)| p.clone())
                .collect();
            if add.is_empty() {
                return set;
            }
            set.extend(add);
        }
    }

    /// As the kernel: the live references from outside the deleted set (what the orders delete,
    /// and `more`) that point into it, not unlinked by the orders, in the kernel's shape.
    fn blockers_of(&self, more: &[String]) -> Vec<Value> {
        let set = self.deleted_set(more);
        let ops = self.ops();
        let unlinked = |h: &str, f: &str, t: &str| {
            ops.iter().any(|o| {
                o["op"] == "unlink"
                    && o["id"] == h
                    && o["end"] == f
                    && o.get("target").is_none_or(|x| x.is_null() || *x == t)
            })
        };
        self.pointers
            .borrow()
            .iter()
            .filter(|(h, _, f, t)| {
                set.contains(t)
                    && !set.contains(h)
                    && !unlinked(h, f, t)
                    && !self
                        .hook_released
                        .borrow()
                        .iter()
                        .any(|(a, b, c)| a == h && b == f && c == t)
            })
            .map(|(h, ty, f, t)| json!({ "object": h, "type": ty, "field": f, "target": t }))
            .collect()
    }

    /// As the kernel applies an order of the carrier, operation by operation: an `unlink` naming
    /// its `target` needs that reference to be there (`reference.not_found`), and after each
    /// `delete` the hook `releaseReferences` runs at once and releases the module's own
    /// references to the deleted object (recorded in `hook_released`).
    fn references_in_order(&self, ops: &Value) -> Result<(), String> {
        let list = ops
            .get("ops")
            .unwrap_or(ops)
            .as_array()
            .cloned()
            .unwrap_or_default();
        let earlier = self.ops();
        let gone = |h: &str, f: &str, t: &str, upto: &[Value]| {
            self.hook_released
                .borrow()
                .iter()
                .any(|(a, b, c)| a == h && b == f && c == t)
                || earlier.iter().chain(upto.iter()).any(|o| {
                    o["op"] == "unlink" && o["id"] == h && o["end"] == f && o["target"] == t
                })
        };
        for (n, op) in list.iter().enumerate() {
            match op["op"].as_str() {
                Some("unlink") => {
                    let Some(t) = op["target"].as_str() else {
                        continue;
                    };
                    let (h, f) = (
                        op["id"].as_str().unwrap_or(""),
                        op["end"].as_str().unwrap_or(""),
                    );
                    let there = self
                        .pointers
                        .borrow()
                        .iter()
                        .any(|(a, _, b, c)| a == h && b == f && c == t);
                    if !there || gone(h, f, t, &list[..n]) {
                        return Err(error(
                            "reference.not_found",
                            "no such reference",
                            json!({ "id": h, "end": f, "target": t }),
                        ));
                    }
                }
                Some("delete") => {
                    let Some(d) = op["id"].as_str() else {
                        continue;
                    };
                    let released: Vec<(String, String, String)> = self
                        .pointers
                        .borrow()
                        .iter()
                        .filter(|(h, ty, f, t)| {
                            t == d
                                && crate::release::release_of(ty, f).is_some()
                                && !gone(h, f, t, &list[..n])
                        })
                        .map(|(h, _, f, t)| (h.clone(), f.clone(), t.clone()))
                        .collect();
                    self.hook_released.borrow_mut().extend(released);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The kernel's check at the end of the order: `object.referenced` while a live reference
    /// from outside points at what the orders delete.
    fn end_of_order(&self) -> Result<(), String> {
        let b = self.blockers_of(&[]);
        if b.is_empty() {
            return Ok(());
        }
        Err(error(
            "object.referenced",
            "live references point at what the order deletes",
            json!({ "blockers": b, "total": b.len(), "more_hidden": false }),
        ))
    }

    /// What the kernel does with an order of the carrier (`order_as_system` without the abort).
    fn system_order(&self, ops: &Value) -> Result<Value, String> {
        let r = self.system_order_checked(ops)?;
        self.system_orders.borrow_mut().push(ops.clone());
        Ok(r)
    }

    /// The checks of an order of the carrier and its answer, without recording it.
    fn system_order_checked(&self, ops: &Value) -> Result<Value, String> {
        if let Some(e) = &self.fail_system_order {
            if self.uploads_gone {
                self.uploads.as_ref().unwrap().borrow_mut().clear();
            }
            return Err(e.clone());
        }
        let text = ops.to_string();
        if let Some(id) = self
            .refuse_ids
            .borrow()
            .iter()
            .find(|i| text.contains(&format!("\"id\":\"{i}\"")))
        {
            return Err(error("rights.denied", "refused", json!({ "id": id })));
        }
        // as the kernel: an order expecting versions is refused when an object it names has
        // another version now (only objects whose view names a version are checked)
        if let Some(expect) = ops.get("expectVersions").and_then(Value::as_object) {
            for (id, want) in expect {
                let now = self
                    .views
                    .borrow()
                    .iter()
                    .find(|(i, _)| i == id)
                    .and_then(|(_, v)| v.get("_version").and_then(Value::as_i64));
                if let Some(n) = now
                    && want.as_i64() != Some(n)
                {
                    return Err(error(
                        "version.changed",
                        "the object changed meanwhile",
                        json!({ "id": id, "expected": want, "actual": n }),
                    ));
                }
            }
        }
        // module code's uploads made in the caller's identity cannot be assigned by the carrier (only
        // handles of the request's parameters can)
        uploads_owned(ops, "put-")?;
        self.references_in_order(ops)?;
        self.check_order(ops, true)?;
        let mut r = result_for(ops);
        if let Some(c) = &self.conflicts {
            r["conflicts"] = c.clone();
        }
        Ok(r)
    }

    /// As the kernel (0.13): a refused order or call of module code aborts the whole request,
    /// also when the code catches the error and goes on; every later order fails the same way.
    fn aborting(&self, f: impl FnOnce() -> Result<Value, String>) -> Result<Value, String> {
        if let Some(e) = self.aborted.borrow().clone() {
            return Err(e);
        }
        let r = f();
        if let Err(e) = &r {
            self.aborted.borrow_mut().get_or_insert_with(|| e.clone());
        }
        r
    }

    /// A further operation on the same fake kernel: its orders are a new open order, whose local
    /// names start anew.
    fn next_operation(&self) {
        self.local_refs.borrow_mut().clear();
        self.aborted.borrow_mut().take();
    }

    /// Whether `id` is a mailbox: a view or a listed mailbox with that id, or one an order created.
    fn is_mailbox(&self, id: &str) -> bool {
        self.new_mailboxes.borrow().iter().any(|m| m == id)
            || self.mailboxes.iter().any(|m| m["id"] == id)
            || self
                .views
                .borrow()
                .iter()
                .any(|(i, v)| i == id && crate::import::part(v, MAILBOX).is_some())
    }

    /// What the kernel checks in every order before applying it: a local name is used once per
    /// open order (`order.duplicate_ref`), a `move` names the room it leaves (`move.from_required`;
    /// the kernel asks for it only of an object lying in several rooms of its own, which a mailbox
    /// in a work room does), and, for the carrier (`keeper`), place and remove of a mailbox need
    /// the right on every explicit type of the object, `dms:Channel` included (`rights.denied`).
    fn check_order(&self, ops: &Value, keeper: bool) -> Result<(), String> {
        let list = ops
            .get("ops")
            .unwrap_or(ops)
            .as_array()
            .cloned()
            .unwrap_or_default();
        for op in &list {
            if op["op"] == "move" && op.get("from").is_none_or(Value::is_null) {
                return Err(error(
                    "move.from_required",
                    "the object lies in several rooms of its own; name the one it leaves",
                    json!({ "id": op["id"] }),
                ));
            }
            if keeper {
                let id = op["id"].as_str().unwrap_or_default();
                let arts: Vec<(&str, &Value)> = match op["op"].as_str() {
                    Some("place") => vec![("place", &op["room"])],
                    Some("remove") => vec![("remove", &op["room"])],
                    Some("move") => vec![("place", &op["room"]), ("remove", &op["from"])],
                    _ => vec![],
                };
                for (art, room) in arts {
                    let Some(path) = room.as_str().and_then(module_room_path) else {
                        continue;
                    };
                    // as the kernel: place and remove on every explicit type of the object (a
                    // mailbox also carries its channel part; supertype parts are implied)
                    let mut types: Vec<String> = self
                        .views
                        .borrow()
                        .iter()
                        .filter(|(i, _)| i == id)
                        .flat_map(|(_, v)| {
                            v["parts"]
                                .as_array()
                                .cloned()
                                .unwrap_or_default()
                                .into_iter()
                                .filter_map(|p| p["type"].as_str().map(str::to_string))
                        })
                        // and the types the same order attaches to it
                        .chain(
                            list.iter()
                                .filter(|o| o["op"] == "attach" && o["id"] == id)
                                .filter_map(|o| o["type"].as_str().map(str::to_string)),
                        )
                        .filter(|t| t != DOCUMENT)
                        .collect();
                    if self.is_mailbox(id) {
                        types.extend([MAILBOX.to_string(), crate::channel::CHANNEL.to_string()]);
                    }
                    for t in types.iter().map(String::as_str) {
                        if !keeper_holds(art, t, path) {
                            return Err(error(
                                "rights.denied",
                                "right missing",
                                json!({ "art": art, "type": t, "room": path }),
                            ));
                        }
                    }
                }
            }
        }
        // as the component writes it: the local names scoped for this order (`scope`), kept with
        // those of every earlier order of the request
        let tag = {
            let mut n = self.order_tags.borrow_mut();
            *n += 1;
            format!("t{n}")
        };
        let mut seen = self.local_refs.borrow_mut();
        for op in &list {
            if op["op"] != "create" {
                continue;
            }
            let Some(r) = op["ref"].as_str() else {
                continue;
            };
            let name = crate::scope::scoped(r, &tag);
            if seen.contains(&name) {
                return Err(error(
                    "order.duplicate_ref",
                    "local reference used twice",
                    json!({ "ref": r }),
                ));
            }
            seen.push(name);
            if op["types"].get(MAILBOX).is_some() {
                let mut m = self.new_mailboxes.borrow_mut();
                m.push(r.to_string());
                m.push(format!("id-{r}"));
            }
        }
        Ok(())
    }

    /// The operations of every order, the caller's and the carrier's.
    fn ops(&self) -> Vec<Value> {
        self.orders
            .borrow()
            .iter()
            .chain(self.system_orders.borrow().iter())
            .flat_map(|o| o.as_array().cloned().unwrap_or_default())
            .collect()
    }
}

fn result_for(ops: &Value) -> Value {
    let mut out = serde_json::Map::new();
    // an order is a list of operations, or {ops, expectVersions}
    let list = ops.get("ops").unwrap_or(ops);
    for op in list.as_array().unwrap() {
        if op["op"] == "create" {
            let r = op["ref"].as_str().unwrap();
            out.insert(r.into(), json!(format!("id-{r}")));
        }
    }
    Value::Object(out)
}

impl Fake {
    /// a page of the stored mails with the key of the filter, without the ones in `hidden`
    fn docs_page(&self, filter: &Value, hidden: &[String]) -> Value {
        let w = filter["where"].as_str().unwrap();
        let key = w
            .trim_start_matches("contentHash = '")
            .trim_end_matches('\'');
        let limit = filter["limit"].as_u64().unwrap() as usize;
        let after = filter["after"].as_str();
        let mut hits: Vec<&Doc> = self
            .docs
            .iter()
            .filter(|d| d.key == key && !hidden.contains(&d.id))
            .collect();
        hits.sort_by(|a, b| a.id.cmp(&b.id));
        let hits: Vec<&Doc> = hits
            .into_iter()
            .filter(|d| after.is_none_or(|a| d.id.as_str() > a))
            .collect();
        let page: Vec<Value> = hits
            .iter()
            .take(limit)
            .map(|d| json!({ "id": d.id, "room": d.room, "created_at": d.created }))
            .collect();
        let next = if hits.len() > limit {
            Some(hits[limit - 1].id.clone())
        } else {
            None
        };
        json!({ "items": page, "next": next })
    }

    /// an object created in this order: its content as the kernel stored it
    fn created_content(&self, id: &str) -> Option<Value> {
        let (r, store) = (id.strip_prefix("id-")?, self.uploads.as_ref()?);
        let ops = self.ops();
        let c = ops.iter().find(|o| o["op"] == "content" && o["id"] == r)?;
        let h = c["upload"].as_str()?;
        let store = store.borrow();
        // an uncut mail (it gets the cut record) stored from a handle the fake holds no bytes for
        // (an upload of any size): the handle's name stands for the bytes, unless the test gave
        // the stored object a view of its own
        let held = store.iter().any(|(k, _)| k == h);
        let uncut = ops
            .iter()
            .any(|o| (o["id"] == id || o["ref"] == r) && o.to_string().contains(CUT_RECORD));
        if !held && (!uncut || self.views.borrow().iter().any(|(i, _)| i == id)) {
            return None;
        }
        let d = store
            .iter()
            .find(|(k, _)| k == h)
            .map(|(_, d)| d.clone())
            .unwrap_or_else(|| h.as_bytes().to_vec());
        Some(
            json!({ "id": id, "content": { "size": d.len(), "sha256": crate::hash::sha256_hex(&d) } }),
        )
    }

    fn doc_view(&self, id: &str) -> Option<Value> {
        self.docs.iter().find(|d| d.id == id).map(|d| {
            let refs = match &d.duplicate_of {
                Some(o) => json!({ "duplicateOf": [o] }),
                None => json!({}),
            };
            json!({ "id": d.id, "room": d.room, "rooms": [d.room], "created_at": d.created, "parts": [], "references": refs })
        })
    }
}

/// As the kernel: a query of module code follows no reference (`query.path_not_allowed`), unless its
/// `where` is one named filter alone, which the catalog declares.
fn no_reference_path(filter: &Value) {
    // the Struct attributes of the module's types, which the kernel's filters do not reach
    const STRUCTS: [&str; 4] = ["started", "begun", "entries", "events"];
    const ENDS: [&str; 30] = [
        "archiveCopies",
        "archivePdf",
        "archiveTask",
        "attachments",
        "carrier",
        "concerns",
        "deposit",
        "duplicateOf",
        "embedded",
        "files",
        "fromTnef",
        "letterhead",
        "letterheadSeries",
        "letterheadEdition",
        "series",
        "mail",
        "mailbox",
        "mails",
        "readableMailboxes",
        "readers",
        "recheck",
        "replacedBy",
        "replacement",
        "replacementFor",
        "replaces",
        "room",
        "roomMailbox",
        "source",
        "sources",
        "tnefParts",
    ];
    let w = filter
        .get("where")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let alone = w.starts_with('@')
        && w[1..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == ':' || c == '_');
    if alone {
        return;
    }
    let (mut word, mut quoted) = (String::new(), false);
    for c in w.chars() {
        // a quoted literal is no path
        if c == '\'' {
            quoted = !quoted;
            word.clear();
        } else if quoted {
        } else if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            assert!(
                !(c == '.' && ENDS.contains(&word.as_str())),
                "query.path_not_allowed: {w}"
            );
            // as the kernel: a Struct attribute is no path of the filter language
            assert!(
                !STRUCTS.contains(&word.as_str()),
                "path.unknown_step: {word} in {w}"
            );
            word.clear();
        }
    }
}

impl Host for Fake {
    fn blockers_as_system(&self, ids: &[String]) -> Result<Value, String> {
        if let Some((_, e)) = self.blockers_refuse.iter().find(|(i, _)| ids.contains(i)) {
            return Err(error(e, "the trial delete was refused", json!({})));
        }
        let b = self.blockers_of(ids);
        Ok(json!({ "blockers": b, "total": b.len(), "more_hidden": false }))
    }

    fn get(&self, id: &str) -> Result<Value, String> {
        if let Some(v) = self.created_content(id) {
            return Ok(v);
        }
        if self.hidden.iter().any(|h| h == id) {
            return Err(error("rights.denied", "not readable", json!({})));
        }
        if let Some((_, e)) = self.get_fails.iter().find(|(i, _)| i == id) {
            return Err(error(e, "cannot read now", json!({})));
        }
        if let Some((_, v)) = self.views.borrow().iter().find(|(i, _)| i == id) {
            let mut v = v.clone();
            if let Some(ps) = v.get_mut("parts").and_then(Value::as_array_mut) {
                ps.retain(|p| !self.hidden_parts.iter().any(|t| p["type"] == *t));
            }
            if let Some(rs) = v.get_mut("rooms").and_then(Value::as_array_mut) {
                rs.retain(|r| !self.hidden_rooms.iter().any(|h| r == h));
            }
            return Ok(v);
        }
        if let Some(d) = self.docs.iter().find(|d| d.id == id) {
            let refs = match &d.duplicate_of {
                Some(o) => json!({ "duplicateOf": [o] }),
                None => json!({}),
            };
            return Ok(
                json!({ "id": d.id, "room": d.room, "created_at": d.created, "parts": [], "references": refs }),
            );
        }
        Err(error(
            "object.not_found",
            "no such object",
            json!({ "id": id }),
        ))
    }

    fn query(&self, type_: &str, filter: &Value) -> Result<Value, String> {
        no_reference_path(filter);
        self.queries
            .borrow_mut()
            .push((type_.to_string(), filter.clone()));
        match type_ {
            MAIL => Ok(self.docs_page(filter, &self.hidden)),
            MAILBOX => Ok(Value::Array(self.mailboxes.clone())),
            _ => Ok(json!([])),
        }
    }

    fn order(&self, ops: &Value) -> Result<Value, String> {
        self.aborting(|| {
            // uploads belong to who made them: the caller cannot assign one of the carrier
            uploads_owned(ops, "sys-")?;
            self.check_order(ops, false)?;
            self.orders.borrow_mut().push(ops.clone());
            Ok(result_for(ops))
        })
    }

    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        // a failure of the carrier's read: an entry `system:<id>` of `get_fails`
        if let Some((_, e)) = self
            .get_fails
            .iter()
            .find(|(i, _)| i.strip_prefix("system:") == Some(id))
        {
            return Err(error(e, "cannot read now", json!({})));
        }
        if self.system_hidden.iter().any(|h| h == id) {
            return Err(error(
                "object.not_found",
                "no such object",
                json!({ "id": id }),
            ));
        }
        if let Some(v) = self.created_content(id) {
            return Ok(v);
        }
        // the carrier reads what the caller may not; an object whose view names no rooms lies in
        // its room and the work rooms of the fake
        let mut v = self
            .views
            .borrow()
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, v)| v.clone())
            .or_else(|| self.doc_view(id))
            .ok_or_else(|| error("object.not_found", "no such object", json!({ "id": id })))?;
        if v.get("rooms").is_none() && v.is_object() {
            let mut rooms: Vec<Value> = v.get("room").cloned().into_iter().collect();
            rooms.extend(self.work.iter().map(|w| json!(w)));
            v["rooms"] = json!(rooms);
        }
        // the kernel reports every object's version; a mailbox of a test that names none is at 1
        if v.get("_version").is_none() && crate::import::part(&v, MAILBOX).is_some() {
            v["_version"] = json!(1);
        }
        Ok(v)
    }

    fn query_as_system(&self, type_: &str, filter: &Value) -> Result<Value, String> {
        no_reference_path(filter);
        self.queries
            .borrow_mut()
            .push((format!("system:{type_}"), filter.clone()));
        // the cursor joins the text the keys are looked for in (`<where> after=<cursor>`), so that a
        // test can answer a later page with a key of its own
        let w = match filter["after"].as_str() {
            Some(a) => format!("{} after={a}", filter["where"].as_str().unwrap_or_default()),
            None => filter["where"].as_str().unwrap_or_default().to_string(),
        };
        let w = w.as_str();
        let items = self
            .found
            .borrow()
            .iter()
            .find(|(k, _)| w.contains(k.as_str()))
            .map(|(_, v)| v.clone());
        if let Some(items) = items {
            // an object is a whole page, with its `next`
            return Ok(if items.is_object() {
                items
            } else {
                json!({ "items": items, "next": null })
            });
        }
        if type_ == MAIL {
            // without a prepared answer the carrier finds every stored mail with the key
            return Ok(self.docs_page(filter, &self.system_hidden));
        }
        if type_ == crate::cursor::CURSOR_KEY {
            // the keys of the sealed cursors the module made, as the kernel stores them
            if self.cursor_keys_unreadable {
                return Ok(json!({ "items": [], "next": null }));
            }
            let all: Vec<Value> = self
                .orders
                .borrow()
                .iter()
                .chain(self.system_orders.borrow().iter())
                .flat_map(|o| {
                    o.get("ops")
                        .unwrap_or(o)
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                })
                .collect();
            let items: Vec<Value> = all
                .iter()
                .filter(|o| o["op"] == "create" && o["types"].get(type_).is_some())
                .map(|o| {
                    json!({ "id": format!("id-{}", o["ref"].as_str().unwrap_or_default()),
                    "parts": [ { "type": type_, "attributes": o["types"][type_] } ] })
                })
                .collect();
            return Ok(json!({ "items": items, "next": null }));
        }
        if type_ != MAILBOX {
            return Ok(json!({ "items": [], "next": null }));
        }
        // mailboxes in pages of `limit`, `after` the id of the last one of the page before
        let limit = filter["limit"].as_u64().unwrap_or(100) as usize;
        let start = match filter["after"].as_str() {
            Some(a) => self
                .mailboxes
                .iter()
                .position(|m| m["id"] == a)
                .map_or(self.mailboxes.len(), |i| i + 1),
            None => 0,
        };
        // attribute values in the filter pick the mailboxes that name them at the top level
        let picked: Vec<Value> = self
            .mailboxes
            .iter()
            .filter(|m| {
                ["connection", "server", "account"]
                    .iter()
                    .all(|k| filter.get(*k).is_none_or(|v| m.get(*k) == Some(v)))
            })
            .cloned()
            .collect();
        let page: Vec<Value> = picked.iter().skip(start).take(limit).cloned().collect();
        let next = if start + limit < picked.len() {
            page.last().map(|m| m["id"].clone())
        } else {
            None
        };
        Ok(json!({ "items": page, "next": next }))
    }

    fn order_as_owner(&self, ops: &Value) -> Result<Value, String> {
        self.aborting(|| {
            self.check_order(ops, false)?;
            self.owner_orders.borrow_mut().push(ops.clone());
            Ok(result_for(ops))
        })
    }

    fn order_as_system(&self, ops: &Value) -> Result<Value, String> {
        self.aborting(|| self.system_order(ops))
    }

    fn transactions(&self) -> bool {
        !self.no_tx
    }

    // as the kernel: a transaction runs beside the open order; its errors abort only it
    fn begin_transaction_as_system(&self, request: &Value) -> Result<Value, String> {
        let id = {
            let mut n = self.tx_count.borrow_mut();
            *n += 1;
            format!("tx{n}")
        };
        self.tx_log.borrow_mut().push(format!("begin:{id}"));
        Ok(json!({ "id": id, "state": "open", "ttl": request["ttl"] }))
    }

    fn order_in_transaction_as_system(&self, tx: &str, order: &Value) -> Result<Value, String> {
        assert!(
            order.get("ops").is_some(),
            "an order of a transaction is {{ops, …}}"
        );
        let refusal = {
            let mut r = self.tx_refusals.borrow_mut();
            (!r.is_empty()).then(|| r.remove(0))
        };
        if let Some(e) = refusal {
            if let Some((id, pointer, v)) = self.tx_refusal_then.borrow_mut().take() {
                let mut views = self.views.borrow_mut();
                let view = &mut views.iter_mut().find(|(i, _)| *i == id).unwrap().1;
                let (parent, key) = pointer.rsplit_once('/').unwrap();
                view.pointer_mut(parent).unwrap()[key] = v;
            }
            self.tx_pending.borrow_mut().retain(|(t, _)| t != tx);
            self.tx_log.borrow_mut().push(format!("abort:{tx}"));
            return Err(error(&e, "refused", json!({})));
        }
        // as the kernel: a pickup ticket module code made (`put-upload`, `content-ticket`) lies in
        // the open order and is not valid in a transaction of its own; a room is not written in
        // a transaction
        for (i, op) in order["ops"].as_array().into_iter().flatten().enumerate() {
            let bad = if op["op"] == "content"
                && (op.get("upload").is_some() || op.get("ticket").is_some())
            {
                Some(("ticket.invalid", "the ticket is not valid here"))
            } else if op["op"] == "create" && op["types"].get(ROOM).is_some() {
                Some((
                    "tx.unsupported",
                    "room_anc cannot be written in a transaction",
                ))
            } else {
                None
            };
            if let Some((e, d)) = bad {
                self.tx_pending.borrow_mut().retain(|(t, _)| t != tx);
                self.tx_log.borrow_mut().push(format!("abort:{tx}"));
                return Err(error(e, d, json!({ "op_index": i })));
            }
        }
        match self.system_order_checked(order) {
            Ok(r) => {
                // recorded as `order_as_system` would get it: the operations, with the versions
                // they expect
                let recorded = if order.get("expectVersions").is_some() {
                    order.clone()
                } else {
                    order["ops"].clone()
                };
                self.tx_pending
                    .borrow_mut()
                    .push((tx.to_string(), recorded));
                Ok(r)
            }
            Err(e) => {
                self.tx_pending.borrow_mut().retain(|(t, _)| t != tx);
                self.tx_log.borrow_mut().push(format!("abort:{tx}"));
                Err(e)
            }
        }
    }

    fn end_transaction_as_system(&self, tx: &str, _request: &Value) -> Result<Value, String> {
        if self.end_retries.get() > 0 {
            self.end_retries.set(self.end_retries.get() - 1);
            return Err(error("order.retry", "an object is busy", json!({})));
        }
        let ops: Vec<Value> = self
            .tx_pending
            .borrow()
            .iter()
            .filter(|(t, _)| t == tx)
            .map(|(_, o)| o.clone())
            .collect();
        self.tx_pending.borrow_mut().retain(|(t, _)| t != tx);
        let text = Value::Array(ops.clone()).to_string();
        if let Some(id) = self
            .refuse_end_ids
            .borrow()
            .iter()
            .find(|i| text.contains(&format!("\"id\":\"{i}\"")))
        {
            self.tx_log.borrow_mut().push(format!("abort:{tx}"));
            return Err(error(
                "integrity.violated",
                "refused at the end",
                json!({ "id": id }),
            ));
        }
        self.tx_log.borrow_mut().push(format!("end:{tx}"));
        self.system_orders.borrow_mut().extend(ops);
        Ok(json!({}))
    }

    fn rollback_transaction_as_system(&self, tx: &str) -> Result<Value, String> {
        self.tx_pending.borrow_mut().retain(|(t, _)| t != tx);
        self.tx_log.borrow_mut().push(format!("rollback:{tx}"));
        Ok(json!({ "id": tx, "state": "rolled_back" }))
    }

    fn fail_as_system(&self, id: &str, request: &Value) -> Result<Value, String> {
        self.failures
            .borrow_mut()
            .push((id.to_string(), request.clone()));
        let answer = {
            let mut a = self.fail_answers.borrow_mut();
            if a.is_empty() {
                Ok(json!({ "counted": true, "failed": request["final"] == true }))
            } else {
                a.remove(0)
            }
        };
        // as the kernel: a reported attempt writes the object in an order of its own (its
        // failure part), which gives it a new version
        if answer.is_ok()
            && let Some((_, v)) = self.views.borrow_mut().iter_mut().find(|(i, _)| i == id)
            && let Some(n) = v.get("_version").and_then(Value::as_i64)
        {
            v["_version"] = json!(n + 1);
        }
        answer
    }
    fn uploads(&self) -> bool {
        self.uploads.is_some()
    }

    fn content_ticket_as_system(&self, id: &str) -> Result<String, String> {
        Ok(format!("ticket-{id}"))
    }

    fn rooms(&self) -> Result<Value, String> {
        // the module room `mail` only with uploads, as before (WIT 0.6.2); the rooms of 0.13 always
        let mut r = json!({
            "mail-private": ROOM_PRIVATE, "mail-work/smtp": ROOM_SMTP,
            "mail-work/imap-proposal": ROOM_DEPOSIT, "mail-work/tnef": ROOM_TNEF,
            "mail-work/archive": ROOM_ARCHIVE,
        });
        if self.uploads.is_some() {
            r["mail"] = json!("room-mail");
        }
        Ok(r)
    }

    fn upload(&self, handle: &str) -> Result<Vec<u8>, String> {
        let store = self
            .uploads
            .as_ref()
            .ok_or_else(|| error("mail.upload", "no uploads", json!({})))?;
        if handle == "huge" {
            return Err(error(
                "module.content_too_large",
                "larger than 16 MiB",
                json!({}),
            ));
        }
        if handle == "used" {
            return Err(error(
                "upload.consumed",
                "the upload is used up",
                json!({ "id": handle }),
            ));
        }
        store
            .borrow()
            .iter()
            .find(|(h, _)| h == handle)
            .map(|(_, d)| d.clone())
            .ok_or_else(|| {
                error(
                    "upload.not_found",
                    "no such upload",
                    json!({ "id": handle }),
                )
            })
    }

    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        if self.hidden.iter().any(|h| h == id) {
            return Err(error("rights.denied", "not readable", json!({})));
        }
        self.contents
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, d)| d.clone())
            .ok_or_else(|| error("object.not_found", "no content", json!({ "id": id })))
    }

    fn text(&self, id: &str, text_type: &str) -> Result<String, String> {
        if self.texts_hidden {
            return Err(error(
                "text.none",
                "the object has no such text",
                json!({ "id": id }),
            ));
        }
        self.text_as_system(id, text_type)
    }

    fn text_as_system(&self, id: &str, text_type: &str) -> Result<String, String> {
        self.texts
            .iter()
            .find(|(i, t, _)| i == id && t == text_type)
            .map(|(_, _, x)| x.clone())
            .ok_or_else(|| {
                error(
                    "text.none",
                    "the object has no such text",
                    json!({ "id": id }),
                )
            })
    }

    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        // as the kernel: a type that needs a host (`mail:Mailbox` requires `dms:Channel`) is only
        // ever attached, so asked alone on a room or on an object that is no channel it is `false`
        if art == "create@mail:Mailbox" {
            return Ok(false);
        }
        // as the kernel (WIT 0.10 and later): asked at a room, `create` answers as an order
        // creating there would, also when the room is not readable (a drone or worker assigned
        // without a room never reads the room objects): `room_grants`, else the grants for the
        // room; the blanket `may` reaches a room only for the marker of the work rooms
        if art.starts_with("create@") && MODULE_ROOM_IDS.contains(&id) {
            if self.room_grants.iter().any(|(i, a)| i == id && a == art) {
                return Ok(true);
            }
            if let Some((_, _, g)) = self.grants.iter().rfind(|(i, a, _)| i == id && a == art) {
                return Ok(*g);
            }
            return Ok(art == "create@mail:Report" && id != "room-mail" && self.may);
        }
        // the last grant given for an object and right counts
        if let Some((_, _, g)) = self.grants.iter().rfind(|(i, a, _)| i == id && a == art) {
            return Ok(*g);
        }
        // as the kernel: an object the caller cannot read gives false for every art
        if self.hidden.iter().any(|h| h == id) {
            return Ok(false);
        }
        // the marker of the mailing module's carrier only where a test grants it
        if art == crate::guard::CAMPAIGN_WRITE {
            return Ok(false);
        }
        if art.starts_with("read@")
            && let Some(r) = self.may_read
        {
            return Ok(r);
        }
        Ok(self.may)
    }

    fn me(&self) -> Result<String, String> {
        Ok(self.me.clone())
    }

    fn may_as_system(&self, id: &str, art: &str) -> Result<bool, String> {
        // an object whose orders the kernel refuses (`refuse_ids`): asked first, it says no
        if self.refuse_ids.borrow().iter().any(|i| i == id) {
            return Ok(false);
        }
        // as the kernel: `freeze` on the whole object is no while a type that never freezes (an
        // order of the module) hangs at it; asked on one type (`freeze@mail:Mail`) it is the right
        if art == "freeze"
            && self.views.borrow().iter().any(|(i, v)| {
                i == id
                    && v["parts"].as_array().is_some_and(|p| {
                        p.iter()
                            .any(|x| NO_FREEZE.contains(&x["type"].as_str().unwrap_or("")))
                    })
            })
        {
            return Ok(false);
        }
        Ok(self.system_may)
    }

    fn offers(&self, _op: &str) -> bool {
        self.offers
    }

    fn call_as_system(&self, op: &str, params: &Value) -> Result<Value, String> {
        self.calls
            .borrow_mut()
            .push((op.to_string(), params.clone()));
        // as the kernel: the open order wrote a publication; a second one meets objects a
        // transaction committed after the order began
        if op == "tpl:publish" && self.published.get() {
            return Err(error(
                "order.retry",
                "the order wrote before, and an object it now writes changed meanwhile",
                json!({}),
            ));
        }
        let answer = {
            let mut a = self.answers.borrow_mut();
            if a.is_empty() {
                Ok(json!({}))
            } else {
                a.remove(0)
            }
        };
        if op == "tpl:publish" && answer.is_ok() {
            self.published.set(true);
        }
        // as `dms`: the object becomes a channel (its part attached if missing, its room linked if
        // missing), and its lists are set
        if op == crate::channel::ADOPT_CHANNEL && answer.is_ok() {
            let id = params["id"].as_str().unwrap_or_default();
            let mut views = self.views.borrow_mut();
            if let Some((_, v)) = views.iter_mut().find(|(i, _)| i == id) {
                let parts = v["parts"].as_array_mut().unwrap();
                if !parts.iter().any(|p| p["type"] == crate::channel::CHANNEL) {
                    parts.push(json!({ "type": crate::channel::CHANNEL, "attributes": { "name": params["name"], "kind": params["kind"], "state": "active" } }));
                }
                let c = parts
                    .iter_mut()
                    .find(|p| p["type"] == crate::channel::CHANNEL)
                    .unwrap();
                c["attributes"]["ingestTypes"] = params["ingestTypes"].clone();
                c["attributes"]["ingestRooms"] = params["ingestRooms"].clone();
                if v.get("references").is_none() {
                    v["references"] = json!({});
                }
                if v["references"].get("channelRoom").is_none() {
                    v["references"]["channelRoom"] = json!([params["room"]]);
                }
            }
        }
        answer
    }

    fn call(&self, op: &str, params: &Value) -> Result<Value, String> {
        self.caller_calls
            .borrow_mut()
            .push((op.to_string(), params.clone()));
        let mut a = self.caller_answers.borrow_mut();
        if a.is_empty() {
            Ok(json!({}))
        } else {
            a.remove(0)
        }
    }

    fn is_system(&self) -> Result<bool, String> {
        Ok(self.system)
    }

    fn system_account(&self) -> Result<String, String> {
        Ok(SYSTEM_ACCOUNT.into())
    }

    fn now(&self) -> chrono::DateTime<Utc> {
        // a clock that moves on by `tick_ms` at every reading (0: stands still)
        let t = self.clock_ms.get();
        self.clock_ms.set(t + self.tick_ms);
        Utc.with_ymd_and_hms(2026, 11, 29, 18, 0, 0).unwrap() + chrono::Duration::milliseconds(t)
    }

    fn put_upload(
        &self,
        data: &[u8],
        _media_type: &str,
        _filename: &str,
    ) -> Result<String, String> {
        let store = self
            .uploads
            .as_ref()
            .ok_or_else(|| error("mail.upload", "no uploads", json!({})))?;
        let h = format!("put-{}", store.borrow().len() + 1);
        store.borrow_mut().push((h.clone(), data.to_vec()));
        Ok(h)
    }

    fn put_upload_as_system(
        &self,
        data: &[u8],
        _media_type: &str,
        _filename: &str,
    ) -> Result<String, String> {
        let store = self
            .uploads
            .as_ref()
            .ok_or_else(|| error("mail.upload", "no uploads", json!({})))?;
        let h = format!("sys-{}", store.borrow().len() + 1);
        store.borrow_mut().push((h.clone(), data.to_vec()));
        Ok(h)
    }
}

/// An order that assigns an upload of another owner (handles starting with `foreign`) fails as the
/// kernel fails it.
fn uploads_owned(ops: &Value, foreign: &str) -> Result<(), String> {
    let list = ops
        .get("ops")
        .unwrap_or(ops)
        .as_array()
        .cloned()
        .unwrap_or_default();
    match list
        .iter()
        .filter_map(|o| o.get("upload").and_then(Value::as_str))
        .find(|u| u.starts_with(foreign))
    {
        Some(u) => Err(error(
            "upload.not_found",
            "no such upload",
            json!({ "id": u }),
        )),
        None => Ok(()),
    }
}

impl Fake {
    fn with_uploads(files: &[(&str, &[u8])]) -> Self {
        let mut f = Fake::new();
        f.uploads = Some(RefCell::new(
            files
                .iter()
                .map(|(h, d)| (h.to_string(), d.to_vec()))
                .collect(),
        ));
        f
    }
}

fn b64(s: &str) -> String {
    B64.encode(s.as_bytes())
}

fn import_eml(host: &Fake, eml: &str) -> Result<Value, String> {
    import(host, &json!({ "mailbox": "mb1", "base64": b64(eml) }))
}

fn err_id(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["error_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn create<'a>(ops: &'a [Value], r: &str) -> &'a Value {
    ops.iter()
        .find(|o| o["op"] == "create" && o["ref"] == r)
        .unwrap_or_else(|| panic!("no create {r} in {ops:#?}"))
}

fn text_of(ops: &[Value], r: &str, t: &str) -> Option<String> {
    ops.iter()
        .find(|o| o["op"] == "text" && o["id"] == r && o["textType"] == t)
        .map(|o| o["content"].as_str().unwrap().to_string())
}

const PLAIN: &str = "From: Anna Beispiel <anna@example.org>\r\nTo: Bob <bob@example.com>, carol@example.com\r\nCc: dave@example.com\r\nBcc: bob@example.com\r\nReply-To: office@example.org\r\nSubject: =?UTF-8?B?R3LDvMOfZQ==?=\r\nDate: Thu, 26 Nov 2026 10:00:00 +0100\r\nMessage-ID: <m-1@example.org>\r\nIn-Reply-To: <m-0@example.org>\r\nReferences: <m-a@example.org> <m-0@example.org>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHallo Bob,\r\nwie geht es?\r\n";

// ---------------------------------------------------------------- header data

#[test]
fn header_data_raw_and_complete() {
    let host = Fake::new();
    let out = import_eml(&host, PLAIN).unwrap();
    assert_eq!(out["mail"], "id-m");
    let ops = host.ops();
    let m = &create(&ops, "m")["types"][MAIL];
    assert_eq!(m["title"], "Grüße");
    assert_eq!(m["subject"], "Grüße");
    assert_eq!(m["from"], "anna@example.org");
    assert_eq!(m["sender"], "Anna Beispiel");
    assert_eq!(m["to"], json!(["bob@example.com", "carol@example.com"]));
    assert_eq!(m["cc"], json!(["dave@example.com"]));
    assert_eq!(m["bcc"], json!(["bob@example.com"]));
    assert_eq!(m["replyTo"], json!(["office@example.org"]));
    assert_eq!(
        m["recipients"],
        json!(["bob@example.com", "carol@example.com", "dave@example.com"])
    );
    assert_eq!(m["sentAt"], "2026-11-26T09:00:00Z");
    assert_eq!(m["receivedAt"], "2026-11-26T09:00:00Z");
    assert_eq!(m["documentDate"], "2026-11-26");
    assert_eq!(m["messageId"], "m-1@example.org");
    assert_eq!(m["inReplyTo"], "m-0@example.org");
    assert_eq!(
        m["references"],
        json!(["m-a@example.org", "m-0@example.org"])
    );
    assert_eq!(m["contentType"], "text/plain");
    assert!(m["contentHash"].as_str().unwrap().starts_with("mailv2:"));
    assert!(m.get("dateAsWritten").is_none());
    // mailbox link and content
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_MAILBOX
        && o["from"] == "m"
        && o["to"] == "mb1"));
    let content = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "m")
        .unwrap();
    assert_eq!(content["mediaType"], "message/rfc822");
    assert_eq!(
        B64.decode(content["base64"].as_str().unwrap()).unwrap(),
        PLAIN.as_bytes()
    );
    // the room of the mailbox
    assert_eq!(create(&ops, "m")["room"], "r1");
}

#[test]
fn unreadable_date_and_broken_addresses_do_not_fail() {
    let eml = "From: undisclosed-recipients:;\r\nTo: not an address, x@\r\nDate: sometime next week\r\nReceived: from a by b; Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: x\r\n\r\nbody\r\n";
    let host = Fake::new();
    import_eml(&host, eml).unwrap();
    let ops = host.ops();
    let m = &create(&ops, "m")["types"][MAIL];
    assert_eq!(m["dateAsWritten"], "sometime next week");
    assert!(m.get("sentAt").is_none());
    assert_eq!(m["receivedAt"], "2026-11-26T09:00:00Z");
    assert_eq!(m["documentDate"], "2026-11-26");
    assert!(m.get("from").is_none(), "{m}");
}

#[test]
fn received_at_from_the_importer_and_folder_flags() {
    let host = Fake::new();
    import(&host, &json!({ "mailbox": "mb1", "base64": b64(PLAIN), "receivedAt": "2026-11-27T08:00:00+01:00", "folder": "INBOX/Rechnungen", "flags": ["\\Seen", "x\r\ny"] })).unwrap();
    let ops = host.ops();
    let m = &create(&ops, "m")["types"][MAIL];
    assert_eq!(m["receivedAt"], "2026-11-27T07:00:00Z");
    assert_eq!(m["folder"], "INBOX/Rechnungen");
    assert_eq!(m["flags"], json!(["\\Seen", "x y"]));
}

#[test]
fn missing_subject_and_sender() {
    let host = Fake::new();
    import_eml(
        &host,
        "Date: Thu, 26 Nov 2026 09:00:00 +0000\r\n\r\nno header\r\n",
    )
    .unwrap();
    let ops = host.ops();
    let m = &create(&ops, "m")["types"][MAIL];
    assert_eq!(m["title"], "(no subject)");
    assert!(m.get("subject").is_none());
    assert!(m.get("sender").is_none());
}

#[test]
fn errors() {
    let host = Fake::new();
    assert_eq!(
        err_id(&import(&host, &json!({ "base64": b64(PLAIN) })).unwrap_err()),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(&import(&host, &json!({ "mailbox": "mb1" })).unwrap_err()),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(&import(&host, &json!({ "mailbox": "mb1", "base64": "%%%" })).unwrap_err()),
        "mail.bad_base64"
    );
    assert_eq!(
        err_id(&import(&host, &json!({ "mailbox": "nope", "base64": b64(PLAIN) })).unwrap_err()),
        "mail.not_a_mailbox"
    );
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "base64": b64(PLAIN), "receivedAt": "yesterday" })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    // a large original inline is refused: the hint sends it as an upload, which takes any size
    let big = "A".repeat(crate::import::MAX_ORIGINAL / 3 * 4 + 400);
    let e = import(&host, &json!({ "mailbox": "mb1", "base64": big })).unwrap_err();
    assert_eq!(err_id(&e), "mail.too_large");
    assert!(e.contains("upload the original"), "{e}");
    // every error names the next step
    let e: Value = serde_json::from_str(
        &import(&host, &json!({ "mailbox": "mb1", "base64": "%%%" })).unwrap_err(),
    )
    .unwrap();
    assert!(e["params"]["hint"].is_string());
    assert!(host.orders.borrow().is_empty());
}

#[test]
fn mailbox_and_room_together_are_refused() {
    let host = Fake::new();
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "room": "r9", "base64": b64(PLAIN) })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
}

#[test]
fn import_into_a_room_without_mailbox() {
    let host = Fake::new();
    import(&host, &json!({ "room": "r9", "base64": b64(PLAIN) })).unwrap();
    let ops = host.ops();
    assert_eq!(create(&ops, "m")["room"], "r9");
    assert!(!ops.iter().any(|o| o["reference"] == LINK_MAILBOX));
}

// ---------------------------------------------------------------- texts

fn alt(html: &str, extra_parts: &str) -> String {
    format!(
        "From: a@example.org\r\nTo: b@example.com\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"R\"\r\n\r\n--R\r\nContent-Type: multipart/alternative; boundary=\"A\"\r\n\r\n--A\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nplain text\r\n--A\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{html}\r\n--A--\r\n{extra_parts}--R--\r\n"
    )
}

const LOGO: &str = "--R\r\nContent-Type: image/png; name=\"logo.png\"\r\nContent-ID: <Logo-1@Example.org>\r\nContent-Disposition: inline; filename=\"logo.png\"\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n";

#[test]
fn only_plain_text() {
    let host = Fake::new();
    import_eml(&host, PLAIN).unwrap();
    let ops = host.ops();
    assert_eq!(
        text_of(&ops, "m", TEXT_TXT).unwrap(),
        "Hallo Bob,\r\nwie geht es?\r\n"
    );
    assert_eq!(text_of(&ops, "m", TEXT_MD), text_of(&ops, "m", TEXT_TXT));
    assert!(text_of(&ops, "m", TEXT_HTML).is_none());
    // `dms` cuts the searchable text from `md` itself
    assert!(text_of(&ops, "m", "dms:mdplain").is_none());
}

#[test]
fn only_html() {
    let eml = "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hello <b>World</b></p><ul><li>one</li></ul>\r\n";
    let host = Fake::new();
    import_eml(&host, eml).unwrap();
    let ops = host.ops();
    assert!(text_of(&ops, "m", TEXT_TXT).is_none());
    assert!(
        text_of(&ops, "m", TEXT_HTML)
            .unwrap()
            .contains("<b>World</b>")
    );
    let md = text_of(&ops, "m", TEXT_MD).unwrap();
    assert!(md.contains("**World**") && md.contains("one"), "{md}");
}

#[test]
fn html_and_plain_with_cid_image() {
    let host = Fake::new();
    let out = import_eml(
        &host,
        &alt(
            "<p>Hi <img src=\"cid:logo-1@example.org\" alt=\"Our [logo]\"></p>",
            LOGO,
        ),
    )
    .unwrap();
    let ops = host.ops();
    assert_eq!(text_of(&ops, "m", TEXT_TXT).unwrap().trim(), "plain text");
    let md = text_of(&ops, "m", TEXT_MD).unwrap();
    assert!(
        md.contains("![Our logo](<attachments/logo.png/logo.png>)"),
        "{md}"
    );
    let a = &create(&ops, "m_a1")["types"][ATTACHMENT];
    assert_eq!(a["title"], "logo.png");
    assert_eq!(a["contentId"], "logo-1@example.org");
    assert_eq!(a["inline"], true);
    assert!(a["contentHash"].as_str().unwrap().starts_with("sha256:"));
    assert_eq!(a["documentDate"], "2026-11-26");
    assert_eq!(out["attachments"], json!(["id-m_a1"]));
    assert_eq!(out["warnings"], json!([]));
}

#[test]
fn unresolved_cid_and_data_images() {
    let host = Fake::new();
    let out = import_eml(&host, &alt("<p>A<img src=\"cid:missing\" alt=\"gone\"><img src=\"data:image/png;base64,AAAA\" alt=\"inline data\"></p>", "")).unwrap();
    let ops = host.ops();
    let md = text_of(&ops, "m", TEXT_MD).unwrap();
    assert!(!md.contains("data:") && !md.contains("cid:"), "{md}");
    assert!(md.contains("gone") && md.contains("inline data"), "{md}");
    assert_eq!(out["warnings"][0]["error_id"], "mail.cid_unresolved");
}

#[test]
fn no_text_is_written_for_search() {
    let eml = "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nbell\u{7} and escape\u{1b} stay out\r\n";
    let host = Fake::new();
    import_eml(&host, eml).unwrap();
    let ops = host.ops();
    assert!(text_of(&ops, "m", TEXT_MD).unwrap().contains("stay out"));
    assert!(
        !ops.iter().any(|o| o["textType"] == "dms:mdplain"),
        "the searchable text is cut by dms"
    );
}

// ---------------------------------------------------------------- hash

#[test]
fn hash_matches_the_reference_formula() {
    let to = vec!["b@x.org".to_string(), "A@y.org".to_string()];
    let base = KeyInput {
        message_id: Some("<Abc@Example.org>"),
        subject: Some(" Hello   World "),
        from: Some("Anna@Example.org"),
        to: &to,
        date: Some(Utc.with_ymd_and_hms(2026, 11, 26, 9, 0, 0).unwrap()),
        text: Some("Line one\r\nLine two\n"),
        html: Some("<p>Hi <b>there</b></p>"),
        parts: vec![],
    };
    // values computed with the reference implementation
    assert_eq!(
        mail_key(&base),
        "5e17187669c13ef1d7c5c3483e02028d2e9f29ab00f28147c1e585d4ff787fd6"
    );
    let with_part = KeyInput {
        parts: vec![PartKey {
            name: "a.pdf",
            media_type: "application/pdf",
            size: 3,
            sha256_hex: "abc".into(),
        }],
        ..base
    };
    assert_eq!(
        mail_key(&with_part),
        "d21395e1e1002f0fea58a3bd5deb3811a2ba922258df638fc4921e0a43eaf261"
    );
    // the message id without brackets gives the same key
    let bare = KeyInput {
        message_id: Some("Abc@Example.org"),
        parts: vec![],
        ..with_part
    };
    assert_eq!(
        mail_key(&bare),
        "5e17187669c13ef1d7c5c3483e02028d2e9f29ab00f28147c1e585d4ff787fd6"
    );
}

fn key_of(eml: &str) -> String {
    parse(eml.as_bytes(), None).unwrap().mail.key.unwrap()
}

#[test]
fn hash_ignores_received_lines_and_to_order() {
    let a = "Received: from x by y; Thu, 26 Nov 2026 09:00:05 +0000\r\nFrom: a@example.org\r\nTo: b@x.org, c@x.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nMessage-ID: <1@x>\r\nSubject: s\r\n\r\nbody\r\n";
    let b = "Received: from other by z; Thu, 26 Nov 2026 09:01:00 +0000\r\nReceived: from x by y; Thu, 26 Nov 2026 09:00:05 +0000\r\nFrom: a@example.org\r\nTo: c@x.org, b@x.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nMessage-ID: <1@x>\r\nSubject: s\r\n\r\nbody\r\n";
    assert_eq!(key_of(a), key_of(b));
    let c = a.replace("body", "other body");
    assert_ne!(key_of(a), key_of(&c));
}

#[test]
fn the_time_of_receipt_is_the_topmost_received_field() {
    // the topmost field is the last hop, at the receiving server; older hops lie below it
    let eml = "Received: from relay by mx; Thu, 26 Nov 2026 09:01:00 +0000\r\nReceived: from origin by relay; Thu, 26 Nov 2026 08:59:00 +0000\r\nFrom: a@example.org\r\nTo: b@example.org\r\nDate: Thu, 26 Nov 2026 08:58:00 +0000\r\nSubject: s\r\n\r\nbody\r\n";
    let p = parse(eml.as_bytes(), None).unwrap();
    assert_eq!(
        p.mail.received_at,
        Utc.with_ymd_and_hms(2026, 11, 26, 9, 1, 0).unwrap()
    );
    // a topmost field without a date gives way to the next one
    let eml = eml.replacen("; Thu, 26 Nov 2026 09:01:00 +0000", "", 1);
    let p = parse(eml.as_bytes(), None).unwrap();
    assert_eq!(
        p.mail.received_at,
        Utc.with_ymd_and_hms(2026, 11, 26, 8, 59, 0).unwrap()
    );
}

#[test]
fn inline_parts_and_nested_mails_change_the_hash() {
    let without = alt("<p>Hi</p>", "");
    let with_logo = alt("<p>Hi</p>", LOGO);
    assert_ne!(key_of(&without), key_of(&with_logo));
    let nested = alt(
        "<p>Hi</p>",
        &format!("--R\r\nContent-Type: message/rfc822\r\n\r\n{}\r\n", NESTED),
    );
    assert_ne!(key_of(&without), key_of(&nested));
}

// ---------------------------------------------------------------- duplicates

fn doc(id: &str, room: &str, key: &str, created: &str, duplicate_of: Option<&str>) -> Doc {
    Doc {
        id: id.into(),
        room: room.into(),
        key: key.into(),
        created: created.into(),
        duplicate_of: duplicate_of.map(String::from),
    }
}

#[test]
fn duplicate_in_the_same_room_is_refused() {
    let mut host = Fake::new();
    let key = key_of(PLAIN);
    host.docs
        .push(doc("d1", "r1", &key, "2026-11-01T00:00:00Z", None));
    let e: Value = serde_json::from_str(&import_eml(&host, PLAIN).unwrap_err()).unwrap();
    assert_eq!(e["error_id"], "mail.duplicate");
    assert_eq!(e["params"]["existing"], "d1");
    assert!(host.orders.borrow().is_empty(), "nothing written");
    // searched as the carrier on the mail type, by where
    let q = host.queries.borrow();
    assert_eq!(q[0].0, format!("system:{MAIL}"));
    assert!(
        q[0].1["where"]
            .as_str()
            .unwrap()
            .starts_with("contentHash = 'mailv2:")
    );
}

#[test]
fn duplicate_in_another_room_points_to_the_original() {
    let mut host = Fake::new();
    let key = key_of(PLAIN);
    host.docs
        .push(doc("d2", "r2", &key, "2026-11-02T00:00:00Z", Some("d1")));
    host.docs
        .push(doc("d1", "r3", &key, "2026-11-01T00:00:00Z", None));
    let out = import_eml(&host, PLAIN).unwrap();
    assert_eq!(out["duplicateOf"], "d1");
    assert!(host.ops().iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_DUPLICATE
        && o["from"] == "m"
        && o["to"] == "d1"));
}

#[test]
fn star_falls_back_when_the_original_is_unreadable() {
    let mut host = Fake::new();
    let key = key_of(PLAIN);
    host.docs
        .push(doc("d2", "r2", &key, "2026-11-02T00:00:00Z", Some("d1")));
    host.docs
        .push(doc("d3", "r3", &key, "2026-11-03T00:00:00Z", Some("d1")));
    host.docs
        .push(doc("d1", "r4", &key, "2026-11-01T00:00:00Z", None));
    // originals are looked for among the mails the caller reads
    host.hidden.push("d1".into());
    let out = import_eml(&host, PLAIN).unwrap();
    assert_eq!(out["duplicateOf"], "d2", "oldest readable hit");
}

#[test]
fn original_is_the_oldest_by_time_not_by_text() {
    let mut host = Fake::new();
    let key = key_of(PLAIN);
    // as text "…00Z" sorts after "…00.500Z", as time it is older
    host.docs
        .push(doc("d2", "r2", &key, "2026-11-01T10:00:00.500Z", None));
    host.docs
        .push(doc("d1", "r3", &key, "2026-11-01T10:00:00Z", None));
    let out = import_eml(&host, PLAIN).unwrap();
    assert_eq!(out["duplicateOf"], "d1");
}

#[test]
fn duplicate_search_pages_through_many_hits() {
    let mut host = Fake::new();
    let key = key_of(PLAIN);
    for i in 0..150 {
        host.docs.push(doc(
            &format!("d{i:03}"),
            &format!("x{i}"),
            &key,
            &format!("2026-11-01T00:{:02}:{:02}Z", i / 60, i % 60),
            None,
        ));
    }
    host.docs
        .push(doc("d999", "r1", &key, "2026-11-05T00:00:00Z", None));
    let e: Value = serde_json::from_str(&import_eml(&host, PLAIN).unwrap_err()).unwrap();
    assert_eq!(e["params"]["existing"], "d999", "found on the second page");
    assert!(host.queries.borrow().len() >= 2);
}

const NESTED: &str = "From: x@example.org\r\nTo: y@example.org\r\nDate: Wed, 25 Nov 2026 08:00:00 +0000\r\nMessage-ID: <inner@example.org>\r\nSubject: inner\r\nContent-Type: multipart/mixed; boundary=\"N\"\r\n\r\n--N\r\nContent-Type: text/plain\r\n\r\ninner body\r\n--N\r\nContent-Type: application/pdf; name=\"inner.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERg==\r\n--N--\r\n";

#[test]
fn nested_mail_has_no_key_and_is_no_duplicate() {
    let mut host = Fake::new();
    // a direct mail with the key of the nested message exists in the same room: the nested mail must
    // not be found by it, and a nested mail must not make the later direct import a duplicate
    let inner_key = key_of(NESTED);
    let carrier = alt(
        "<p>fwd</p>",
        &format!("--R\r\nContent-Type: message/rfc822; name=\"fwd.eml\"\r\n\r\n{NESTED}\r\n"),
    );
    host.docs
        .push(doc("d1", "r1", &inner_key, "2026-11-01T00:00:00Z", None));
    let out = import_eml(&host, &carrier).unwrap();
    let ops = host.ops();
    let e = &create(&ops, "m_e1")["types"][MAIL];
    assert!(e.get("contentHash").is_none(), "{e}");
    assert_eq!(e["subject"], "inner");
    assert_eq!(
        e["receivedAt"],
        create(&ops, "m")["types"][MAIL]["receivedAt"]
    );
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_CARRIER
        && o["from"] == "m_e1"
        && o["to"] == "m"));
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_MAILBOX
        && o["from"] == "m_e1"
        && o["to"] == "mb1"));
    assert_eq!(
        text_of(&ops, "m_e1", TEXT_TXT).unwrap().trim(),
        "inner body"
    );
    assert_eq!(
        create(&ops, "m_e1_a1")["types"][ATTACHMENT]["title"],
        "inner.pdf"
    );
    assert_eq!(out["embedded"], json!(["id-m_e1"]));
    // the nested mail's content is the nested message
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "m_e1")
        .unwrap();
    let bytes = B64.decode(c["base64"].as_str().unwrap()).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("Subject: inner"));
}

#[test]
fn deeper_than_three_levels_stays_an_attachment() {
    let mut m = NESTED.to_string();
    for i in 0..4 {
        m = format!(
            "From: l{i}@example.org\r\nDate: Wed, 25 Nov 2026 08:00:00 +0000\r\nSubject: level {i}\r\nContent-Type: multipart/mixed; boundary=\"B{i}\"\r\n\r\n--B{i}\r\nContent-Type: text/plain\r\n\r\nt\r\n--B{i}\r\nContent-Type: message/rfc822\r\n\r\n{m}\r\n--B{i}--\r\n"
        );
    }
    let host = Fake::new();
    let out = import_eml(&host, &m).unwrap();
    let ops = host.ops();
    assert!(
        ops.iter()
            .any(|o| o["op"] == "create" && o["ref"] == "m_e1_e1_e1")
    );
    assert!(
        !ops.iter()
            .any(|o| o["op"] == "create" && o["ref"] == "m_e1_e1_e1_e1")
    );
    let deep = create(&ops, "m_e1_e1_e1_a1");
    assert!(
        deep["types"][ATTACHMENT]["title"]
            .as_str()
            .unwrap()
            .ends_with(".eml")
    );
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["error_id"] == "mail.depth_exceeded")
    );
}

// ---------------------------------------------------------------- attachments

fn with_files(names: &[&str]) -> String {
    let mut parts = String::new();
    for n in names {
        parts.push_str(&format!("--M\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"{n}\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERg==\r\n"));
    }
    format!(
        "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nsee attached\r\n{parts}--M--\r\n"
    )
}

fn titles(host: &Fake) -> Vec<String> {
    host.ops()
        .iter()
        .filter(|o| o["op"] == "create" && o["types"].get(ATTACHMENT).is_some())
        .map(|o| {
            o["types"][ATTACHMENT]["title"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[test]
fn duplicate_names_get_a_counter() {
    let host = Fake::new();
    import_eml(
        &host,
        &with_files(&["Rechnung.pdf", "rechnung.pdf", "Rechnung.pdf"]),
    )
    .unwrap();
    assert_eq!(
        titles(&host),
        vec!["Rechnung.pdf", "rechnung_2.pdf", "Rechnung_3.pdf"]
    );
    let ops = host.ops();
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "m_a2")
        .unwrap();
    assert_eq!(c["filename"], "rechnung_2.pdf");
}

#[test]
fn file_names_are_cleaned() {
    let long = format!("{}.pdf", "x".repeat(300));
    let host = Fake::new();
    import_eml(
        &host,
        &with_files(&[
            "../../etc/passwd",
            "a/b.png",
            "a) [evil](https://x) (b.png",
            "..",
            "",
            &long,
            "C:\\\\temp\\\\r.pdf",
        ]),
    )
    .unwrap();
    let t = titles(&host);
    assert_eq!(t[0], "passwd");
    assert_eq!(t[1], "b.png");
    assert_eq!(t[2], "x) (b.png", "only the part after the last slash");
    assert_eq!(t[3], "attachment-4.pdf");
    assert_eq!(t[4], "attachment-5.pdf");
    assert!(t[5].len() <= 200 && t[5].ends_with(".pdf"), "{}", t[5]);
    assert_eq!(t[6], "r.pdf");
    for name in &t {
        assert!(
            !name.contains('/') && !name.contains('\\') && !name.starts_with('.'),
            "{name}"
        );
    }
}

#[test]
fn a_hostile_file_name_cannot_inject_markdown() {
    let name = "a) [evil](https://x.org) (b.png";
    let html = "<p><img src=\"cid:p1\" alt=\"pic\"></p>";
    let part = format!(
        "--R\r\nContent-Type: image/png\r\nContent-ID: <p1>\r\nContent-Disposition: inline; filename=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n"
    );
    let host = Fake::new();
    import_eml(&host, &alt(html, &part)).unwrap();
    let md = text_of(&host.ops(), "m", TEXT_MD).unwrap();
    // the file name is percent-encoded inside <...>: no unencoded brackets or spaces in the target
    let target = md.split("](<").nth(1).unwrap().split(">)").next().unwrap();
    assert!(
        !target.contains(' ') && !target.contains('(') && !target.contains('['),
        "{md}"
    );
    assert!(target.starts_with("attachments/"), "{md}");
}

// ---------------------------------------------------------------- hardening

#[test]
fn nul_bytes_are_removed_everywhere() {
    let eml = "From: \"A\u{0}nna\" <anna@example.org>\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: a\u{0}b\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nte\u{0}xt\r\n--M\r\nContent-Type: text/html\r\n\r\n<p>h\u{0}tml</p>\r\n--M\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"n\u{0}ame.pdf\"\r\n\r\nx\r\n--M--\r\n";
    let host = Fake::new();
    import_eml(&host, eml).unwrap();
    for op in host.ops() {
        if op["op"] == "content" {
            continue; // the original keeps its bytes
        }
        assert!(!op.to_string().contains("\\u0000"), "{op}");
    }
}

#[test]
fn line_breaks_in_headers_are_removed_and_cannot_reach_the_reply() {
    // a header value with an encoded line break and a forged Bcc
    let eml = "From: a@example.org\r\nReply-To: =?UTF-8?B?b2ZmaWNlQGV4YW1wbGUub3JnDQpCY2M6IGV2aWxAeC5vcmc=?= <office@example.org>\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: =?UTF-8?B?aGkNCkJjYzogZXZpbEB4Lm9yZw==?=\r\n\r\nbody\r\n";
    let host = Fake::new();
    import_eml(&host, eml).unwrap();
    let ops = host.ops();
    let m = create(&ops, "m")["types"][MAIL].clone();
    assert!(!m["subject"].as_str().unwrap().contains('\n'));
    // reply on a view that still carries line breaks (changed through the API)
    let mut attrs = m.clone();
    attrs["subject"] = json!("hi\r\nBcc: evil@x.org");
    attrs["replyTo"] = json!(["office@example.org\r\nBcc: evil@x.org"]);
    attrs["messageId"] = json!("m1@x\r\nBcc: evil@x.org");
    let fake = Fake::new();
    fake.views.borrow_mut().push((
        "mail1".into(),
        json!({ "id": "mail1", "parts": [ { "type": MAIL, "attributes": attrs } ] }),
    ));
    let out = reply(&fake, &json!({ "id": "mail1" })).unwrap();
    let eml = String::from_utf8(B64.decode(out["eml"].as_str().unwrap()).unwrap()).unwrap();
    let header = eml.split("\r\n\r\n").next().unwrap();
    assert!(!header.lines().any(|l| l.starts_with("Bcc")), "{header}");
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["error_id"] == "mail.address_dropped")
    );
}

#[test]
fn dangerous_html_is_dropped() {
    let html = "<html><head><title>T</title><style>p{color:red}</style><script>alert(1)</script></head><body><p>Text</p><iframe src=\"https://x\"></iframe><a href=\"javascript:alert(1)\">click</a> <a href=\"https://ok.example/a b\">ok</a><img src=\"javascript:x\" alt=\"js\"><form><input value=\"pw\"></form></body></html>";
    let host = Fake::new();
    import_eml(&host, &alt(html, "")).unwrap();
    let md = text_of(&host.ops(), "m", TEXT_MD).unwrap();
    for bad in [
        "alert",
        "color:red",
        "javascript",
        "iframe",
        "<script",
        "pw",
    ] {
        assert!(!md.contains(bad), "{bad} in {md}");
    }
    assert!(
        md.contains("Text")
            && md.contains("click")
            && md.contains("[ok](<https://ok.example/a%20b>)"),
        "{md}"
    );
}

#[test]
fn large_or_deep_html_is_not_converted() {
    let deep = format!("{}x{}", "<div>".repeat(300), "</div>".repeat(300));
    let host = Fake::new();
    import_eml(&host, &alt(&deep, "")).unwrap();
    let ops = host.ops();
    assert_eq!(
        text_of(&ops, "m", TEXT_MD).unwrap().trim(),
        "plain text",
        "falls back to the plain text"
    );

    // HTML only: no md, a warning
    let eml = format!(
        "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nContent-Type: text/html\r\n\r\n{deep}\r\n"
    );
    let host = Fake::new();
    let out = import_eml(&host, &eml).unwrap();
    assert!(text_of(&host.ops(), "m", TEXT_MD).is_none());
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["error_id"] == "mail.html_not_rendered")
    );

    let big = format!("<p>{}</p>", "y".repeat(crate::html::MAX_HTML + 10));
    assert_eq!(
        crate::html::to_markdown(&big, &Default::default()).err(),
        Some(crate::html::Skip::TooLarge)
    );
    // just below the depth limit converts without trouble
    let ok = format!(
        "{}x{}",
        "<div>".repeat(crate::html::MAX_DEPTH),
        "</div>".repeat(crate::html::MAX_DEPTH)
    );
    assert!(crate::html::to_markdown(&ok, &Default::default()).is_ok());
}

#[test]
fn depth_check_cannot_be_bypassed() {
    use crate::html::{MAX_DEPTH, depth};
    // <div/> opens an element in HTML
    assert!(depth(&"<div/>".repeat(300)) > MAX_DEPTH);
    // quoted attribute values hide nothing
    assert!(depth(&"<div title=\"</div></div>\">".repeat(300)) > MAX_DEPTH);
    assert!(depth(&"<div title='</div>'>".repeat(300)) > MAX_DEPTH);
    // stray end tags of elements that are not open are ignored
    assert!(depth(&"<div></span>".repeat(300)) > MAX_DEPTH);
    // a quote in an attribute name does not start a quoted value
    assert!(depth(&"<div a\"b>".repeat(300)) > MAX_DEPTH);
    // raw text of script and style is skipped
    assert_eq!(depth("<script><div><div><div></script><div></div>"), 1);
    // the bypasses fall back to the plain text, without converting
    let host = Fake::new();
    import_eml(&host, &alt(&"<div/>".repeat(2000), "")).unwrap();
    assert_eq!(
        text_of(&host.ops(), "m", TEXT_MD).unwrap().trim(),
        "plain text"
    );
}

#[test]
fn link_text_cannot_inject_a_link() {
    let html = "<p><a href=\"https://example.org\">click](javascript:alert(1))[x</a> and <a href=\"https://example.org/b\">b\\</a>) <a href=\"https://e.org\"><img src=\"cid:p1\" alt=\"logo\"> home</a></p>";
    let part = "--R\r\nContent-Type: image/png\r\nContent-ID: <p1>\r\nContent-Disposition: inline; filename=\"logo.png\"\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n";
    let host = Fake::new();
    import_eml(&host, &alt(html, part)).unwrap();
    let md = text_of(&host.ops(), "m", TEXT_MD).unwrap();
    assert!(!md.contains("](javascript"), "{md}");
    assert!(
        !md.contains("\u{E000}") && !md.contains("\u{E001}"),
        "{md:?}"
    );
    // every link target is one of ours
    for part in md.split("](").skip(1) {
        assert!(
            part.starts_with("<https://") || part.starts_with("<attachments/"),
            "{part} in {md}"
        );
    }
    // a linked image keeps its image
    assert!(
        md.contains("![logo](<attachments/logo.png/logo.png>)"),
        "{md}"
    );
}

#[test]
fn depth_estimate_ignores_void_and_optional_end_tags() {
    assert_eq!(
        crate::html::depth("<div><p>a<p>b<br><img src=x><li>c</div>"),
        1
    );
    assert_eq!(
        crate::html::depth("<div><div><span/></div></div><!-- <div><div><div> -->"),
        3,
        "<span/> opens a span in HTML"
    );
}

#[test]
fn too_many_parts_and_nested_mails() {
    let names: Vec<String> = (0..=MAX_OBJECTS).map(|i| format!("f{i}.pdf")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let host = Fake::new();
    assert_eq!(
        err_id(&import_eml(&host, &with_files(&refs)).unwrap_err()),
        "mail.too_many_parts"
    );
    let refs_ok: Vec<&str> = refs[..MAX_OBJECTS].to_vec();
    import_eml(&host, &with_files(&refs_ok)).unwrap();
    // beyond the parser's part limit: refused, not cut silently
    let names: Vec<String> = (0..500).map(|i| format!("g{i}.pdf")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let host = Fake::new();
    assert_eq!(
        err_id(&import_eml(&host, &with_files(&refs)).unwrap_err()),
        "mail.too_many_parts"
    );

    let mut parts = String::new();
    for _ in 0..=MAX_EMBEDDED {
        parts.push_str(&format!(
            "--R\r\nContent-Type: message/rfc822\r\n\r\n{PLAIN}\r\n"
        ));
    }
    let host = Fake::new();
    assert_eq!(
        err_id(&import_eml(&host, &alt("<p>x</p>", &parts)).unwrap_err()),
        "mail.too_many_parts"
    );
    assert!(host.orders.borrow().is_empty());
}

#[test]
fn reading_with_limits_of_its_own_reads_what_the_module_refuses() {
    // the module's limits: refused; higher limits (a reader outside the module): read
    let names: Vec<String> = (0..500).map(|i| format!("g{i}.pdf")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let eml = with_files(&refs);
    let none = std::collections::HashMap::new();
    assert_eq!(
        err_id(&parse::parse_with(eml.as_bytes(), None, &none).unwrap_err()),
        "mail.too_many_parts"
    );
    let high = parse::Limits {
        objects: 10_000,
        embedded: 1_000,
        ..parse::Limits::MODULE
    };
    let read = parse::parse_limited(eml.as_bytes(), None, &none, high).unwrap();
    assert_eq!(read.mail.attachments.len(), 500);
    // within the module's limits both read the same, key included
    let refs_ok: Vec<&str> = refs[..MAX_OBJECTS].to_vec();
    let eml = with_files(&refs_ok);
    let module = parse::parse_with(eml.as_bytes(), None, &none).unwrap();
    let own = parse::parse_limited(eml.as_bytes(), None, &none, high).unwrap();
    assert_eq!(module.mail.key, own.mail.key);
    assert!(module.mail.key.is_some());
    assert_eq!(module.mail.attachments.len(), own.mail.attachments.len());
    assert_eq!(
        parse::parse_limited(eml.as_bytes(), None, &none, parse::Limits::MODULE)
            .unwrap()
            .mail
            .key,
        module.mail.key
    );
}

// ---------------------------------------------------------------- reading in a stream

/// A multipart/mixed message with a plain body and the given parts (each starting with `--M`).
fn mixed(parts: &str) -> String {
    format!(
        "From: a@example.org\r\nTo: b@example.com\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nMessage-ID: <outer@example.org>\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nouter body\r\n{parts}--M--\r\n"
    )
}

/// A `message/rfc822` part holding `inner`, base64 encoded.
fn nested_base64(inner: &str, name: &str) -> String {
    let encoded = B64.encode(inner.as_bytes());
    let lines: Vec<&str> = encoded
        .as_bytes()
        .chunks(76)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    format!(
        "--M\r\nContent-Type: message/rfc822; name=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        lines.join("\r\n")
    )
}

const QP_PART: &str = "--M\r\nContent-Type: text/csv; name=\"t.csv\"\r\nContent-Disposition: attachment; filename=\"t.csv\"\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\na=3Db;c=\r\nd=C3=A4\r\n";

const PDF_PART: &str = "--M\r\nContent-Type: application/pdf; name=\"inner.pdf\"\r\nContent-Disposition: attachment; filename=\"inner.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQ=\r\n";

fn path_numbers(p: &str) -> Vec<u64> {
    p.split('.').map(|s| s.parse().unwrap()).collect()
}

type Seen = Vec<(parse::Entry, Vec<u8>)>;

/// Reads `eml` in a stream with the module's limits, keeping what the callback got.
fn stream(eml: &str, options: parse::StreamOptions) -> (parse::Streamed, Seen) {
    let mut seen: Seen = Vec::new();
    let read = parse::read_streaming(
        eml.as_bytes(),
        None,
        parse::Limits::MODULE,
        options,
        |e, b| {
            seen.push((e.clone(), b.to_vec()));
            Ok(())
        },
    )
    .unwrap();
    (read, seen)
}

/// The streamed mail `s` describes the parsed mail `m`, and the callback got each entry's bytes.
fn same_mail(s: &parse::StreamedMail, m: &parse::Mail, seen: &Seen) -> usize {
    assert_eq!(s.header, m.header);
    assert_eq!(s.received_at, m.received_at);
    assert_eq!(s.txt, m.txt);
    assert_eq!(s.html, m.html);
    assert_eq!(s.md, m.md);
    assert_eq!(s.key, m.key);
    assert_eq!(s.attachments.len(), m.attachments.len());
    assert_eq!(s.embedded.len(), m.embedded.len());
    let bytes_of = |e: &parse::Entry| -> Vec<u8> {
        let got: Vec<&Vec<u8>> = seen
            .iter()
            .filter(|(x, _)| x == e)
            .map(|(_, b)| b)
            .collect();
        assert_eq!(got.len(), 1, "{e:?}");
        got[0].clone()
    };
    for (e, a) in s.attachments.iter().zip(&m.attachments) {
        assert_eq!(e.kind, parse::EntryKind::Part);
        assert_eq!(e.path, a.path);
        assert_eq!(e.name, a.name);
        assert_eq!(e.media_type, a.media_type);
        assert_eq!(e.inline, a.inline);
        assert_eq!(e.content_id, a.content_id);
        assert_eq!(e.size, hash::len(&a.data));
        assert_eq!(e.sha256, hash::sha256_hex(&a.data));
        assert_eq!(bytes_of(e), a.data);
    }
    let mut count = s.attachments.len();
    for (e, n) in s.embedded.iter().zip(&m.embedded) {
        assert_eq!(e.entry.kind, parse::EntryKind::Mail);
        assert_eq!(e.entry.name, n.name);
        assert_eq!(e.entry.media_type, "message/rfc822");
        assert!(!e.entry.inline);
        assert_eq!(e.entry.content_id, None);
        assert_eq!(e.entry.size, hash::len(&n.mail.raw));
        assert_eq!(e.entry.sha256, hash::sha256_hex(&n.mail.raw));
        assert_eq!(bytes_of(&e.entry), n.mail.raw);
        count += 1 + same_mail(&e.mail, &n.mail, seen);
    }
    count
}

/// Streaming gives what `parse_with` gives; the callback got every entry once, in path order.
fn same_as_parse_with(eml: &str) -> (parse::Streamed, Seen) {
    let none = std::collections::HashMap::new();
    let parsed = parse::parse_with(eml.as_bytes(), None, &none).unwrap();
    let (read, seen) = stream(eml, parse::StreamOptions::default());
    assert!(read.mail.key.is_some());
    assert_eq!(read.warnings, parsed.warnings);
    let count = same_mail(&read.mail, &parsed.mail, &seen);
    assert_eq!(seen.len(), count);
    for w in seen.windows(2) {
        assert!(
            path_numbers(&w[0].0.path) < path_numbers(&w[1].0.path),
            "{} before {}",
            w[0].0.path,
            w[1].0.path
        );
    }
    (read, seen)
}

#[test]
fn streaming_reads_as_parse_with() {
    // duplicate names, base64
    let (read, _) = same_as_parse_with(&with_files(&[
        "a.pdf", "a.pdf", "A.PDF", "a_2.pdf", "b", "b", "",
    ]));
    let names: Vec<&str> = read
        .mail
        .attachments
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "a.pdf",
            "a_2.pdf",
            "A_3.PDF",
            "a_2_2.pdf",
            "b",
            "b_2",
            "attachment-7.pdf"
        ]
    );
    // inline image referenced by cid
    let (read, _) = same_as_parse_with(&alt("<p><img src=\"cid:logo-1@example.org\"></p>", LOGO));
    let logo = &read.mail.attachments[0];
    assert!(logo.inline);
    assert_eq!(logo.content_id.as_deref(), Some("logo-1@example.org"));
    assert_eq!(logo.transfer_encoding.as_deref(), Some("base64"));
    assert!(read.mail.md.is_some());
    // nested mail as written, and quoted-printable
    let (read, seen) = same_as_parse_with(&mixed(&format!(
        "--M\r\nContent-Type: message/rfc822; name=\"fwd.eml\"\r\n\r\n{NESTED}\r\n{QP_PART}{PDF_PART}"
    )));
    let paths: Vec<&str> = seen.iter().map(|(e, _)| e.path.as_str()).collect();
    assert_eq!(paths, ["2", "2.2", "3", "4"]);
    assert_eq!(read.mail.embedded[0].entry.name, "fwd.eml");
    assert_eq!(
        read.mail.embedded[0].mail.header.subject.as_deref(),
        Some("inner")
    );
    assert_eq!(read.mail.embedded[0].mail.attachments[0].name, "inner.pdf");
    assert_eq!(read.mail.attachments[0].name, "t.csv");
    assert_eq!(
        read.mail.attachments[0].transfer_encoding.as_deref(),
        Some("quoted-printable")
    );
    assert_eq!(seen[2].1, "a=b;cd\u{e4}".as_bytes());
    // nested mail in base64, beside a part of the same name, and a second nested mail
    let (read, seen) = same_as_parse_with(&mixed(&format!(
        "{}{PDF_PART}{}",
        nested_base64(NESTED, "inner.pdf"),
        nested_base64(PLAIN, "")
    )));
    assert_eq!(
        read.mail.embedded[0].entry.transfer_encoding.as_deref(),
        Some("base64")
    );
    assert_eq!(read.mail.embedded[0].entry.name, "inner_2.pdf");
    assert_eq!(read.mail.embedded[1].entry.name, "attachment-3.eml");
    assert_eq!(seen[0].0.path, "2");
    assert!(String::from_utf8_lossy(&seen[0].1).starts_with("From: x@example.org"));
    // deeper than the levels allow: the deepest nested mail stays a part
    let mut m = NESTED.to_string();
    for i in 0..4 {
        m = format!(
            "From: l{i}@example.org\r\nDate: Wed, 25 Nov 2026 08:00:00 +0000\r\nSubject: level {i}\r\nContent-Type: multipart/mixed; boundary=\"B{i}\"\r\n\r\n--B{i}\r\nContent-Type: text/plain\r\n\r\nt\r\n--B{i}\r\nContent-Type: message/rfc822\r\n\r\n{m}\r\n--B{i}--\r\n"
        );
    }
    let (read, seen) = same_as_parse_with(&m);
    let last = seen.last().unwrap();
    assert_eq!(last.0.kind, parse::EntryKind::Part);
    assert_eq!(last.0.media_type, "message/rfc822");
    assert!(read.warnings.iter().any(|w| w.id == "mail.depth_exceeded"));
}

#[test]
fn streaming_reads_beyond_the_module_limits() {
    let names: Vec<String> = (0..500).map(|i| format!("g{i}.pdf")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let eml = with_files(&refs);
    let refused = parse::read_streaming(
        eml.as_bytes(),
        None,
        parse::Limits::MODULE,
        parse::StreamOptions::default(),
        |_, _| Ok(()),
    )
    .unwrap_err();
    assert_eq!(err_id(&refused), "mail.too_many_parts");
    let high = parse::Limits {
        objects: 10_000,
        embedded: 1_000,
        ..parse::Limits::MODULE
    };
    let mut calls = 0;
    let read = parse::read_streaming(
        eml.as_bytes(),
        None,
        high,
        parse::StreamOptions::default(),
        |e, b| {
            calls += 1;
            assert_eq!(e.path, (calls + 1).to_string());
            assert_eq!(b, b"%PDF");
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(calls, 500);
    assert_eq!(read.mail.attachments.len(), 500);
    assert_eq!(read.mail.attachments[499].name, "g499.pdf");
    let none = std::collections::HashMap::new();
    let parsed = parse::parse_limited(eml.as_bytes(), None, &none, high).unwrap();
    assert_eq!(read.mail.key, parsed.mail.key);
}

#[test]
fn streaming_hands_each_entry_once_in_order_and_stops_on_an_error() {
    // in the tree the nested mail comes after the attachments; in the stream it comes by path
    let eml = mixed(&format!(
        "--M\r\nContent-Type: message/rfc822\r\n\r\n{NESTED}\r\n{PDF_PART}"
    ));
    let (_, seen) = stream(&eml, parse::StreamOptions::default());
    let order: Vec<(&str, parse::EntryKind)> = seen
        .iter()
        .map(|(e, _)| (e.path.as_str(), e.kind))
        .collect();
    assert_eq!(
        order,
        [
            ("2", parse::EntryKind::Mail),
            ("2.2", parse::EntryKind::Part),
            ("3", parse::EntryKind::Part)
        ]
    );
    assert!(String::from_utf8_lossy(&seen[0].1).contains("Subject: inner"));
    assert_eq!(seen[1].1, b"%PDF");
    assert_eq!(seen[2].1, b"%PDF-1.4");
    let mut calls = 0;
    let err = parse::read_streaming(
        eml.as_bytes(),
        None,
        parse::Limits::MODULE,
        parse::StreamOptions::default(),
        |_, _| {
            calls += 1;
            if calls == 2 {
                Err("disk full".to_string())
            } else {
                Ok(())
            }
        },
    )
    .unwrap_err();
    assert_eq!(err, "disk full");
    assert_eq!(calls, 2);
}

#[test]
fn streaming_without_markdown_leaves_out_only_md() {
    let eml = mixed(&format!(
        "--M\r\nContent-Type: message/rfc822\r\n\r\n{}\r\n",
        alt("<p>hi <img src=\"cid:logo-1@example.org\"></p>", LOGO)
    ));
    let with = stream(&eml, parse::StreamOptions::default());
    let without = stream(&eml, parse::StreamOptions { markdown: false });
    assert!(with.0.mail.md.is_some());
    assert!(with.0.mail.embedded[0].mail.md.is_some());
    assert_eq!(without.0.mail.md, None);
    assert_eq!(without.0.mail.embedded[0].mail.md, None);
    let mut expected = with.0.clone();
    expected.mail.md = None;
    expected.mail.embedded[0].mail.md = None;
    assert_eq!(without.0, expected);
    assert_eq!(without.1, with.1);
    // plain text stays
    assert_eq!(without.0.mail.txt.as_deref(), Some("outer body"));
}

/// `clean::unique` as it was before it kept a set: the reference for the set-based one.
fn unique_quadratic(names: &[String]) -> Vec<String> {
    use crate::clean::{MAX_FILENAME, cut_bytes, split_ext};
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let mut candidate = name.clone();
        let mut n = 1;
        while seen.contains(&candidate.to_lowercase()) {
            n += 1;
            let (stem, ext) = split_ext(name);
            let suffix = format!("_{n}");
            let ext_len = ext.map_or(0, |e| e.len() + 1);
            let stem = cut_bytes(stem, MAX_FILENAME.saturating_sub(ext_len + suffix.len()));
            candidate = match ext {
                Some(e) => format!("{stem}{suffix}.{e}"),
                None => format!("{stem}{suffix}"),
            };
        }
        seen.push(candidate.to_lowercase());
        out.push(candidate);
    }
    out
}

#[test]
fn unique_names_set_based_as_before() {
    let long = "x".repeat(196);
    let long_ext = format!("{}.pdf", "y".repeat(194));
    let pool: Vec<String> = [
        "a.pdf",
        "A.pdf",
        "a.PDF",
        "a_2.pdf",
        "a_3.pdf",
        "a_2_2.pdf",
        "A_2.PDF",
        "a",
        "a_2",
        "A_3",
        "a.",
        ".pdf",
        "a.b.c",
        "a.b_2.c",
        "Straße.txt",
        "STRASSE.txt",
        "straße_2.txt",
        "\u{130}.txt",
        "i\u{307}.txt",
        "i\u{307}_2.txt",
        "attachment-1.eml",
        "attachment-1_2.eml",
        long.as_str(),
        long_ext.as_str(),
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([format!("{long}_2"), format!("{long}_10")])
    .collect();
    // fixed pseudo-random sequences over the pool (many collisions)
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    for round in 0..300 {
        let len = 1 + round % 60;
        let names: Vec<String> = (0..len)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let i = usize::try_from(seed >> 33).unwrap() % pool.len();
                pool[i].clone()
            })
            .collect();
        assert_eq!(clean::unique(&names), unique_quadratic(&names), "{names:?}");
    }
    // many equal names, then names that are already numbered
    let mut names: Vec<String> = vec!["r.pdf".to_string(); 300];
    names.extend((2..40).map(|i| format!("r_{i}.pdf")));
    names.extend(vec!["R.PDF".to_string(); 50]);
    names.extend(vec![long.clone(); 30]);
    assert_eq!(clean::unique(&names), unique_quadratic(&names));
    let out = clean::unique(&names);
    let set: std::collections::HashSet<String> = out.iter().map(|s| s.to_lowercase()).collect();
    assert_eq!(set.len(), out.len());
}

// ---------------------------------------------------------------- reply

#[test]
fn reply_uses_reply_to_and_the_reference_chain() {
    let host = Fake::new();
    host.views.borrow_mut().push((
        "mail1".into(),
        json!({ "id": "mail1", "room": "r1", "parts": [ { "type": MAIL, "attributes": {
            "title": "Grüße", "subject": "Grüße", "from": "anna@example.org", "sender": "Anna Beispiel", "replyTo": ["office@example.org"],
            "sentAt": "2026-11-26T09:00:00Z", "receivedAt": "2026-11-26T09:00:05Z", "messageId": "m-1@example.org",
            "references": ["m-a@example.org", "m-0@example.org"] } } ],
            "texts": [TEXT_TXT, TEXT_MD], "references": {} }),
    ));
    let out = reply(&host, &json!({ "id": "mail1" })).unwrap();
    assert_eq!(out["to"], json!(["office@example.org"]));
    assert_eq!(out["subject"], "Re: Grüße");
    assert_eq!(out["inReplyTo"], "m-1@example.org");
    assert_eq!(
        out["references"],
        json!(["m-a@example.org", "m-0@example.org", "m-1@example.org"])
    );
    let eml = String::from_utf8(B64.decode(out["eml"].as_str().unwrap()).unwrap()).unwrap();
    assert!(eml.contains("Subject: =?UTF-8?B?"), "{eml}");
    assert!(
        eml.contains("References: <m-a@example.org> <m-0@example.org> <m-1@example.org>\r\n"),
        "{eml}"
    );
    assert!(
        eml.contains("On 2026-11-26T09:00:00Z, Anna Beispiel wrote:"),
        "{eml}"
    );
    assert!(host.orders.borrow().is_empty(), "reply writes nothing");
}

#[test]
fn reply_without_reply_to_goes_to_from_and_needs_a_mail() {
    let host = Fake::new();
    host.views.borrow_mut().push(("mail2".into(), json!({ "id": "mail2", "parts": [ { "type": MAIL, "attributes": { "from": "a@example.org", "receivedAt": "2026-11-26T09:00:00Z" } } ] })));
    let out = reply(&host, &json!({ "id": "mail2" })).unwrap();
    assert_eq!(out["to"], json!(["a@example.org"]));
    assert_eq!(out["subject"], "Re:");
    assert_eq!(out["inReplyTo"], Value::Null);
    assert_eq!(
        err_id(&reply(&host, &json!({ "id": "mb1" })).unwrap_err()),
        "mail.not_a_mail"
    );
    assert_eq!(
        err_id(&reply(&host, &json!({})).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn reply_subject_with_multibyte_text() {
    assert_eq!(reply_subject("Grüße"), "Re: Grüße");
    assert_eq!(reply_subject("ü"), "Re: ü");
    assert_eq!(reply_subject("RE: x"), "RE: x");
    assert_eq!(reply_subject("re:x"), "re:x");
}

// ---------------------------------------------------------------- createMailbox

/// The caller may create mailboxes in the rooms `p`, `pY` and the module room `mail` (profile
/// `mailboxAdmin`).
fn admin(mut h: Fake) -> Fake {
    for p in ["p", "pY"] {
        h.grants
            .push((p.into(), "create@mail:Mailbox+dms:Channel".into(), true));
    }
    h.room_grants
        .push(("room-mail".into(), "create@mail:Mailbox+dms:Channel".into()));
    h
}

#[test]
fn creating_a_mailbox_asks_for_the_mailbox_with_its_channel_part() {
    assert_eq!(
        crate::mailbox::MAY_CREATE_MAILBOX,
        "create@mail:Mailbox+dms:Channel"
    );
    let params = json!({ "name": "Inbox", "server": "imap.example.org:993", "account": "acc", "parent": "room-mail" });
    // the type alone, which needs a host, is never granted by the kernel: asking only for it fails
    let mut h = Fake::new();
    h.room_grants
        .push(("room-mail".into(), "create@mail:Mailbox".into()));
    assert_eq!(
        err_id(&create_mailbox(&h, &params).unwrap_err()),
        "rights.denied"
    );
    assert!(h.system_orders.borrow().is_empty());
    let mut h = Fake::new();
    h.room_grants
        .push(("room-mail".into(), "create@mail:Mailbox+dms:Channel".into()));
    create_mailbox(&h, &params).unwrap();
    // the mailbox of a connection: the same question, at the connection
    let h = fixed_room(
        connection_mailbox_host(),
        &[("conn1", "read"), ("conn1", "create@mail:Mailbox")],
    );
    assert_eq!(
        err_id(&create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap_err()),
        "rights.denied"
    );
    let h = fixed_room(
        connection_mailbox_host(),
        &[
            ("conn1", "read"),
            ("conn1", "create@mail:Mailbox+dms:Channel"),
        ],
    );
    create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap();
}

#[test]
fn create_mailbox_makes_room_and_mailbox_in_one_call() {
    let host = admin(Fake::new());
    let out = create_mailbox(&host, &json!({ "name": "Accounting inbox", "server": "imap.example.org:993", "account": "acc", "credentialRef": "secret-1", "readers": ["g1", "u2", "g1"], "parent": "room-mail" })).unwrap();
    assert_eq!(out["mailbox"], "id-mb");
    assert_eq!(out["room"], "id-room-id-mb");
    // readers are recorded; who reads is up to the tenant administrator, at the mailbox's room
    assert_eq!(out["readers"]["profile"], "mail:reader");
    assert_eq!(out["readers"]["room"], "id-room-id-mb");
    // first the mailbox as the carrier, in the parent room, with its channel part and its readers
    assert!(host.orders.borrow().is_empty());
    let ops = host.ops();
    let mb = create(&ops, "mb");
    assert_eq!(mb["room"], "room-mail");
    assert_eq!(mb["types"][MAILBOX]["credentialRef"], "secret-1");
    assert_eq!(
        mb["types"][crate::channel::CHANNEL],
        json!({ "name": "Accounting inbox", "kind": "mailbox", "state": "active" }),
        "only name, kind and state: no lists, no room, no readers"
    );
    assert_eq!(
        ops.iter()
            .filter(|o| o["reference"] == LINK_READERS)
            .count(),
        2,
        "readers without duplicates"
    );
    assert!(
        !ops.iter()
            .any(|o| o["reference"] == "dms:Channel.channelRoom"
                || o["reference"] == "dms:Channel.channelReaders")
    );
    // then, as carrier, room, parent and the move, in one order
    let sys = host.system_orders.borrow();
    assert_eq!(sys.len(), 2);
    let room_ops = sys[1].as_array().unwrap();
    assert_eq!(room_ops[0]["types"][ROOM]["name"], "Accounting inbox");
    assert_eq!(room_ops[1]["reference"], LINK_PARENT);
    assert_eq!(room_ops[1]["to"], "room-mail");
    // out of the room it was created in, by name: it may lie in a work room as well
    assert_eq!(
        room_ops[2],
        json!({ "op": "move", "id": "id-mb", "room": "room-id-mb", "from": "room-mail" })
    );
    // and the mailbox points to its room: its readers read what lies there
    assert_eq!(
        room_ops[3],
        json!({ "op": "link", "reference": LINK_MAILBOX_ROOM, "from": "id-mb", "to": "room-id-mb" })
    );
}

#[test]
fn create_mailbox_limits_readers() {
    let host = Fake::new();
    let many: Vec<String> = (0..=crate::mailbox::MAX_READERS)
        .map(|i| format!("u{i}"))
        .collect();
    let e = create_mailbox(
        &host,
        &json!({ "name": "n", "server": "s", "account": "a", "parent": "p", "readers": many }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    assert!(host.orders.borrow().is_empty());
}

#[test]
fn create_mailbox_refuses_an_existing_one_and_needs_parent() {
    let mut host = admin(Fake::new());
    host.mailboxes.push(json!({ "id": "mbX", "room": "rX" }));
    let e: Value = serde_json::from_str(
        &create_mailbox(
            &host,
            &json!({ "name": "n", "server": "s", "account": "a", "parent": "p" }),
        )
        .unwrap_err(),
    )
    .unwrap();
    assert_eq!(e["error_id"], "mail.mailbox_exists");
    assert_eq!(e["params"]["existing"], "mbX");
    assert!(host.system_orders.borrow().is_empty());
    let host = Fake::new();
    assert_eq!(
        err_id(
            &create_mailbox(
                &host,
                &json!({ "name": "n", "server": "s", "account": "a" })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
}

#[test]
fn create_mailbox_defaults_to_the_module_room() {
    let host = admin(Fake::with_uploads(&[]));
    create_mailbox(
        &host,
        &json!({ "name": "n", "server": "s", "account": "a" }),
    )
    .unwrap();
    assert_eq!(create(&host.ops(), "mb")["room"], "room-mail");
    assert_eq!(host.system_orders.borrow()[1][1]["to"], "room-mail");
}

// ---------------------------------------------------------------- linkMailboxRoom

fn mailbox_view(room: &str) -> Value {
    json!({ "id": "mb1", "room": room, "created_at": "2026-11-01T10:00:00Z", "parts": [ { "type": MAILBOX, "attributes": { "name": "n", "server": "s", "account": "a" } } ] })
}

fn room_view(id: &str, created: &str, mailboxes: &[&str]) -> Value {
    json!({ "id": id, "room": "room-mail", "created_at": created, "parts": [ { "type": ROOM, "attributes": { "name": "n" } } ], "references": { "roomMailbox": mailboxes } })
}

/// a kernel that names the module rooms, a caller who may write, mailbox `mb1` in room `r1`, which
/// `createMailbox` made two seconds after it; the caller cannot read the room
fn admin_host() -> Fake {
    let mut h = Fake::with_uploads(&[]);
    h.may = true;
    h.views.borrow_mut()[0].1 = mailbox_view("r1");
    h.views
        .borrow_mut()
        .push(("r1".into(), room_view("r1", "2026-11-01T10:00:02Z", &[])));
    h.hidden.push("r1".into());
    h
}

#[test]
fn link_mailbox_room_points_the_mailbox_to_its_room() {
    let mut h = admin_host();
    // the mailbox itself and mailboxes in other rooms do not count
    h.mailboxes = vec![
        json!({ "id": "mb1", "room": "r1" }),
        json!({ "id": "mb2", "room": "r2" }),
    ];
    let out = link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(
        out,
        json!({ "mailbox": "mb1", "room": "r1", "rehomed": false })
    );
    let so = h.system_orders.borrow();
    assert_eq!(so.len(), 1);
    // an earlier link ends in the same order, also one the caller cannot see
    assert_eq!(
        so[0],
        json!([
            { "op": "unlink", "id": "mb1", "end": "room", "reference": "mail:Mailbox.room" },
            { "op": "link", "reference": LINK_MAILBOX_ROOM, "from": "mb1", "to": "r1" },
        ])
    );
    assert!(h.orders.borrow().is_empty(), "written as the carrier only");
    assert!(
        h.queries
            .borrow()
            .iter()
            .all(|(t, _)| t.starts_with("system:")),
        "the room is checked as the carrier"
    );
}

#[test]
fn link_mailbox_room_uses_the_kernels_id_and_keeps_a_link() {
    let mut h = admin_host();
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    // the caller's spelling of the id differs from the kernel's
    let v = h.views.borrow()[0].1.clone();
    h.views.borrow_mut().push(("MB1".into(), v));
    assert_eq!(
        link_mailbox_room(&h, &json!({ "id": "MB1" })).unwrap()["mailbox"],
        "mb1"
    );
    // already linked: nothing written
    h.system_orders.borrow_mut().clear();
    h.views.borrow_mut()[1].1 = room_view("r1", "2026-11-01T10:00:02Z", &["mb1"]);
    link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn link_mailbox_room_refuses_a_room_not_made_with_the_mailbox() {
    for (created, linked) in [
        ("2026-10-01T00:00:00Z", vec![]),
        ("2026-11-01T10:00:11Z", vec![]),
        ("2026-11-01T09:59:59.999Z", vec![]),
        ("2026-11-01T10:00:02Z", vec!["mbX"]),
    ] {
        let h = admin_host();
        h.views.borrow_mut()[1].1 = room_view("r1", created, &linked);
        let e: Value =
            serde_json::from_str(&link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err())
                .unwrap();
        assert_eq!(
            e["error_id"], "mail.no_room_of_its_own",
            "{created} {linked:?}"
        );
        assert!(h.system_orders.borrow().is_empty());
    }
}

#[test]
fn link_mailbox_room_takes_a_room_of_the_same_transaction() {
    // createMailbox makes mailbox and room in one transaction: the same time, with fractions
    let mut h = admin_host();
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    h.views.borrow_mut()[0].1["created_at"] = json!("2026-11-01T10:00:00.123456Z");
    h.views.borrow_mut()[1].1 = room_view("r1", "2026-11-01T10:00:00.123456Z", &[]);
    link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(h.system_orders.borrow().len(), 1);
}

#[test]
fn link_mailbox_room_refuses_a_shared_room_on_any_page() {
    let mut h = admin_host();
    // the other mailbox is on the third page; the caller need not be able to read it
    h.mailboxes = (0..250)
        .map(|i| json!({ "id": format!("m{i:03}"), "room": "rX" }))
        .collect();
    h.mailboxes.push(json!({ "id": "mb2", "room": "r1" }));
    let e: Value =
        serde_json::from_str(&link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err()).unwrap();
    assert_eq!(e["error_id"], "mail.room_shared");
    assert_eq!(e["params"]["other"], "mb2");
    assert_eq!(crate::status("mail.room_shared"), 409);
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn link_mailbox_room_needs_write_and_a_room_of_its_own() {
    let mut h = admin_host();
    h.deny();
    assert_eq!(
        err_id(&link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err()),
        "mail.not_mailbox_admin"
    );
    assert_eq!(crate::status("mail.not_mailbox_admin"), 404);
    // a room the caller cannot read is refused like the other rights refusals
    assert_eq!(crate::status("mail.room_unreadable"), 404);
    h.may = true;
    assert_eq!(
        err_id(&link_mailbox_room(&h, &json!({ "id": "nope" })).unwrap_err()),
        "mail.not_a_mailbox"
    );
    assert_eq!(
        err_id(&link_mailbox_room(&h, &json!({})).unwrap_err()),
        "mail.bad_params"
    );
    h.views.borrow_mut()[0].1 = mailbox_view("room-mail");
    let e: Value =
        serde_json::from_str(&link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err()).unwrap();
    assert_eq!(e["error_id"], "mail.no_room_of_its_own");
    assert_eq!(crate::status("mail.no_room_of_its_own"), 422);
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "parts": [] });
    assert_eq!(
        err_id(&link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err()),
        "mail.not_a_mailbox"
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn link_mailbox_room_fails_closed_without_the_module_room() {
    // a kernel that does not name the module rooms: refused, not linked unchecked
    let mut h = Fake::new();
    h.may = true;
    h.views.borrow_mut()[0].1 = mailbox_view("r1");
    assert!(link_mailbox_room(&h, &json!({ "id": "mb1" })).is_err());
    assert!(h.system_orders.borrow().is_empty());
}

// ---------------------------------------------------------------- checkMailboxRoom (hook)

/// the end state of an order: mailbox `mb1` in room `r1`, pointing to `linked`
fn hook_host(linked: &[&str]) -> Fake {
    let mut h = admin_host();
    // the caller reads the mailbox but may not write it any more (the end state counts)
    h.deny();
    h.may_read = Some(true);
    let mut v = mailbox_view("r1");
    v["references"] = json!({ "room": linked });
    h.views.borrow_mut()[0].1 = v;
    h.views.borrow_mut()[1].1 = room_view("r1", "2026-11-01T10:00:02Z", &["mb1"]);
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    h
}

#[test]
fn check_mailbox_room_passes_the_own_room_and_no_link() {
    // as createMailbox and linkMailboxRoom leave it; the caller reads the mailbox but not the room
    check_mailbox_room(&hook_host(&["r1"]), &json!({ "phase": "commit", "on": "link", "reference": "mail:Mailbox.room", "id": "mb1", "end": "room", "other": "r1" })).unwrap();
    check_mailbox_room(
        &hook_host(&[]),
        &json!({ "phase": "commit", "on": "create", "id": "mb1" }),
    )
    .unwrap();
    // gone by the end of the order, and not linked in it
    check_mailbox_room(&hook_host(&["r1"]), &json!({ "id": "gone" })).unwrap();
    // not a mailbox
    let h = hook_host(&["r1"]);
    check_mailbox_room(&h, &json!({ "id": "r1" })).unwrap();
    assert_eq!(
        err_id(&check_mailbox_room(&h, &json!({})).unwrap_err()),
        "mail.bad_params"
    );
    assert!(
        h.system_orders.borrow().is_empty() && h.orders.borrow().is_empty(),
        "the check writes nothing"
    );
}

#[test]
fn check_mailbox_room_refuses_attaching_a_mailbox() {
    let h = hook_host(&[]);
    let attach = json!({ "phase": "before", "on": "create", "id": "o1", "op": { "op": "attach", "id": "o1", "types": { MAILBOX: { "name": "n" } } } });
    assert_eq!(
        err_id(&check_mailbox_room(&h, &attach).unwrap_err()),
        "mail.no_attach"
    );
    assert_eq!(crate::status("mail.no_attach"), 422);
    // a plain create passes phase before without reading anything
    let create = json!({ "phase": "before", "on": "create", "op": { "op": "create", "types": { MAILBOX: { "name": "n" } } } });
    check_mailbox_room(&h, &create).unwrap();
    assert!(h.queries.borrow().is_empty());
}

#[test]
fn check_mailbox_room_checks_for_a_caller_who_cannot_read_yet_but_names_no_room() {
    // a person whose own mailbox the carrier makes reads it only after the operation hands on
    // the rights: the checks hold all the same, a failed one names no room
    let mut h = hook_host(&["rX"]);
    h.may_read = Some(false);
    match check_mailbox_room(&h, &json!({ "id": "mb1" })) {
        Ok(_) => {}
        Err(e) => {
            let e: Value = serde_json::from_str(&e).unwrap();
            assert!(e["error_id"].as_str().unwrap().starts_with("mail."), "{e}");
            assert!(e["params"].get("room").is_none(), "{e}");
        }
    }
    // a mailbox pointing to a room it does not lie in is refused for that caller too
    let mut h = hook_host(&["r1"]);
    h.may_read = Some(false);
    h.views.borrow_mut()[0].1["room"] = json!("room-mail");
    let e: Value =
        serde_json::from_str(&check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err())
            .unwrap();
    assert_eq!(e["error_id"], "mail.no_room_of_its_own");
    assert!(e["params"].get("room").is_none(), "{e}");
}

#[test]
fn check_mailbox_room_refuses_a_foreign_room() {
    // linked to a room the mailbox does not lie in (another module's room, read by the admin)
    let h = hook_host(&["rX"]);
    let e: Value =
        serde_json::from_str(&check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err())
            .unwrap();
    assert_eq!(e["error_id"], "mail.no_room_of_its_own");
    assert_eq!(e["params"]["room"], "rX");
    // a mailbox made later in another mailbox's room (older than the mailbox), or a room made too late
    for created in ["2026-11-02T00:00:00Z", "2026-11-01T09:00:00Z"] {
        let h = hook_host(&["r1"]);
        h.views.borrow_mut()[0].1["created_at"] = json!(created);
        let e: Value =
            serde_json::from_str(&check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err())
                .unwrap();
        assert_eq!(e["error_id"], "mail.no_room_of_its_own", "{created}");
        assert!(
            e["params"]["hint"]
                .as_str()
                .unwrap()
                .contains("do not link other rooms")
        );
    }
    // a room of the same time that another mailbox also points to
    let h = hook_host(&["r1"]);
    h.views.borrow_mut()[1].1 = room_view("r1", "2026-11-01T10:00:02Z", &["mb0", "mb1"]);
    let e: Value =
        serde_json::from_str(&check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err())
            .unwrap();
    assert_eq!(e["error_id"], "mail.no_room_of_its_own");
    assert_eq!(e["description"], "the room belongs to another mailbox");
    // the module room itself
    let h = hook_host(&["room-mail"]);
    h.views.borrow_mut()[0].1["room"] = json!("room-mail");
    assert_eq!(
        err_id(&check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err()),
        "mail.no_room_of_its_own"
    );
    // the kernel does not say where the mailbox lies: refused, not passed
    let h = hook_host(&["r1"]);
    h.views.borrow_mut()[0]
        .1
        .as_object_mut()
        .unwrap()
        .remove("room");
    h.views.borrow_mut()[0].1["rooms"] = json!([]);
    assert_eq!(
        err_id(&check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err()),
        "mail.order_result"
    );
}

#[test]
fn check_mailbox_room_refuses_a_link_outside_the_room_tree() {
    // the mailbox lies outside the room tree at the end of the order: the carrier does not read it,
    // whatever the order's identity sees; refused when the order linked it at `room`
    let mut h = hook_host(&["rF"]);
    h.system_hidden.push("mb1".into());
    h.hidden.push("mb1".into());
    for p in [
        json!({ "phase": "commit", "on": "link", "reference": "mail:Mailbox.room", "id": "mb1", "end": "room" }),
        json!({ "phase": "commit", "on": "create", "id": "mb1", "triggers": [{ "on": "create" }, { "on": "link", "reference": "mail:Mailbox.room", "end": "room" }] }),
    ] {
        let e: Value = serde_json::from_str(&check_mailbox_room(&h, &p).unwrap_err()).unwrap();
        assert_eq!(e["error_id"], "mail.no_room_of_its_own", "{p}");
    }
    // only created there, gone, or asked as an operation: passes
    check_mailbox_room(&h, &json!({ "phase": "commit", "on": "create", "id": "mb1", "triggers": [{ "on": "create" }] })).unwrap();
    check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    check_mailbox_room(&h, &json!({ "phase": "commit", "on": "update", "id": "mb1", "triggers": [{ "on": "update" }, { "on": "create" }] })).unwrap();
}

#[test]
fn check_mailbox_room_refuses_on_other_kernel_errors() {
    // only "not found" counts as unseen; any other error of the carrier's read refuses the order
    let h = hook_host(&["r1"]);
    struct Failing(Fake);
    impl Host for Failing {
        fn get(&self, id: &str) -> Result<Value, String> {
            self.0.get(id)
        }
        fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.0.query(t, f)
        }
        fn order(&self, o: &Value) -> Result<Value, String> {
            self.0.order(o)
        }
        fn order_as_system(&self, o: &Value) -> Result<Value, String> {
            self.0.order_as_system(o)
        }
        fn get_as_system(&self, _: &str) -> Result<Value, String> {
            Err(error("kernel.internal", "database unavailable", json!({})))
        }
        fn may(&self, i: &str, a: &str) -> Result<bool, String> {
            self.0.may(i, a)
        }
    }
    let f = Failing(h);
    assert_eq!(
        err_id(
            &check_mailbox_room(
                &f,
                &json!({ "phase": "commit", "on": "create", "id": "mb1" })
            )
            .unwrap_err()
        ),
        "kernel.internal"
    );
}

#[test]
fn check_mailbox_room_refuses_a_linked_room_the_carrier_cannot_read() {
    // the kernel hides ends its reader cannot read: the carrier's view lists no room, but the order
    // linked the mailbox to rX, a room outside the room tree
    let h = hook_host(&[]);
    let link = |other: &str| json!({ "phase": "commit", "on": "link", "reference": "mail:Mailbox.room", "id": "mb1", "end": "room", "other": other, "triggers": [{ "on": "link", "reference": "mail:Mailbox.room", "end": "room", "other": other }] });
    let e: Value = serde_json::from_str(&check_mailbox_room(&h, &link("rX")).unwrap_err()).unwrap();
    assert_eq!(e["error_id"], "mail.no_room_of_its_own");
    assert_eq!(e["params"]["room"], "rX");
    // a link to the mailbox's own room (the location) passes, also when it was unlinked again
    check_mailbox_room(&h, &link("r1")).unwrap();
    // a link at another end does not count
    check_mailbox_room(
        &h,
        &json!({ "phase": "commit", "on": "link", "id": "mb1", "end": "readers", "other": "rX" }),
    )
    .unwrap();
    // the own room, listed: the usual checks
    check_mailbox_room(&hook_host(&["r1"]), &link("r1")).unwrap();
}

#[test]
fn check_mailbox_room_checks_every_linked_room_of_the_order() {
    // created and linked in one order: the link stands in `triggers` only
    let mut h = hook_host(&[]);
    h.views
        .borrow_mut()
        .push(("rX".into(), room_view("rX", "2026-11-01T10:00:02Z", &[])));
    h.system_hidden.push("rX".into());
    let merged = json!({ "phase": "commit", "on": "create", "id": "mb1", "triggers": [{ "on": "create" }, { "on": "link", "reference": "mail:Mailbox.room", "end": "room", "other": "rX" }] });
    assert_eq!(
        err_id(&check_mailbox_room(&h, &merged).unwrap_err()),
        "mail.no_room_of_its_own"
    );
    // as an operation the events of an order do not count
    check_mailbox_room(&h, &json!({ "id": "mb1", "on": "link", "reference": "mail:Mailbox.room", "end": "room", "other": "rX" })).unwrap();
    // a link event without the room
    let e = check_mailbox_room(&h, &json!({ "phase": "commit", "on": "link", "reference": "mail:Mailbox.room", "id": "mb1", "end": "room" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    // several links, one listed and one hidden
    let mut h2 = hook_host(&["r1"]);
    h2.views
        .borrow_mut()
        .push(("rX".into(), room_view("rX", "2026-11-01T10:00:02Z", &[])));
    h2.system_hidden.push("rX".into());
    let two = json!({ "phase": "commit", "on": "link", "reference": "mail:Mailbox.room", "id": "mb1", "end": "room", "triggers": [{ "on": "link", "reference": "mail:Mailbox.room", "end": "room", "other": "r1" }, { "on": "link", "reference": "mail:Mailbox.room", "end": "room", "other": "rX" }] });
    assert_eq!(
        err_id(&check_mailbox_room(&h2, &two).unwrap_err()),
        "mail.no_room_of_its_own"
    );
}

#[test]
fn check_mailbox_room_takes_the_links_from_the_order_events() {
    let lk = |other: &str| json!({ "on": "link", "reference": "mail:Mailbox.room", "end": "room", "other": other });
    let ul = |other: &str| json!({ "on": "unlink", "reference": "mail:Mailbox.room", "end": "room", "other": other });
    let call =
        |t: Vec<Value>| json!({ "phase": "commit", "on": "link", "id": "mb1", "triggers": t });
    // another type on the mailbox uses the end name `room`: the view lists nothing of mail, but
    // the link event names the foreign room, which is refused
    let h = hook_host(&[]);
    h.views
        .borrow_mut()
        .push(("rY".into(), room_view("rY", "2026-11-01T10:00:02Z", &[])));
    let e: Value =
        serde_json::from_str(&check_mailbox_room(&h, &call(vec![lk("rY")])).unwrap_err()).unwrap();
    assert_eq!(e["error_id"], "mail.no_room_of_its_own");
    // linked and unlinked again in the order: still refused (the kernel lists identical events
    // once, so a link made again would not show)
    assert_eq!(
        err_id(&check_mailbox_room(&h, &call(vec![lk("rY"), ul("rY")])).unwrap_err()),
        "mail.no_room_of_its_own"
    );
    let mut h2 = hook_host(&["r1"]);
    h2.system_hidden.push("rX".into());
    assert_eq!(
        err_id(&check_mailbox_room(&h2, &call(vec![ul("r1"), lk("rX"), ul("rX")])).unwrap_err()),
        "mail.no_room_of_its_own"
    );
    // the events of linkMailboxRoom: unlink a foreign room, link the own one
    check_mailbox_room(&h2, &call(vec![ul("rX"), lk("r1")])).unwrap();
    // unlinked and linked again: the link counts
    assert_eq!(
        err_id(&check_mailbox_room(&h2, &call(vec![ul("rX"), lk("rX")])).unwrap_err()),
        "mail.no_room_of_its_own"
    );
    // events of another reference with an end `room` do not count
    let foreign = json!({ "on": "link", "reference": "x:Tag.room", "end": "room", "other": "rX" });
    check_mailbox_room(&h2, &call(vec![foreign])).unwrap();
    // an unlink alone passes
    check_mailbox_room(
        &h2,
        &json!({ "phase": "commit", "on": "unlink", "id": "mb1", "triggers": [ul("r1")] }),
    )
    .unwrap();
    // a list the kernel cut off is refused
    let h = hook_host(&["r1"]);
    h.views.borrow_mut()[0].1["referencesTruncated"] = json!(["room"]);
    assert_eq!(
        err_id(
            &check_mailbox_room(
                &h,
                &json!({ "phase": "commit", "on": "create", "id": "mb1" })
            )
            .unwrap_err()
        ),
        "mail.no_room_of_its_own"
    );
}

#[test]
fn check_mailbox_room_refuses_on_kernel_errors_reading_a_linked_room() {
    struct Failing(Fake);
    impl Host for Failing {
        fn get(&self, id: &str) -> Result<Value, String> {
            self.0.get(id)
        }
        fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.0.query(t, f)
        }
        fn order(&self, o: &Value) -> Result<Value, String> {
            self.0.order(o)
        }
        fn order_as_system(&self, o: &Value) -> Result<Value, String> {
            self.0.order_as_system(o)
        }
        fn get_as_system(&self, id: &str) -> Result<Value, String> {
            if id == "rX" {
                Err(error("kernel.internal", "database unavailable", json!({})))
            } else {
                self.0.get_as_system(id)
            }
        }
        fn may(&self, i: &str, a: &str) -> Result<bool, String> {
            self.0.may(i, a)
        }
        fn rooms(&self) -> Result<Value, String> {
            self.0.rooms()
        }
    }
    let f = Failing(hook_host(&[]));
    let link = json!({ "phase": "commit", "on": "link", "reference": "mail:Mailbox.room", "id": "mb1", "end": "room", "other": "rX" });
    assert_eq!(
        err_id(&check_mailbox_room(&f, &link).unwrap_err()),
        "kernel.internal"
    );
}

#[test]
fn check_mailbox_room_refuses_a_shared_room_and_too_many_mailboxes() {
    let mut h = hook_host(&["r1"]);
    h.mailboxes.push(json!({ "id": "mb2", "room": "r1" }));
    let e: Value =
        serde_json::from_str(&check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err())
            .unwrap();
    assert_eq!(e["error_id"], "mail.room_shared");
    assert_eq!(e["params"]["other"], "mb2");
    let mut h = hook_host(&["r1"]);
    h.mailboxes = (0..5001)
        .map(|i| json!({ "id": format!("m{i:05}"), "room": "rX" }))
        .collect();
    assert_eq!(
        err_id(&check_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap_err()),
        "mail.too_many_mailboxes"
    );
}

#[test]
fn create_mailbox_links_the_room_also_below_a_given_parent() {
    let host = admin(Fake::new());
    create_mailbox(
        &host,
        &json!({ "name": "n", "server": "s", "account": "a", "parent": "p" }),
    )
    .unwrap();
    let sys = host.system_orders.borrow();
    assert_eq!(sys[1][1]["to"], "p");
    assert_eq!(sys[1][2]["from"], "p");
    assert_eq!(
        sys[1][3],
        json!({ "op": "link", "reference": LINK_MAILBOX_ROOM, "from": "id-mb", "to": "room-id-mb" })
    );
}

#[test]
fn errors_carry_hint_on_top() {
    let e: Value =
        serde_json::from_str(&import(&Fake::new(), &json!({ "base64": "x" })).unwrap_err())
            .unwrap();
    assert!(e["hint"].is_string() && e["hint"] == e["params"]["hint"]);
}

// ---------------------------------------------------------------- cleaning helpers

#[test]
fn cleaning_helpers() {
    assert_eq!(clean::line("  a\r\n\tb\u{0}c  "), "a b c");
    assert_eq!(
        clean::line(&"x".repeat(3000)).chars().count(),
        clean::MAX_LINE
    );
    assert_eq!(
        clean::content_id("<Logo%201@Example.org>"),
        "logo 1@example.org"
    );
    assert_eq!(
        clean::content_id("cid:Logo%201@Example.org"),
        "logo 1@example.org"
    );
    assert_eq!(clean::percent("a b(1).pdf"), "a%20b%281%29.pdf");
    assert_eq!(clean::filename("Ü.pdf").unwrap(), "Ü.pdf");
    assert_eq!(
        clean::filename("\u{55}\u{308}.pdf").unwrap(),
        "Ü.pdf",
        "NFC"
    );
    assert_eq!(clean::filename(" .hidden").unwrap(), "hidden");
    assert!(clean::filename("..").is_none());
    let long = format!("{}.pdf", "ü".repeat(200));
    let f = clean::filename(&long).unwrap();
    assert!(f.len() <= clean::MAX_FILENAME && f.ends_with(".pdf"), "{f}");
    // the counter keeps the name within the limit, and case is compared beyond ASCII
    let u = clean::unique(&[f.clone(), f.clone(), "Ä.pdf".into(), "ä.pdf".into()]);
    assert!(
        u[1].len() <= clean::MAX_FILENAME && u[1].ends_with("_2.pdf"),
        "{}",
        u[1]
    );
    assert_eq!(u[3], "ä_2.pdf");
}

#[test]
fn reply_draft_headers_are_safe_and_folded() {
    let host = Fake::new();
    host.views.borrow_mut().push(("mail9".into(), json!({ "id": "mail9", "parts": [ { "type": MAIL, "attributes": {
        "subject": "Ü".repeat(100), "replyTo": ["ok@example.org", "@x", "a@b@c", "ü@example.org", "x@y\r\nBcc: e@x"],
        "messageId": "id@x\r\nBcc: e@x", "references": ["r1@x", "bad id"], "to": ["me@example.org"], "receivedAt": "2026-11-26T09:00:00Z" } } ] })));
    let out = reply(&host, &json!({ "id": "mail9" })).unwrap();
    let eml = String::from_utf8(B64.decode(out["eml"].as_str().unwrap()).unwrap()).unwrap();
    let (header, _) = eml.split_once("\r\n\r\n").unwrap();
    assert!(header.contains("\r\nTo: ok@example.org\r\n"), "{header}");
    assert!(
        header.starts_with("From: unknown@i3cm.invalid\r\n"),
        "no guess from the recipients: {header}"
    );
    assert!(
        !header.contains("Bcc") && !header.contains("In-Reply-To"),
        "{header}"
    );
    assert!(header.contains("References: <r1@x>\r\n"), "{header}");
    for line in header.split("\r\n") {
        assert!(line.len() <= 78, "header line too long: {line}");
    }
    let w = out["warnings"].as_array().unwrap();
    assert_eq!(
        w.iter()
            .filter(|x| x["error_id"] == "mail.address_dropped")
            .count(),
        4,
        "{out}"
    );
    assert!(w.iter().any(|x| x["error_id"] == "mail.no_sender"), "{out}");
}

// ---------------------------------------------------------------- step 3c: upload handles

#[test]
fn import_by_upload_handle_uses_handles_everywhere() {
    let eml = with_files(&["a.pdf", "b.pdf"]);
    let host = Fake::with_uploads(&[("up-1", eml.as_bytes())]);
    let out = import(&host, &json!({ "mailbox": "mb1", "upload": "up-1" })).unwrap();
    assert_eq!(out["attachments"].as_array().unwrap().len(), 2);
    let ops = host.ops();
    let contents: Vec<&Value> = ops.iter().filter(|o| o["op"] == "content").collect();
    assert!(
        contents.iter().all(|c| c.get("base64").is_none()),
        "no base64 when the kernel offers uploads"
    );
    let main = contents.iter().find(|c| c["id"] == "m").unwrap();
    assert_eq!(
        main["upload"], "up-1",
        "the original keeps the importer's handle"
    );
    let a1 = contents.iter().find(|c| c["id"] == "m_a1").unwrap();
    assert!(a1["upload"].as_str().unwrap().starts_with("sys-"));
    assert_eq!(a1["filename"], "a.pdf");
}

#[test]
fn base64_with_upload_support_stores_contents_by_put_upload_of_the_carrier() {
    let host = Fake::with_uploads(&[]);
    import_eml(&host, &with_files(&["a.pdf"])).unwrap();
    let ops = host.ops();
    assert!(
        ops.iter()
            .filter(|o| o["op"] == "content")
            .all(|c| c["upload"].as_str().is_some_and(|h| h.starts_with("sys-")))
    );
}

#[test]
fn upload_errors() {
    // the kernel does not offer uploads yet
    let host = Fake::new();
    assert_eq!(
        err_id(&import(&host, &json!({ "mailbox": "mb1", "upload": "up-1" })).unwrap_err()),
        "mail.upload"
    );
    // an unknown handle: the kernel's error comes back unchanged (it keeps its status)
    let host = Fake::with_uploads(&[]);
    assert_eq!(
        err_id(&import(&host, &json!({ "mailbox": "mb1", "upload": "nope" })).unwrap_err()),
        "upload.not_found"
    );
    // larger than module code may read: stored uncut for the cutting drone (see uncut tests)
    let out = import(&host, &json!({ "mailbox": "mb1", "upload": "huge" })).unwrap();
    assert_eq!(out["cut"], "pending");
    // stripped and parts need each other and upload
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "u", "parts": [] , "stripped": null, "x": 1 })
            )
            .unwrap_err()
        ),
        "upload.not_found"
    );
    let part = json!([{ "part": "2", "upload": "big", "size": 3, "sha256": "a".repeat(64) }]);
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "u", "parts": part })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(&import(&host, &json!({ "mailbox": "mb1", "stripped": "s" })).unwrap_err()),
        "mail.bad_params"
    );
    let bad_part = json!([{ "part": "2.x", "upload": "big", "size": 3, "sha256": "a".repeat(64) }]);
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "u", "stripped": "s", "parts": bad_part })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
}

/// A message with a large PDF as part 2, and the same message with that body left empty.
fn large_and_stripped() -> (String, String, Vec<u8>) {
    let pdf: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
    let body = B64.encode(&pdf);
    let head = "From: a@example.org\r\nTo: b@example.com\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nMessage-ID: <big@example.org>\r\nSubject: big\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nsee attached\r\n--M\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"big.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\n";
    let full = format!("{head}{body}\r\n--M--\r\n");
    let stripped = format!("{head}\r\n--M--\r\n");
    (full, stripped, pdf)
}

#[test]
fn large_mail_by_stripped_and_parts() {
    let (full, stripped, pdf) = large_and_stripped();
    let host = Fake::with_uploads(&[
        ("orig", full.as_bytes()),
        ("strip", stripped.as_bytes()),
        ("big", &pdf),
    ]);
    let part = json!([{ "part": "2", "upload": "big", "size": pdf.len(), "sha256": crate::hash::sha256_hex(&pdf) }]);
    import(
        &host,
        &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part }),
    )
    .unwrap();
    let ops = host.ops();
    // content of the mail: the complete original; of the attachment: the importer's handle
    assert_eq!(
        ops.iter()
            .find(|o| o["op"] == "content" && o["id"] == "m")
            .unwrap()["upload"],
        "orig"
    );
    assert_eq!(
        ops.iter()
            .find(|o| o["op"] == "content" && o["id"] == "m_a1")
            .unwrap()["upload"],
        "big"
    );
    let a = &create(&ops, "m_a1")["types"][ATTACHMENT];
    assert_eq!(
        a["contentHash"],
        format!("sha256:{}", crate::hash::sha256_hex(&pdf))
    );
    // the duplicate key equals the key of the complete message
    assert_eq!(
        create(&ops, "m")["types"][MAIL]["contentHash"]
            .as_str()
            .unwrap(),
        key_of(&full)
    );
}

#[test]
fn parts_must_be_empty_leaves_of_stripped() {
    let (full, stripped, pdf) = large_and_stripped();
    let host = Fake::with_uploads(&[
        ("orig", full.as_bytes()),
        ("strip", stripped.as_bytes()),
        ("full", full.as_bytes()),
    ]);
    let sha = crate::hash::sha256_hex(&pdf);
    // the body is still there
    let part = json!([{ "part": "2", "upload": "big", "size": pdf.len(), "sha256": sha }]);
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "full", "parts": part })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    // no such part
    let part = json!([{ "part": "7", "upload": "big", "size": pdf.len(), "sha256": sha }]);
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    // the text body is no attachment
    let part = json!([{ "part": "1", "upload": "big", "size": pdf.len(), "sha256": sha }]);
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    assert!(host.orders.borrow().is_empty());
}

#[test]
fn mime_paths_follow_imap() {
    // 1 text, 2 alternative (2.1, 2.2), 3 pdf, 4 message/rfc822 with mixed (4.1 text, 4.2 pdf),
    // 5 message/rfc822 without multipart (5.1 is its body)
    let eml = "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n\
--M\r\nContent-Type: text/plain\r\n\r\none\r\n\
--M\r\nContent-Type: multipart/alternative; boundary=\"A\"\r\n\r\n--A\r\nContent-Type: text/plain\r\n\r\nalt\r\n--A\r\nContent-Type: text/html\r\n\r\n<p>alt</p>\r\n--A--\r\n\
--M\r\nContent-Type: application/pdf; name=\"three.pdf\"\r\n\r\nx\r\n\
--M\r\nContent-Type: message/rfc822\r\n\r\nFrom: n@example.org\r\nSubject: n\r\nContent-Type: multipart/mixed; boundary=\"N\"\r\n\r\n--N\r\nContent-Type: text/plain\r\n\r\nnested\r\n--N\r\nContent-Type: application/pdf; name=\"four.pdf\"\r\n\r\ny\r\n--N--\r\n\r\n\
--M\r\nContent-Type: message/rfc822\r\n\r\nFrom: s@example.org\r\nSubject: single\r\nContent-Type: application/pdf; name=\"five.pdf\"\r\n\r\nz\r\n\r\n\
--M--\r\n";
    let p = parse(eml.as_bytes(), None).unwrap();
    let top: Vec<(&str, &str)> = p
        .mail
        .attachments
        .iter()
        .map(|a| (a.name.as_str(), a.path.as_str()))
        .collect();
    assert_eq!(top, vec![("three.pdf", "3")]);
    let nested: Vec<(&str, &str)> = p.mail.embedded[0]
        .mail
        .attachments
        .iter()
        .map(|a| (a.name.as_str(), a.path.as_str()))
        .collect();
    assert_eq!(nested, vec![("four.pdf", "4.2")]);
    let single: Vec<(&str, &str)> = p.mail.embedded[1]
        .mail
        .attachments
        .iter()
        .map(|a| (a.name.as_str(), a.path.as_str()))
        .collect();
    assert_eq!(single, vec![("five.pdf", "5.1")]);
}

#[test]
fn media_types_are_lower_case_without_parameters() {
    let eml = "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nx\r\n--M\r\nContent-Type: Application/PDF; name=\"a.pdf\"; charset=binary\r\n\r\ny\r\n--M\r\nContent-Type: IMAGE/Png\r\nContent-Disposition: attachment; filename=\"b.png\"\r\n\r\nz\r\n--M--\r\n";
    let host = Fake::new();
    import_eml(&host, eml).unwrap();
    let ops = host.ops();
    let types: Vec<&str> = ops
        .iter()
        .filter(|o| o["op"] == "content" && o["id"] != "m")
        .map(|o| o["mediaType"].as_str().unwrap())
        .collect();
    assert_eq!(types, vec!["application/pdf", "image/png"]);
}

#[test]
fn a_cut_nested_mail_becomes_an_attachment() {
    // the importer cuts a base64-encoded message/rfc822 part as a whole: in stripped its body is empty
    let head = "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nMessage-ID: <c@x>\r\nSubject: s\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nsee forwarded\r\n--M\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment; filename=\"fwd.eml\"\r\nContent-Transfer-Encoding: base64\r\n\r\n";
    let nested = B64.encode(NESTED.as_bytes());
    let full = format!("{head}{nested}\r\n--M--\r\n");
    let stripped = format!("{head}\r\n--M--\r\n");
    let sha = crate::hash::sha256_hex(NESTED.as_bytes());
    let host = Fake::with_uploads(&[("orig", full.as_bytes()), ("strip", stripped.as_bytes())]);
    let part = json!([{ "part": "2", "upload": "big", "size": NESTED.len(), "sha256": sha }]);
    let out = import(
        &host,
        &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part }),
    )
    .unwrap();
    let ops = host.ops();
    assert_eq!(out["attachments"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(
        ops.iter()
            .find(|o| o["op"] == "content" && o["id"] == "m_a1")
            .unwrap()["upload"],
        "big"
    );
    assert_eq!(
        create(&ops, "m_a1")["types"][ATTACHMENT]["title"],
        "fwd.eml"
    );
    // and the full message read directly makes it a nested mail, with the same key
    let p = parse(full.as_bytes(), None).unwrap();
    assert_eq!(p.mail.embedded.len(), 1);
    assert_eq!(
        create(&ops, "m")["types"][MAIL]["contentHash"]
            .as_str()
            .unwrap(),
        p.mail.key.unwrap()
    );
}

#[test]
fn declared_size_and_hash_of_parts_are_checked() {
    let (full, stripped, pdf) = large_and_stripped();
    let host = Fake::with_uploads(&[
        ("orig", full.as_bytes()),
        ("strip", stripped.as_bytes()),
        ("big", &pdf),
    ]);
    let part =
        json!([{ "part": "2", "upload": "big", "size": pdf.len(), "sha256": "0".repeat(64) }]);
    let e: Value = serde_json::from_str(
        &import(
            &host,
            &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part }),
        )
        .unwrap_err(),
    )
    .unwrap();
    assert_eq!(e["error_id"], "mail.bad_params");
    assert_eq!(
        e["params"]["stored"]["sha256"],
        crate::hash::sha256_hex(&pdf)
    );
}

#[test]
fn upload_parameters_are_consistent() {
    let (full, stripped, pdf) = large_and_stripped();
    let host = Fake::with_uploads(&[
        ("orig", full.as_bytes()),
        ("strip", stripped.as_bytes()),
        ("big", &pdf),
    ]);
    let sha = crate::hash::sha256_hex(&pdf);
    // upload and base64 together
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "orig", "base64": b64(PLAIN) })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    // stripped without parts
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip" })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    // the same handle twice
    let part = json!([{ "part": "2", "upload": "orig", "size": pdf.len(), "sha256": sha }]);
    assert_eq!(
        err_id(
            &import(
                &host,
                &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    assert!(host.orders.borrow().is_empty());
}

#[test]
fn parts_inside_a_forwarded_mail_are_refused() {
    // a large part inside a nested message: the importer must cut the whole message/rfc822 part
    let head = "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nx\r\n--M\r\nContent-Type: message/rfc822\r\n\r\nFrom: n@example.org\r\nSubject: n\r\nContent-Type: multipart/mixed; boundary=\"N\"\r\n\r\n--N\r\nContent-Type: text/plain\r\n\r\nnested\r\n--N\r\nContent-Type: application/pdf; name=\"four.pdf\"\r\n\r\n\r\n--N--\r\n\r\n--M--\r\n";
    let host = Fake::with_uploads(&[("orig", head.as_bytes()), ("strip", head.as_bytes())]);
    let part = json!([{ "part": "2.2", "upload": "big", "size": 3, "sha256": "a".repeat(64) }]);
    let e: Value = serde_json::from_str(
        &import(
            &host,
            &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part }),
        )
        .unwrap_err(),
    )
    .unwrap();
    assert_eq!(e["error_id"], "mail.bad_params");
    assert!(e["hint"].as_str().unwrap().contains("message/rfc822"));
}

#[test]
fn a_cut_unencoded_nested_mail_becomes_an_attachment() {
    // the same as for base64, for a message/rfc822 part without transfer encoding
    let head = "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nMessage-ID: <d@x>\r\nSubject: s\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nsee forwarded\r\n--M\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment; filename=\"fwd.eml\"\r\n\r\n";
    let full = format!("{head}{NESTED}\r\n--M--\r\n");
    let stripped = format!("{head}\r\n--M--\r\n");
    let host = Fake::with_uploads(&[
        ("orig", full.as_bytes()),
        ("strip", stripped.as_bytes()),
        ("big", NESTED.as_bytes()),
    ]);
    let part = json!([{ "part": "2", "upload": "big", "size": NESTED.len(), "sha256": crate::hash::sha256_hex(NESTED.as_bytes()) }]);
    let out = import(
        &host,
        &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part }),
    )
    .unwrap();
    assert_eq!(out["attachments"].as_array().unwrap().len(), 1, "{out}");
    let ops = host.ops();
    assert_eq!(
        create(&ops, "m_a1")["types"][ATTACHMENT]["title"],
        "fwd.eml"
    );
    assert_eq!(
        create(&ops, "m")["types"][MAIL]["contentHash"]
            .as_str()
            .unwrap(),
        key_of(&full)
    );
}

#[test]
fn errors_carry_their_http_status() {
    let host = Fake::new();
    let mut h = Fake::new();
    h.docs.push(doc(
        "d1",
        "r1",
        &key_of(PLAIN),
        "2026-11-01T00:00:00Z",
        None,
    ));
    let status = |e: String| {
        serde_json::from_str::<Value>(&e).unwrap()["status"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(status(import_eml(&h, PLAIN).unwrap_err()), 409, "duplicate");
    assert_eq!(
        status(import(&host, &json!({ "mailbox": "nope", "base64": b64(PLAIN) })).unwrap_err()),
        404,
        "not a mailbox"
    );
    assert_eq!(
        status(reply(&host, &json!({ "id": "mb1" })).unwrap_err()),
        404,
        "not a mail"
    );
    assert_eq!(status(import(&host, &json!({ "mailbox": "mb1", "base64": "A".repeat(crate::import::MAX_ORIGINAL / 3 * 4 + 400) })).unwrap_err()), 422, "too large");
    assert_eq!(
        status(import(&host, &json!({ "base64": b64(PLAIN) })).unwrap_err()),
        400,
        "bad params"
    );
    let names: Vec<String> = (0..=MAX_OBJECTS).map(|i| format!("f{i}.pdf")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(
        status(import_eml(&host, &with_files(&refs)).unwrap_err()),
        400,
        "too many parts: a limit"
    );
    for limit in [
        "mail.too_many_items",
        "mail.too_many_parts",
        "mail.bad_send_window",
        "mail.bad_send_rate",
    ] {
        assert_eq!(crate::status(limit), 400, "{limit}");
    }
    assert_eq!(crate::status("mail.unknown_operation"), 400);
    let mut m = admin(Fake::new());
    m.mailboxes.push(json!({ "id": "mbX" }));
    assert_eq!(
        status(
            create_mailbox(
                &m,
                &json!({ "name": "n", "server": "s", "account": "a", "parent": "p" })
            )
            .unwrap_err()
        ),
        409,
        "mailbox exists"
    );
    // the status is not repeated in params
    let e: Value = serde_json::from_str(&import_eml(&h, PLAIN).unwrap_err()).unwrap();
    assert!(e["params"].get("status").is_none());
}

#[test]
fn a_kernel_error_of_the_import_order_passes_through_unchanged() {
    // the import of a mailbox is ordered as the carrier; when the kernel refuses the order (here a
    // commit-time integrity error), the caller gets the kernel's error unchanged.
    struct Committing(Fake);
    impl Host for Committing {
        fn get(&self, id: &str) -> Result<Value, String> {
            self.0.get(id)
        }
        fn get_as_system(&self, id: &str) -> Result<Value, String> {
            self.0.get_as_system(id)
        }
        fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.0.query(t, f)
        }
        fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.0.query_as_system(t, f)
        }
        fn may(&self, id: &str, art: &str) -> Result<bool, String> {
            self.0.may(id, art)
        }
        fn order(&self, o: &Value) -> Result<Value, String> {
            self.0.order(o)
        }
        fn order_as_system(&self, _: &Value) -> Result<Value, String> {
            Err(json!({ "error_id": "integrity.not_unique", "description": "another object has the value", "status": 409,
                "params": { "type": MAIL, "attribute": "contentHash", "id": "new", "existing": "d7" }, "hint": "choose another value" }).to_string())
        }
    }
    let e: Value = serde_json::from_str(
        &import(
            &Committing(Fake::new()),
            &json!({ "mailbox": "mb1", "base64": b64(PLAIN) }),
        )
        .unwrap_err(),
    )
    .unwrap();
    assert_eq!(e["error_id"], "integrity.not_unique");
    assert_eq!(e["status"], 409);
}

// ---------------------------------------------------------------- sending

fn sending_host() -> Fake {
    let mut h = Fake::with_uploads(&[("u1", b"%PDF-1.4 offer")]);
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "parts": [ { "type": MAILBOX, "attributes": { "name": "Office", "server": "imap.example.org", "account": "office@example.org", "smtpServer": "smtp.example.org" } } ] });
    h.contents.push(("att1".into(), b"%PDF-1.4 offer".to_vec()));
    h.texts.push((
        "d1".into(),
        TEXT_MD.into(),
        "Hello Bob,\n\nthe offer is attached.".into(),
    ));
    // the caller may write the draft and send from its mailbox (send asks before the module queues
    // it as the carrier; profile sender)
    for (i, a) in [
        ("d1", "write@mail:Mail"),
        ("d1", "write@dms:Document"),
        ("r1", "create@mail:Mail"),
        ("r1", "create@mail:SendRight"),
    ] {
        h.grants.push((i.into(), a.into(), true));
    }
    h
}

fn draft_view(status: &str) -> Value {
    json!({ "id": "d1", "room": "r1",
        "parts": [ { "type": MAIL, "attributes": { "subject": "Offer", "to": ["bob@example.com"], "cc": ["carol@example.com"], "bcc": ["dave@example.com"], "inReplyTo": "m-1@example.org", "references": ["m-0@example.org", "m-1@example.org"], "sendStatus": status, "sendAttempts": 1 } } ],
        "texts": [TEXT_MD],
        "references": { "mailbox": ["mb1"], "attachments": ["att1"] } })
}

fn add_view(h: &Fake, id: &str, v: Value) {
    h.views.borrow_mut().push((id.into(), v));
}

#[test]
fn draft_is_stored_in_the_room_of_the_mailbox() {
    let h = sending_host();
    add_view(
        &h,
        "m9",
        json!({ "id": "m9", "parts": [ { "type": MAIL, "attributes": { "messageId": "m-9@example.com", "references": ["m-8@example.com"] } } ] }),
    );
    let out = draft(&h, &json!({ "mailbox": "mb1", "to": ["bob@example.com", "bob@example.com"], "bcc": ["dave@example.com"], "subject": "Re: Offer", "markdown": "Hello", "answering": "m9", "replyTo": ["office@example.org"], "fromName": "Office",
        "attachments": [ { "upload": "u1", "filename": "offer.pdf", "mediaType": "application/pdf" } ] })).unwrap();
    assert_eq!(out["mail"], "id-m");
    assert_eq!(out["attachments"], json!(["id-a1"]));
    let ops = h.ops();
    let c = create(&ops, "m");
    assert_eq!(c["room"], "r1");
    let m = &c["types"][MAIL];
    assert_eq!(m["sendStatus"], "draft");
    assert_eq!(m["folder"], "Drafts");
    assert_eq!(m["from"], "office@example.org");
    assert_eq!(m["to"], json!(["bob@example.com"]), "addresses once");
    assert_eq!(
        m["recipients"],
        json!(["bob@example.com", "dave@example.com"])
    );
    assert_eq!(m["replyTo"], json!(["office@example.org"]));
    assert_eq!(m["sender"], "Office");
    assert_eq!(m["inReplyTo"], "m-9@example.com");
    assert_eq!(
        m["references"],
        json!(["m-8@example.com", "m-9@example.com"])
    );
    assert_eq!(m["receivedAt"], "2026-11-29T18:00:00Z");
    assert_eq!(text_of(&ops, "m", TEXT_MD).as_deref(), Some("Hello"));
    let a = create(&ops, "a1");
    assert_eq!(a["types"][ATTACHMENT]["inline"], false);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "content" && o["id"] == "a1" && o["upload"] == "u1")
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "link" && o["reference"] == LINK_MAILBOX && o["from"] == "m")
    );
}

#[test]
fn draft_refuses_bad_input() {
    let h = sending_host();
    assert_eq!(
        err_id(&draft(&h, &json!({ "mailbox": "mb1" })).unwrap_err()),
        "mail.no_recipient"
    );
    assert_eq!(
        err_id(
            &draft(
                &h,
                &json!({ "mailbox": "mb1", "to": ["Bob <bob@example.com>"] })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(&draft(&h, &json!({ "to": ["bob@example.com"] })).unwrap_err()),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(&draft(&h, &json!({ "mailbox": "nope", "to": ["bob@example.com"] })).unwrap_err()),
        "mail.not_a_mailbox"
    );
    // a mailbox whose account is no address cannot send
    let f = Fake::new();
    assert_eq!(
        err_id(&draft(&f, &json!({ "mailbox": "mb1", "to": ["bob@example.com"] })).unwrap_err()),
        "mail.no_sender"
    );
    assert!(h.orders.borrow().is_empty());
}

#[test]
fn send_builds_the_message_and_queues_it() {
    let h = sending_host();
    add_view(&h, "d1", draft_view("draft"));
    add_view(
        &h,
        "att1",
        json!({ "id": "att1", "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } } ], "content": { "filename": "offer.pdf", "mediaType": "application/pdf" } }),
    );
    let out = send(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(out["sendStatus"], "queued");
    let mid = out["messageId"].as_str().unwrap();
    assert!(
        mid.starts_with("i3cm.") && mid.ends_with("@example.org"),
        "{mid}"
    );
    let ops = sys_ops(&h);
    let up = ops.iter().find(|o| o["op"] == "update").unwrap();
    let m = &up["types"][MAIL];
    assert_eq!(m["sendStatus"], "draft", "the order says that it waits");
    assert_eq!(m["folder"], "Sent");
    assert!(m.get("queuedAt").is_none() && m.get("inWindow").is_none());
    // the order to send it and its send log, in the same order of the carrier
    let o = attach_of(&ops, "d1", crate::order::SEND_ORDER).unwrap();
    assert_eq!(
        o["values"],
        json!({ "since": "2026-11-29T18:00:00Z", "bulk": false, "lane": "mb1", "resendIfUnclear": false })
    );
    let l = attach_of(&ops, "d1", crate::order::SEND_LOG).unwrap();
    assert_eq!(l["values"]["placedAt"], "2026-11-29T18:00:00Z");
    assert!(l["values"]["placedBy"].is_string());
    assert_eq!(h.system_orders.borrow().len(), 1, "one order");
    assert!(
        m.get("sentAt").is_none(),
        "sentAt only when the drone reports"
    );
    assert_eq!(m["messageId"], mid);
    assert_eq!(
        m["bcc"],
        json!(["dave@example.com"]),
        "bcc kept at the mail"
    );
    assert_eq!(
        m["recipients"],
        json!(["bob@example.com", "carol@example.com", "dave@example.com"])
    );
    assert!(m["contentHash"].as_str().unwrap().starts_with("mailv2:"));
    assert_eq!(m["contentHash"], out["contentHash"]);
    // the stored message: no Bcc, the attachment, threading headers
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "d1")
        .unwrap();
    let handle = c["upload"].as_str().unwrap();
    let eml = h.upload(handle).unwrap();
    let text = String::from_utf8(eml.clone()).unwrap();
    assert!(text.contains("From: office@example.org\r\n"));
    assert!(text.contains("To: bob@example.com\r\n") && text.contains("Cc: carol@example.com\r\n"));
    assert!(
        !text.to_lowercase().contains("bcc") && !text.contains("dave@example.com"),
        "{text}"
    );
    assert!(text.contains("In-Reply-To: <m-1@example.org>\r\n"));
    assert!(text.contains("filename=\"offer.pdf\""));
    // importing the stored message gives the same key, so a fetched sent copy is a duplicate
    let parsed = crate::parse::parse(&eml, None).unwrap();
    assert_eq!(parsed.mail.key.as_deref(), m["contentHash"].as_str());
    assert_eq!(parsed.mail.attachments.len(), 1);
    assert_eq!(parsed.mail.attachments[0].data, b"%PDF-1.4 offer");
    assert!(
        parsed
            .mail
            .txt
            .as_deref()
            .unwrap()
            .contains("the offer is attached.")
    );
    assert!(text_of(&ops, "d1", TEXT_TXT).is_some());
    assert!(text_of(&ops, "d1", "dms:mdplain").is_none());
}

#[test]
fn send_only_drafts_and_failed() {
    let h = sending_host();
    add_view(&h, "d1", draft_view("sent"));
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_a_draft");
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 409);
    let g = sending_host();
    add_view(&g, "d1", draft_view("failed"));
    add_view(
        &g,
        "att1",
        json!({ "id": "att1", "parts": [ { "type": ATTACHMENT, "attributes": {} } ], "content": { "filename": "offer.pdf", "mediaType": "application/pdf" } }),
    );
    assert_eq!(
        send(&g, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "queued"
    );
}

#[test]
fn message_text_and_names_are_encoded() {
    let files = [File {
        name: "Offer Müller.pdf".into(),
        media_type: Some("application/pdf".into()),
        data: vec![0, 1, 2],
    }];
    let eml = crate::send::build_message(&crate::send::Outgoing {
        bcc: &[],
        extra: &[],
        write_bcc: false,
        frame: None,
        from: "office@example.org",
        from_name: Some("Example Club, Office"),
        reply_to: &["kasse@example.org".into()],
        to: &["bob@example.com".into()],
        cc: &[],
        subject: "Grüße",
        date: Utc.with_ymd_and_hms(2026, 11, 29, 18, 0, 0).unwrap(),
        message_id: "i3cm.1@example.org",
        in_reply_to: None,
        references: &[],
        body: "Grüße aus Köln",
        files: &files,
    })
    .unwrap()
    .eml;
    let text = String::from_utf8(eml.clone()).unwrap();
    assert!(text.contains("Subject: =?UTF-8?B?"));
    assert!(text.contains("filename*=UTF-8''Offer%20M%C3%BCller.pdf"));
    assert!(text.is_ascii(), "the message is 7-bit");
    assert!(
        text.contains("From: \"Example Club, Office\" <office@example.org>\r\n"),
        "{text}"
    );
    assert!(text.contains("Reply-To: kasse@example.org\r\n"));
    let parsed = crate::parse::parse(&eml, None).unwrap();
    assert_eq!(parsed.mail.header.subject.as_deref(), Some("Grüße"));
    assert_eq!(
        parsed.mail.txt.as_deref().map(str::trim),
        Some("Grüße aus Köln")
    );
    assert_eq!(parsed.mail.attachments[0].name, "Offer Müller.pdf");
    assert_eq!(
        parsed.mail.header.from.as_deref(),
        Some("office@example.org")
    );
    assert_eq!(
        parsed.mail.header.sender().as_deref(),
        Some("Example Club, Office")
    );
    assert_eq!(
        parsed.mail.header.reply_to,
        vec!["kasse@example.org".to_string()]
    );
}

/// A mail placed for sending as `send` places it: its order (`mail:SendOrder`) and send log.
fn place(v: &mut Value) {
    v["parts"][0]["attributes"]["sendStatus"] = json!("draft");
    let parts = v["parts"].as_array_mut().unwrap();
    parts.push(json!({ "type": crate::order::SEND_ORDER, "attributes": { "since": "2026-11-29T17:00:00Z", "lane": "mb1", "bulk": false, "resendIfUnclear": false } }));
    parts.push(json!({ "type": crate::order::SEND_LOG, "attributes": { "placedBy": "acct-person", "placedAt": "2026-11-29T17:00:00Z" } }));
}

/// The sending drone's view of `d1`, placed for sending (it may lock it).
fn ordered_host() -> Fake {
    let mut h = sending_host();
    h.may = true;
    let mut v = draft_view("draft");
    place(&mut v);
    add_view(&h, "d1", v);
    h.contents
        .push(("d1".into(), b"From: office@example.org\r\n\r\nHi".to_vec()));
    h
}

/// The attach operation of `t` for `id` among `ops`.
fn attach_of<'a>(ops: &'a [Value], id: &str, t: &str) -> Option<&'a Value> {
    ops.iter()
        .find(|o| o["op"] == "attach" && o["id"] == id && o["type"] == t)
}

fn queued_host(may: bool) -> Fake {
    let mut h = sending_host();
    h.may = may;
    if !may {
        h.deny();
    }
    add_view(&h, "d1", draft_view("queued"));
    h
}

#[test]
fn sent_records_the_report_of_the_drone() {
    let h = queued_host(true);
    let out = sent(&h, &json!({ "id": "d1", "status": "sent", "smtpResponse": "250 2.0.0 Ok: queued as ABC", "at": "2026-11-29T18:05:00Z" })).unwrap();
    assert_eq!(out["sendStatus"], "sent");
    assert_eq!(out["sendAttempts"], 2);
    let so = h.system_orders.borrow();
    let m = &so[0][0]["types"][MAIL];
    assert_eq!(m["sendStatus"], "sent");
    assert_eq!(m["sentAt"], "2026-11-29T18:05:00Z");
    assert_eq!(m["smtpResponse"], "250 2.0.0 Ok: queued as ABC");
    assert!(h.orders.borrow().is_empty(), "written as the carrier only");
    // the wait and the error of an earlier try end with the final report
    assert!(m.as_object().unwrap().contains_key("retryAfter") && m["retryAfter"].is_null());
    assert!(m.as_object().unwrap().contains_key("sendError") && m["sendError"].is_null());
    drop(so);
    let f = queued_host(true);
    sent(
        &f,
        &json!({ "id": "d1", "status": "failed", "error": "550 no such user" }),
    )
    .unwrap();
    let so = f.system_orders.borrow();
    let m = &so[0][0]["types"][MAIL];
    assert!(m.as_object().unwrap().contains_key("retryAfter") && m["retryAfter"].is_null());
    assert_eq!(m["sendError"], "550 no such user", "a given error is kept");
    drop(so);
    let g = queued_host(true);
    sent(
        &g,
        &json!({ "id": "d1", "status": "sent", "error": "250 after 2 tries" }),
    )
    .unwrap();
    assert_eq!(
        g.system_orders.borrow()[0][0]["types"][MAIL]["sendError"],
        "250 after 2 tries",
        "a new error replaces the cleared one"
    );
    assert!(
        g.system_orders.borrow()[0][0]["types"][MAIL]["smtpResponse"].is_null(),
        "the answer of an earlier try is cleared"
    );
    let n = queued_host(true);
    sent(
        &n,
        &json!({ "id": "d1", "status": "sent", "smtpResponse": "250 ok id=7" }),
    )
    .unwrap();
    assert_eq!(
        n.system_orders.borrow()[0][0]["types"][MAIL]["smtpResponse"],
        "250 ok id=7",
        "a new answer replaces the cleared one"
    );
    let r = queued_host(true);
    let out = sent(
        &r,
        &json!({ "id": "d1", "status": "retry", "error": "421 try later" }),
    )
    .unwrap();
    assert_eq!(out["sendStatus"], "queued");
    let so = r.system_orders.borrow();
    assert!(
        so[0][0]["types"][MAIL].get("sendStatus").is_none(),
        "retry keeps the status"
    );
    // sendAttempts was 1, this report makes 2: the next try after 5 minutes
    assert_eq!(
        so[0][0]["types"][MAIL]["retryAfter"],
        "2026-11-29T18:05:00Z"
    );
    assert_eq!(so[0][0]["types"][MAIL]["sendError"], "421 try later");
}

#[test]
fn sent_checks_status_and_caller() {
    let h = queued_host(false);
    let e = sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_dispatcher");
    assert!(h.system_orders.borrow().is_empty());
    let mut d = sending_host();
    d.may = true;
    add_view(&d, "d1", draft_view("draft"));
    assert_eq!(
        err_id(&sent(&d, &json!({ "id": "d1", "status": "sent" })).unwrap_err()),
        "mail.not_queued"
    );
    assert_eq!(
        err_id(&sent(&d, &json!({ "id": "d1", "status": "finished" })).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn send_job_hands_the_message_to_the_drone() {
    let h = ordered_host();
    let job = send_job(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(
        B64.decode(job["eml"].as_str().unwrap()).unwrap(),
        b"From: office@example.org\r\n\r\nHi"
    );
    assert_eq!(
        job["rcpt"],
        json!(["bob@example.com", "carol@example.com", "dave@example.com"])
    );
    assert_eq!(job["attempt"], 1, "the first attempt");
    assert_eq!(job["mailbox"]["id"], "mb1");
    assert_eq!(job["mailbox"]["smtpServer"], "smtp.example.org");
    assert_eq!(job["mailbox"]["sendFrom"], "office@example.org");
    assert_eq!(job["mailbox"]["rate"], 30);
    assert_eq!(job["sentCopy"], json!({ "wanted": false, "folder": null }));
    assert_eq!(job["resendIfUnclear"], false);
    assert!(job.get("started").is_none());
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["appendSent"] = json!(true);
    assert_eq!(
        send_job(&h, &json!({ "id": "d1" })).unwrap()["sentCopy"]["wanted"],
        true
    );
    assert!(
        h.orders.borrow().is_empty() && h.system_orders.borrow().is_empty(),
        "reads only"
    );
    // a draft without an order is not waiting
    let mut d = sending_host();
    d.may = true;
    add_view(&d, "d1", draft_view("draft"));
    assert_eq!(
        err_id(&send_job(&d, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_waiting"
    );
    // a caller without write on the order is no sending drone
    let mut n = ordered_host();
    n.deny();
    assert_eq!(
        err_id(&send_job(&n, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_dispatcher"
    );
}

#[test]
fn compose_builds_a_message_and_stores_nothing() {
    let mut h = sending_host();
    h.may = true;
    add_view(
        &h,
        "doc1",
        json!({ "id": "doc1", "parts": [], "content": { "filename": "letter.pdf", "mediaType": "application/pdf" } }),
    );
    h.contents.push(("doc1".into(), b"%PDF letter".to_vec()));
    let out = compose(&h, &json!({ "mailbox": "mb1", "to": ["bob@example.com"], "bcc": ["dave@example.com"], "subject": "Reminder", "markdown": "Please pay.",
        "inReplyTo": "<m-1@example.org>", "references": ["m-0@example.org"],
        "attachments": [ { "document": "doc1" }, { "upload": "u1", "filename": "letter.pdf", "mediaType": "application/pdf" } ] })).unwrap();
    assert!(
        h.orders.borrow().is_empty() && h.system_orders.borrow().is_empty(),
        "nothing stored"
    );
    assert_eq!(out["rcpt"], json!(["bob@example.com", "dave@example.com"]));
    assert_eq!(out["from"], "office@example.org");
    let eml = B64.decode(out["eml"].as_str().unwrap()).unwrap();
    let text = String::from_utf8(eml.clone()).unwrap();
    assert!(!text.contains("dave@example.com"), "no Bcc in the message");
    assert!(text.contains(&format!(
        "Message-ID: <{}>",
        out["messageId"].as_str().unwrap()
    )));
    assert!(text.contains("In-Reply-To: <m-1@example.org>"));
    let parsed = crate::parse::parse(&eml, None).unwrap();
    assert_eq!(parsed.mail.key.as_deref(), out["contentHash"].as_str());
    let names: Vec<&str> = parsed
        .mail
        .attachments
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1], "names made unique");
}

#[test]
fn compose_checks_the_callers_right_on_attachments() {
    let h = sending_host();
    add_view(
        &h,
        "doc1",
        json!({ "id": "doc1", "parts": [], "content": { "filename": "a.pdf", "mediaType": "application/pdf" } }),
    );
    let e = compose(&h, &json!({ "mailbox": "mb1", "to": ["bob@example.com"], "attachments": [ { "document": "doc1" } ] })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_readable");
    let mut g = sending_host();
    g.may = true;
    add_view(&g, "doc2", json!({ "id": "doc2", "parts": [] }));
    let e = compose(&g, &json!({ "mailbox": "mb1", "to": ["bob@example.com"], "attachments": [ { "document": "doc2" } ] })).unwrap_err();
    assert_eq!(err_id(&e), "mail.no_content");
    // the same call never succeeds: a final refusal
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["final"],
        true
    );
    assert_eq!(err_id(&compose(&g, &json!({ "mailbox": "mb1", "to": ["bob@example.com"], "attachments": [ { "document": "doc2", "upload": "u1" } ] })).unwrap_err()), "mail.bad_params");
    assert_eq!(
        err_id(&compose(&g, &json!({ "mailbox": "mb1" })).unwrap_err()),
        "mail.no_recipient"
    );
}

#[test]
fn draft_recipients_once_and_send_without_text() {
    let h = sending_host();
    draft(&h, &json!({ "mailbox": "mb1", "to": ["bob@example.com"], "cc": ["BOB@example.com", "carol@example.com"] })).unwrap();
    let ops = h.ops();
    assert_eq!(
        create(&ops, "m")["types"][MAIL]["recipients"],
        json!(["bob@example.com", "carol@example.com"])
    );
    // a draft without md is sent with an empty body; a failing text read is an error
    let g = sending_host();
    let mut v = draft_view("draft");
    v.as_object_mut().unwrap().remove("texts");
    v["references"]["attachments"] = json!([]);
    add_view(&g, "d1", v);
    assert_eq!(
        send(&g, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "queued"
    );
    let mut f = sending_host();
    f.texts.clear();
    let mut w = draft_view("draft");
    w["references"]["attachments"] = json!([]);
    add_view(&f, "d1", w);
    assert!(send(&f, &json!({ "id": "d1" })).is_err());
}

#[test]
fn addresses_once_per_list_and_smtp_at_create_mailbox() {
    let h = sending_host();
    draft(
        &h,
        &json!({ "mailbox": "mb1", "to": ["Bob@example.com", "bob@example.com"] }),
    )
    .unwrap();
    assert_eq!(
        create(&h.ops(), "m")["types"][MAIL]["to"],
        json!(["Bob@example.com"])
    );
    let f = admin(Fake::new());
    create_mailbox(&f, &json!({ "name": "Office", "server": "imap.example.org:993", "account": "office@example.org", "parent": "p",
        "smtpServer": "smtp.example.org:465", "smtpSecurity": "tls", "appendSent": true })).unwrap();
    let fops = f.ops();
    let mb = &create(&fops, "mb")["types"][MAILBOX];
    assert_eq!(mb["smtpServer"], "smtp.example.org:465");
    assert_eq!(mb["smtpSecurity"], "tls");
    assert_eq!(mb["appendSent"], true);
    let g = admin(Fake::new());
    assert_eq!(err_id(&create_mailbox(&g, &json!({ "name": "O", "server": "s", "account": "a", "parent": "p", "smtpSecurity": "ssl" })).unwrap_err()), "mail.bad_params");
}

#[test]
fn sent_takes_done_for_sent() {
    let h = queued_host(true);
    assert_eq!(
        sent(&h, &json!({ "id": "d1", "status": "done" })).unwrap()["sendStatus"],
        "sent"
    );
    assert_eq!(
        h.system_orders.borrow()[0][0]["types"][MAIL]["sendStatus"],
        "sent"
    );
}

#[test]
fn retry_waits_grow() {
    use crate::send::retry_wait;
    let m: Vec<i64> = (1..=6).map(|n| retry_wait(n).num_minutes()).collect();
    assert_eq!(m, vec![1, 5, 15, 60, 60, 60]);
}

// ---------------------------------------------------------------- archive PDF

fn archive_host(may: bool) -> Fake {
    let mut h = Fake::with_uploads(&[("pdf1", b"%PDF-1.7 archive"), ("txt1", b"hello")]);
    h.may = may;
    // m1: frozen before its PDF was made, with its open archive PDF k1
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "room": "r1", "frozen": true, "parts": [ { "type": MAIL, "attributes": { "subject": "Hi", "contentHash": "mailv2:ab" } } ],
        "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }, "references": { "archiveCopies": ["k1"], "mailbox": ["mb1"] } }),
    );
    add_view(
        &h,
        "k1",
        json!({ "id": "k1", "room": "r1", "_version": 3, "parts": [ { "type": ARCHIVE, "attributes": { "state": "open" } } ], "references": { "source": ["m1"] } }),
    );
    // o1: an open mail with its archive order
    add_view(
        &h,
        "o1",
        json!({ "id": "o1", "room": "r1", "_version": 5, "parts": [ { "type": MAIL, "attributes": { "subject": "Hi", "contentHash": "mailv2:ab" } }, { "type": "mail:Imported", "attributes": {} }, { "type": "mail:ArchiveOrder", "attributes": { "since": "2026-11-29T17:00:00Z" } } ],
        "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
    );
    h
}

fn set_view(h: &Fake, id: &str, path: &[&str], v: Value) {
    let mut views = h.views.borrow_mut();
    let mut at = &mut views.iter_mut().find(|(i, _)| i == id).unwrap().1;
    for p in path {
        at = &mut at[*p];
    }
    *at = v;
}

fn set_pdf_state(h: &Fake, v: Value) {
    let mut views = h.views.borrow_mut();
    views.iter_mut().find(|(i, _)| i == "k1").unwrap().1["parts"][0]["attributes"]["state"] = v;
}

#[test]
fn archive_job_takes_the_order_the_open_pdf_or_the_frozen_mail() {
    let mut h = archive_host(false);
    h.grants
        .push(("k1".into(), format!("write@{ARCHIVE}"), true));
    h.grants
        .push(("m1".into(), format!("write@{ARCHIVE}"), true));
    h.grants
        .push(("o1".into(), "write@mail:ArchiveOrder".into(), true));
    let stock = json!({ "worker": "archive-pdf", "task": {}, "archivePdf": "k1", "inputs": [ { "name": "eml", "object": "m1", "sha256": "ab".repeat(32) } ] });
    assert_eq!(archive_job(&h, &json!({ "id": "k1" })).unwrap(), stock);
    assert_eq!(archive_job(&h, &json!({ "id": "m1" })).unwrap(), stock);
    assert_eq!(
        archive_job(&h, &json!({ "id": "o1" })).unwrap(),
        json!({ "worker": "archive-pdf", "task": {}, "archiveOrder": "o1", "inputs": [ { "name": "eml", "object": "o1", "sha256": "ab".repeat(32) } ] })
    );
    assert!(h.system_orders.borrow().is_empty(), "the job only reads");
    // an open mail without an order waits for nothing
    add_view(
        &h,
        "m2",
        json!({ "id": "m2", "parts": [ { "type": MAIL, "attributes": {} } ] }),
    );
    assert_eq!(
        err_id(&archive_job(&h, &json!({ "id": "m2" })).unwrap_err()),
        "mail.not_waiting"
    );
    // a PDF made already
    set_pdf_state(&h, json!("done"));
    assert_eq!(
        err_id(&archive_job(&h, &json!({ "id": "k1" })).unwrap_err()),
        "mail.not_waiting"
    );
    // a frozen mail without any archive PDF: the first job makes the open one, as the carrier
    let f = archive_host(true);
    add_view(
        &f,
        "m3",
        json!({ "id": "m3", "room": "r1", "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ],
        "content": { "sha256": "ef".repeat(32), "mediaType": "message/rfc822" } }),
    );
    let out = archive_job(&f, &json!({ "id": "m3" })).unwrap();
    assert_eq!(out["archivePdf"], "id-pdf:m3");
    let ops = sys_ops(&f);
    assert_eq!(create(&ops, "pdf:m3")["types"][ARCHIVE]["state"], "open");
    assert!(
        ops.iter()
            .any(|o| o["op"] == "link" && o["reference"] == LINK_ARCHIVE_SOURCE && o["to"] == "m3")
    );
    // without the right on archive PDFs there: not the worker, nothing made
    let mut n = archive_host(false);
    n.may = false;
    add_view(
        &n,
        "m3",
        json!({ "id": "m3", "room": "r1", "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ],
        "content": { "sha256": "ef".repeat(32), "mediaType": "message/rfc822" } }),
    );
    assert_eq!(
        err_id(&archive_job(&n, &json!({ "id": "m3" })).unwrap_err()),
        "mail.not_archiver"
    );
    assert!(n.system_orders.borrow().is_empty());
}

#[test]
fn store_archive_pdf_fills_the_open_pdf_of_a_frozen_mail() {
    let h = archive_host(true);
    let out = store_archive_pdf(&h, &json!({ "id": "k1", "status": "done", "upload": "pdf1", "tool": "archive-pdf", "toolVersion": "0.1", "pdfA": "2b", "pages": 2, "warnings": ["no cid:x"], "sha256": "ab".repeat(32) })).unwrap();
    assert_eq!(out, json!({ "mail": "m1", "archivePdf": "k1" }));
    let so = h.system_orders.borrow();
    assert_eq!(so.len(), 1);
    // two workers holding the PDF: the second finds it changed
    assert_eq!(so[0]["expectVersions"], json!({ "k1": 3 }));
    let ops = so[0]["ops"].as_array().unwrap();
    let u = ops
        .iter()
        .find(|o| o["op"] == "update" && o["id"] == "k1")
        .unwrap();
    let a = &u["types"][ARCHIVE];
    assert_eq!(a["state"], "done");
    assert_eq!(a["fromSha256"], "ab".repeat(32));
    assert_eq!(a["pages"], 2);
    assert_eq!(a["warnings"], json!(["no cid:x"]));
    assert!(
        ops.iter()
            .any(|o| o["op"] == "content" && o["id"] == "k1" && o["upload"] == "pdf1")
    );
    assert!(ops.contains(&json!({ "op": "freeze", "id": "k1" })));
    // the frozen mail is not written
    assert!(!ops.iter().any(|o| o["id"] == "m1"), "{ops:?}");
    drop(so);
    // by the mail's id, as an importer of archive PDFs knows it
    let g = archive_host(true);
    store_archive_pdf(
        &g,
        &json!({ "id": "m1", "status": "done", "upload": "pdf1" }),
    )
    .unwrap();
    assert!(sys_ops(&g).contains(&json!({ "op": "freeze", "id": "k1" })));
}

#[test]
fn store_archive_pdf_makes_a_frozen_copy_beside_an_open_mail_and_ends_its_order() {
    let h = archive_host(true);
    let out = store_archive_pdf(
        &h,
        &json!({ "id": "o1", "status": "done", "upload": "pdf1", "sha256": "ab".repeat(32) }),
    )
    .unwrap();
    assert_eq!(out, json!({ "mail": "o1", "archivePdf": "id-pdf:o1" }));
    let so = h.system_orders.borrow();
    assert_eq!(so[0]["expectVersions"], json!({ "o1": 5 }));
    let ops = so[0]["ops"].as_array().unwrap();
    let p = create(ops, "pdf:o1");
    assert_eq!(p["room"], "r1", "in the room of the mail");
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_ARCHIVE_SOURCE
        && o["from"] == "pdf:o1"
        && o["to"] == "o1"));
    assert!(ops.contains(&json!({ "op": "freeze", "id": "pdf:o1" })));
    assert!(ops.contains(&json!({ "op": "detach", "id": "o1", "type": "mail:ArchiveOrder" })));
    // the mail itself is not frozen here: the schedule does that
    assert!(!ops.contains(&json!({ "op": "freeze", "id": "o1" })));
}

#[test]
fn store_archive_pdf_needs_the_original_it_was_made_from() {
    let g = archive_host(true);
    let e = store_archive_pdf(
        &g,
        &json!({ "id": "k1", "status": "done", "upload": "pdf1", "sha256": "cd".repeat(32) }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.content_changed");
    assert!(g.system_orders.borrow().is_empty());
    // the hash is compared without case
    let c = archive_host(true);
    store_archive_pdf(
        &c,
        &json!({ "id": "k1", "status": "done", "upload": "pdf1", "sha256": "AB".repeat(32) }),
    )
    .unwrap();
}

#[test]
fn store_archive_pdf_checks_caller_work_and_file() {
    // a clerk who may write the mail holds no right on the open archive PDF
    let h = archive_host(false);
    assert_eq!(
        err_id(
            &store_archive_pdf(
                &h,
                &json!({ "id": "k1", "status": "done", "upload": "pdf1" })
            )
            .unwrap_err()
        ),
        "mail.not_archiver"
    );
    assert_eq!(
        err_id(
            &store_archive_pdf(
                &h,
                &json!({ "id": "o1", "status": "done", "upload": "pdf1" })
            )
            .unwrap_err()
        ),
        "mail.not_archiver"
    );
    let h = archive_host(true);
    for (p, want) in [
        (
            json!({ "id": "k1", "status": "failed", "upload": "pdf1" }),
            "mail.bad_params",
        ),
        (json!({ "id": "k1", "status": "done" }), "mail.bad_params"),
        (
            json!({ "id": "k1", "status": "done", "upload": "pdf1", "mediaType": "text/plain" }),
            "mail.bad_params",
        ),
        (
            json!({ "id": "k1", "status": "done", "upload": "txt1" }),
            "mail.not_a_pdf",
        ),
        (
            json!({ "id": "k1", "status": "done", "upload": " pdf1" }),
            "mail.bad_params",
        ),
    ] {
        assert_eq!(err_id(&store_archive_pdf(&h, &p).unwrap_err()), want, "{p}");
    }
    assert!(h.system_orders.borrow().is_empty());
    // a media type with parameters is a PDF still
    store_archive_pdf(&h, &json!({ "id": "k1", "status": "done", "upload": "pdf1", "mediaType": "application/pdf; version=1.7" })).unwrap();
    // a PDF made already waits for no report
    let g = archive_host(true);
    set_pdf_state(&g, json!("done"));
    assert_eq!(
        err_id(
            &store_archive_pdf(
                &g,
                &json!({ "id": "k1", "status": "done", "upload": "pdf1" })
            )
            .unwrap_err()
        ),
        "mail.not_waiting"
    );
}

#[test]
fn store_archive_pdf_takes_pages_from_metrics_and_drops_odd_ones() {
    let h = archive_host(true);
    store_archive_pdf(&h, &json!({ "id": "o1", "status": "done", "upload": "pdf1", "metrics": { "pages": 4, "bytes": 1200 } })).unwrap();
    assert_eq!(create(&sys_ops(&h), "pdf:o1")["types"][ARCHIVE]["pages"], 4);
    let g = archive_host(true);
    store_archive_pdf(&g, &json!({ "id": "o1", "status": "done", "upload": "pdf1", "pages": 1.5, "metrics": { "pages": 99_999_999_999u64 } })).unwrap();
    assert!(
        create(&sys_ops(&g), "pdf:o1")["types"][ARCHIVE]
            .get("pages")
            .is_none()
    );
}

#[test]
fn store_archive_pdf_names_an_old_kernel() {
    let mut h = archive_host(true);
    h.fail_system_order = Some(error(
        "upload.not_found",
        "no such upload",
        json!({ "id": "pdf1" }),
    ));
    let e = store_archive_pdf(
        &h,
        &json!({ "id": "k1", "status": "done", "upload": "pdf1" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.kernel_too_old");
    // an upload gone meanwhile keeps the kernel's error
    let mut g = archive_host(true);
    g.fail_system_order = Some(error(
        "upload.not_found",
        "no such upload",
        json!({ "id": "pdf1" }),
    ));
    g.uploads_gone = true;
    let e = store_archive_pdf(
        &g,
        &json!({ "id": "k1", "status": "done", "upload": "pdf1" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "upload.not_found");
    // the second of two workers: the kernel's conflict passes unchanged
    let mut c = archive_host(true);
    c.fail_system_order = Some(error("version.changed", "changed", json!({ "id": "k1" })));
    let e = store_archive_pdf(
        &c,
        &json!({ "id": "k1", "status": "done", "upload": "pdf1" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
}

#[test]
fn store_archive_pdf_takes_a_pdf_too_large_to_read_unread() {
    let h = archive_host(true);
    let out = store_archive_pdf(
        &h,
        &json!({ "id": "o1", "status": "done", "upload": "huge" }),
    )
    .unwrap();
    assert_eq!(out["archivePdf"], "id-pdf:o1");
    assert!(
        sys_ops(&h)
            .iter()
            .any(|o| o["op"] == "content" && o["id"] == "pdf:o1" && o["upload"] == "huge")
    );
    // an old kernel refusing the carrier the large upload is still named
    let mut g = archive_host(true);
    g.fail_system_order = Some(error(
        "upload.not_found",
        "no such upload",
        json!({ "id": "huge" }),
    ));
    let e = store_archive_pdf(
        &g,
        &json!({ "id": "k1", "status": "done", "upload": "huge" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.kernel_too_old");
}

#[test]
fn a_repeated_store_finds_no_work() {
    // the first store detached the order: the mail carries none
    let h = archive_host(true);
    {
        let mut v = h.views.borrow_mut();
        let o = &mut v.iter_mut().find(|(i, _)| i == "o1").unwrap().1;
        o["parts"].as_array_mut().unwrap().pop();
    }
    assert_eq!(
        err_id(
            &store_archive_pdf(
                &h,
                &json!({ "id": "o1", "status": "done", "upload": "pdf1" })
            )
            .unwrap_err()
        ),
        "mail.not_waiting"
    );
}

#[test]
fn archive_pdfs_point_to_one_mail_and_tasks_are_the_modules() {
    let h = Fake::new();
    add_view(
        &h,
        "p1",
        json!({ "id": "p1", "parts": [], "references": { "source": ["m1"] } }),
    );
    add_view(
        &h,
        "p2",
        json!({ "id": "p2", "parts": [], "references": { "source": ["m1"], "mail": ["m1"] } }),
    );
    add_view(
        &h,
        "p3",
        json!({ "id": "p3", "parts": [], "references": {} }),
    );
    add_view(
        &h,
        "p4",
        json!({ "id": "p4", "parts": [], "references": { "mail": ["m1"] } }),
    );
    let check =
        |id: &str| check_archive_pdf(&h, &json!({ "phase": "commit", "on": "create", "id": id }));
    assert!(check("p1").is_ok());
    assert!(check("p4").is_ok(), "an archive PDF of an earlier version");
    assert_eq!(err_id(&check("p2").unwrap_err()), "mail.bad_archive_ref");
    let e = check("p3").unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_archive_ref");
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 422);
    // tasks and sources: only the carrier writes them
    let mut m = Fake::new();
    for on in ["create", "update", "delete"] {
        assert_eq!(
            err_id(
                &check_module_only(
                    &m,
                    &json!({ "phase": "before", "on": on, "type": ARCHIVE_TASK, "id": "k1" })
                )
                .unwrap_err()
            ),
            "mail.module_only"
        );
    }
    m.system = true;
    assert!(
        check_module_only(
            &m,
            &json!({ "phase": "before", "on": "update", "type": SOURCE, "id": "s1" })
        )
        .is_ok()
    );
}

fn attachment_view(h: &Fake) {
    add_view(
        h,
        "att1",
        json!({ "id": "att1", "parts": [ { "type": ATTACHMENT, "attributes": {} } ], "content": { "filename": "offer.pdf", "mediaType": "application/pdf" } }),
    );
}

fn sent_text(h: &Fake) -> String {
    let ops = sys_ops(h);
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "d1")
        .unwrap();
    String::from_utf8(h.upload(c["upload"].as_str().unwrap()).unwrap()).unwrap()
}

#[test]
fn long_headers_are_folded() {
    let to: Vec<String> = (0..100)
        .map(|i| format!("recipient.number.{i}@example.com"))
        .collect();
    let refs: Vec<String> = (0..40)
        .map(|i| format!("message-{i}.abcdef@example.org"))
        .collect();
    let subject = format!("{} {}", "word ".repeat(300), "x".repeat(1500));
    let eml = crate::send::build_message(&crate::send::Outgoing {
        bcc: &[],
        extra: &[],
        write_bcc: false,
        frame: None,
        from: "office@example.org",
        from_name: None,
        reply_to: &[],
        to: &to,
        cc: &[],
        subject: &subject,
        date: Utc.with_ymd_and_hms(2026, 11, 29, 18, 0, 0).unwrap(),
        message_id: "i3cm.1@example.org",
        in_reply_to: None,
        references: &refs,
        body: "Hi",
        files: &[],
    })
    .unwrap()
    .eml;
    let text = String::from_utf8(eml.clone()).unwrap();
    assert!(
        text.split("\r\n").all(|l| l.len() <= 998),
        "no line above 998"
    );
    let head = text.split("\r\n\r\n").next().unwrap();
    // the unbreakable word of the subject goes as encoded words: no header line is longer than a folded one
    let long: Vec<&str> = head.split("\r\n").filter(|l| l.len() > 78).collect();
    assert!(long.is_empty(), "{long:?}");
    let parsed = crate::parse::parse(&eml, None).unwrap();
    assert_eq!(
        parsed.mail.header.to.len(),
        100,
        "all recipients survive folding"
    );
    assert_eq!(parsed.mail.header.references.len(), 40);
}

#[test]
fn bcc_only_says_undisclosed_recipients() {
    let eml = crate::send::build_message(&crate::send::Outgoing {
        bcc: &["eve@example.com".into()],
        extra: &[],
        write_bcc: false,
        frame: None,
        from: "office@example.org",
        from_name: None,
        reply_to: &[],
        to: &[],
        cc: &[],
        subject: "Hi",
        date: Utc.with_ymd_and_hms(2026, 11, 29, 18, 0, 0).unwrap(),
        message_id: "i3cm.1@example.org",
        in_reply_to: None,
        references: &[],
        body: "Hi",
        files: &[
            File {
                name: "a.pdf".into(),
                media_type: Some("application/pdf; name=a.pdf".into()),
                data: vec![1],
            },
            File {
                name: "b".into(),
                media_type: Some("text/\"x".into()),
                data: vec![1],
            },
        ],
    })
    .unwrap()
    .eml;
    let text = String::from_utf8(eml).unwrap();
    assert!(text.contains("To: undisclosed-recipients:;\r\n"), "{text}");
    assert!(
        text.contains("Content-Type: application/pdf\r\n"),
        "parameters dropped"
    );
    assert!(
        text.contains("Content-Type: application/octet-stream\r\n"),
        "a broken media type is replaced"
    );
}

#[test]
fn send_refuses_edited_bad_recipients() {
    let h = sending_host();
    let mut v = draft_view("draft");
    v["parts"][0]["attributes"]["to"] = json!(["Anna <anna@example.org>", "bob@example.com"]);
    add_view(&h, "d1", v);
    let e: Value = serde_json::from_str(&send(&h, &json!({ "id": "d1" })).unwrap_err()).unwrap();
    assert_eq!(e["error_id"], "mail.bad_params");
    assert_eq!(e["params"]["address"], "Anna <anna@example.org>", "{e}");
    let g = sending_host();
    let mut v = draft_view("draft");
    v["parts"][0]["attributes"]["to"] = json!(
        (0..101)
            .map(|i| format!("r{i}@example.com"))
            .collect::<Vec<_>>()
    );
    add_view(&g, "d1", v);
    assert_eq!(
        err_id(&send(&g, &json!({ "id": "d1" })).unwrap_err()),
        "mail.bad_params"
    );
    assert!(h.orders.borrow().is_empty() && g.orders.borrow().is_empty());
}

#[test]
fn send_takes_the_subject_from_the_title() {
    let h = sending_host();
    let mut v = draft_view("draft");
    v["parts"][0]["attributes"]["title"] = json!("Changed offer");
    add_view(&h, "d1", v);
    attachment_view(&h);
    send(&h, &json!({ "id": "d1" })).unwrap();
    assert!(sent_text(&h).contains("Subject: Changed offer\r\n"));
    // the placeholder of a draft without subject is no subject
    let g = sending_host();
    let mut v = draft_view("draft");
    v["parts"][0]["attributes"]["title"] = json!("(no subject)");
    add_view(&g, "d1", v);
    attachment_view(&g);
    send(&g, &json!({ "id": "d1" })).unwrap();
    assert!(sent_text(&g).contains("Subject: Offer\r\n"));
}

#[test]
fn resend_starts_a_new_sending() {
    let h = sending_host();
    let mut v = draft_view("failed");
    let a = &mut v["parts"][0]["attributes"];
    a["sendAttempts"] = json!(4);
    a["retryAfter"] = json!("2026-11-29T18:50:00Z");
    a["sendError"] = json!("550 no such user");
    a["sender"] = json!("old@example.org");
    v["texts"] = json!([TEXT_MD, TEXT_TXT]);
    add_view(&h, "d1", v);
    attachment_view(&h);
    send(&h, &json!({ "id": "d1" })).unwrap();
    let ops = sys_ops(&h);
    let m = &ops.iter().find(|o| o["op"] == "update").unwrap()["types"][MAIL];
    assert!(m["sendAttempts"].is_null(), "the old counter cleared");
    assert!(attach_of(&ops, "d1", crate::order::SEND_ORDER).is_some());
    assert!(m["retryAfter"].is_null() && m["sendError"].is_null() && m["smtpResponse"].is_null());
    assert!(
        m.as_object().unwrap().contains_key("retryAfter"),
        "cleared, not left out"
    );
    // an address in `sender` is no display name
    assert!(sent_text(&h).contains("From: office@example.org\r\n"));
}

#[test]
fn sent_waits_from_now_and_expects_the_version_read() {
    let mut h = sending_host();
    h.may = true;
    let mut v = draft_view("queued");
    v["_version"] = json!(7);
    add_view(&h, "d1", v);
    sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "at": "2030-01-01T00:00:00Z" }),
    )
    .unwrap();
    let so = h.system_orders.borrow();
    assert_eq!(so[0]["expectVersions"]["d1"], 7);
    assert_eq!(
        so[0]["ops"][0]["types"][MAIL]["retryAfter"], "2026-11-29T18:05:00Z",
        "from now, not from at"
    );
}

#[test]
fn send_job_takes_the_envelope_fixed_by_send() {
    let mut h = sending_host();
    h.may = true;
    let mut v = draft_view("draft");
    place(&mut v);
    v["parts"][0]["attributes"]["recipients"] = json!(["bob@example.com"]);
    v["parts"][0]["attributes"]["to"] = json!(["bob@example.com", "eve@example.com"]);
    add_view(&h, "d1", v);
    h.contents.push(("d1".into(), b"x".to_vec()));
    assert_eq!(
        send_job(&h, &json!({ "id": "d1" })).unwrap()["rcpt"],
        json!(["bob@example.com"])
    );
}

#[test]
fn resend_without_text_ends_the_old_texts() {
    let mut h = sending_host();
    h.texts.clear();
    let mut v = draft_view("failed");
    v["texts"] = json!([TEXT_TXT, TEXT_HTML, "dms:mdplain"]);
    v["references"]["attachments"] = json!([]);
    add_view(&h, "d1", v);
    send(&h, &json!({ "id": "d1" })).unwrap();
    let ops = sys_ops(&h);
    let ended: Vec<&Value> = ops
        .iter()
        .filter(|o| o["op"] == "text" && o["content"].is_null())
        .collect();
    // the message's own texts; the searchable text belongs to dms
    assert!(
        ended.iter().all(|o| o["textType"] != "dms:mdplain"),
        "{ops:?}"
    );
    assert!(
        ended.iter().any(|o| o["textType"] == TEXT_TXT)
            || ended.iter().any(|o| o["textType"] == TEXT_HTML)
    );
}

#[test]
fn media_types_of_attachments() {
    let subject = format!("Grüße {}", "lang ".repeat(30));
    let eml = crate::send::build_message(&crate::send::Outgoing {
        bcc: &[],
        extra: &[],
        write_bcc: false,
        frame: None,
        from: "office@example.org",
        from_name: Some("Bärbel Office"),
        reply_to: &[],
        to: &["bob@example.com".into()],
        cc: &[],
        subject: &subject,
        date: Utc.with_ymd_and_hms(2026, 11, 29, 18, 0, 0).unwrap(),
        message_id: "i3cm.1@example.org",
        in_reply_to: None,
        references: &[],
        body: "Hi",
        files: &[
            File {
                name: "fwd.eml".into(),
                media_type: Some("message/rfc822".into()),
                data: vec![1],
            },
            File {
                name: "a.txt".into(),
                media_type: Some("Text/Plain; format=flowed; charset=\"iso-8859-1\"".into()),
                data: vec![1],
            },
            File {
                name: "b".into(),
                media_type: Some("a/b/c".into()),
                data: vec![1],
            },
        ],
    })
    .unwrap()
    .eml;
    let text = String::from_utf8(eml.clone()).unwrap();
    assert!(!text.contains("message/rfc822"), "no base64 message part");
    assert!(
        text.contains("Content-Type: text/plain; charset=iso-8859-1\r\n"),
        "{text}"
    );
    assert_eq!(
        text.matches("Content-Type: application/octet-stream\r\n")
            .count(),
        2
    );
    let parsed = crate::parse::parse(&eml, None).unwrap();
    assert_eq!(
        parsed.mail.header.subject.as_deref().map(str::trim_end),
        Some(subject.trim_end()),
        "folded subject comes back"
    );
    assert_eq!(
        parsed.mail.header.sender().as_deref(),
        Some("Bärbel Office")
    );
}

#[test]
fn compose_ids_keep_bcc_out() {
    let mut h = sending_host();
    h.may = true;
    let a = compose(
        &h,
        &json!({ "mailbox": "mb1", "bcc": ["a@example.com"], "subject": "Hi", "markdown": "x" }),
    )
    .unwrap();
    let b = compose(
        &h,
        &json!({ "mailbox": "mb1", "bcc": ["b@example.com"], "subject": "Hi", "markdown": "x" }),
    )
    .unwrap();
    // the fake clock stands still: equal ids show that Bcc does not reach the id
    assert_eq!(a["messageId"], b["messageId"]);
}

// ---------------------------------------------------------------- TNEF

fn tnef_host(may: bool) -> Fake {
    let mut h = Fake::with_uploads(&[("u1", b"PDF bytes"), ("u2", b"XLSX bytes")]);
    h.may = may;
    add_view(
        &h,
        "t1",
        json!({ "id": "t1", "room": "r1", "_version": 4,
        "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } }, { "type": DOCUMENT, "attributes": { "title": "winmail.dat", "documentDate": "2026-12-01" } }, { "type": "mail:TnefOrder", "attributes": { "since": "2026-12-01T00:00:00Z" } } ],
        "content": { "sha256": "cd".repeat(32), "mediaType": "application/ms-tnef", "filename": "winmail.dat" },
        "references": { "mail": ["m1"], "tnefParts": ["p0"] } }),
    );
    add_view(
        &h,
        "p0",
        json!({ "id": "p0", "room": "r1", "parts": [ { "type": ATTACHMENT, "attributes": { "title": "a.pdf", "inline": false, "tnefDepth": 1 } } ],
        "content": { "sha256": "11".repeat(32), "mediaType": "application/pdf", "filename": "a.pdf" } }),
    );
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "room": "r1", "_version": 7, "parts": [ { "type": MAIL, "attributes": { "subject": "Hi", "contentHash": "mailv2:ab" } } ],
        "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" } }),
    );
    // the TNEF worker holds the marker in its work room only, not at the mail
    h.grants
        .push(("m1".into(), "create@mail:Report".into(), false));
    h
}

fn tnef_part(upload: &str, name: &str, sha: &str) -> Value {
    json!({ "upload": upload, "filename": name, "mediaType": "application/pdf", "size": 9, "sha256": sha })
}

#[test]
fn tnef_job_names_the_tnef() {
    let h = tnef_host(false);
    let job = tnef_job(&h, &json!({ "id": "t1" })).unwrap();
    assert_eq!(
        job,
        json!({ "worker": "tnef", "task": {}, "inputs": [ { "name": "tnef", "object": "t1", "sha256": "cd".repeat(32) } ] })
    );
    assert_eq!(
        err_id(&tnef_job(&h, &json!({ "id": "p0" })).unwrap_err()),
        "mail.not_tnef"
    );
    add_view(
        &h,
        "t9",
        json!({ "id": "t9", "parts": [ { "type": ATTACHMENT, "attributes": { "title": "Winmail.dat", "tnefStatus": "skipped" } } ], "content": { "sha256": "cd".repeat(32), "mediaType": "application/octet-stream" } }),
    );
    assert_eq!(
        err_id(&tnef_job(&h, &json!({ "id": "t9" })).unwrap_err()),
        "mail.not_waiting"
    );
}

#[test]
fn add_tnef_parts_stores_new_parts_once() {
    let h = tnef_host(true);
    let params = json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "outcome": "ok",
        "parts": [ tnef_part("u1", "a.pdf", &"11".repeat(32)), tnef_part("u2", "b.xlsx", &"22".repeat(32)), tnef_part("u3", "b.xlsx", &"22".repeat(32)) ] });
    let out = add_tnef_parts(&h, &params).unwrap();
    assert_eq!(
        out["skipped"], 2,
        "the part there already and the repeated one"
    );
    assert_eq!(out["parts"], json!(["id-t2"]));
    assert!(h.orders.borrow().is_empty(), "written as the carrier only");
    let so = h.system_orders.borrow();
    let ops = so[0]["ops"].as_array().unwrap();
    assert_eq!(
        so[0]["expectVersions"],
        json!({ "t1": 4, "m1": 7 }),
        "parts link to the mail: its version is expected too"
    );
    let a = &create(ops, "t2")["types"][ATTACHMENT];
    assert_eq!(a["title"], "b.xlsx");
    assert_eq!(a["tnefDepth"], 1);
    assert_eq!(a["inline"], false);
    assert_eq!(a["documentDate"], "2026-12-01");
    assert!(
        a.get("contentHash").is_none(),
        "no hash taken from the worker's word"
    );
    assert_eq!(create(ops, "t2")["room"], "r1");
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_ATTACHMENT
        && o["from"] == "t2"
        && o["to"] == "m1"));
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_FROM_TNEF
        && o["from"] == "t2"
        && o["to"] == "t1"));
    assert!(ops.iter().any(|o| o["op"] == "content"
        && o["id"] == "t2"
        && o["upload"] == "u2"
        && o["filename"] == "b.xlsx"));
    let u = &ops.iter().find(|o| o["op"] == "update").unwrap()["types"][ATTACHMENT];
    assert_eq!(u["tnefStatus"], "ok");
    assert_eq!(u["tnefTries"], Value::Null);
    assert_eq!(u["tnefFromSha256"], "cd".repeat(32));
}

#[test]
fn add_tnef_parts_puts_the_body_on_a_mail_without_one() {
    let h = tnef_host(true);
    let params = json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "outcome": "partial", "note": "one part unreadable", "parts": [], "body": { "md": "# Hello\n\nThe **body**." } });
    let out = add_tnef_parts(&h, &params).unwrap();
    assert_eq!(out["bodyToMail"], true);
    let so = h.system_orders.borrow();
    assert_eq!(
        so[0]["expectVersions"],
        json!({ "t1": 4, "m1": 7 }),
        "the mail's body is written once"
    );
    let ops = so[0]["ops"].as_array().unwrap();
    assert!(
        ops.iter()
            .any(|o| o["op"] == "text" && o["id"] == "t1" && o["textType"] == TEXT_MD)
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "text" && o["id"] == "m1" && o["textType"] == TEXT_MD)
    );
    let u = &ops.iter().find(|o| o["op"] == "update").unwrap()["types"][ATTACHMENT];
    assert_eq!(u["tnefStatus"], "partial");
    assert_eq!(u["tnefNote"], "one part unreadable");
    drop(so);
    // a mail with a body of its own keeps it
    let mut g = tnef_host(true);
    g.texts
        .push(("m1".into(), TEXT_TXT.into(), "plain body".into()));
    let out = add_tnef_parts(&g, &params).unwrap();
    assert_eq!(out["bodyToMail"], false);
    let so = g.system_orders.borrow();
    assert!(
        !so[0]["ops"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["op"] == "text" && o["id"] == "m1")
    );
}

#[test]
fn add_tnef_parts_checks_caller_content_and_params() {
    let ok = |extra: Value| {
        let mut p = json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "outcome": "ok", "parts": [] });
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    assert_eq!(
        err_id(&add_tnef_parts(&tnef_host(false), &ok(json!({}))).unwrap_err()),
        "mail.not_tnef_worker"
    );
    let h = tnef_host(true);
    assert_eq!(
        err_id(&add_tnef_parts(&h, &ok(json!({ "sha256": "ef".repeat(32) }))).unwrap_err()),
        "mail.content_changed"
    );
    assert_eq!(
        err_id(&add_tnef_parts(&h, &ok(json!({ "outcome": "done" }))).unwrap_err()),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(&add_tnef_parts(&h, &ok(json!({ "status": "failed" }))).unwrap_err()),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(
            &add_tnef_parts(
                &h,
                &ok(json!({ "parts": [ { "upload": "u1", "filename": "x" } ] }))
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    let many: Vec<Value> = (0..101)
        .map(|i| tnef_part("u1", &format!("f{i}"), &"11".repeat(32)))
        .collect();
    assert_eq!(
        err_id(&add_tnef_parts(&h, &ok(json!({ "parts": many }))).unwrap_err()),
        "mail.too_many_parts"
    );
    assert_eq!(
        err_id(&add_tnef_parts(&h, &ok(json!({ "id": "p0" }))).unwrap_err()),
        "mail.not_tnef"
    );
    assert!(h.system_orders.borrow().is_empty());
    // done or too deep: not waiting
    add_view(
        &h,
        "t2",
        json!({ "id": "t2", "parts": [ { "type": ATTACHMENT, "attributes": { "title": "x.tnef", "tnefStatus": "ok" } } ], "content": { "sha256": "cd".repeat(32), "mediaType": "application/vnd.ms-tnef" }, "references": { "mail": ["m1"] } }),
    );
    add_view(
        &h,
        "t3",
        json!({ "id": "t3", "parts": [ { "type": ATTACHMENT, "attributes": { "title": "x.tnef", "tnefDepth": 2 } } ], "content": { "sha256": "cd".repeat(32), "mediaType": "application/vnd.ms-tnef" }, "references": { "mail": ["m1"] } }),
    );
    assert_eq!(
        err_id(&add_tnef_parts(&h, &ok(json!({ "id": "t2" }))).unwrap_err()),
        "mail.not_waiting"
    );
    assert_eq!(
        err_id(&add_tnef_parts(&h, &ok(json!({ "id": "t3" }))).unwrap_err()),
        "mail.not_waiting"
    );
    // winmail.dat sent as octet-stream counts as TNEF
    add_view(
        &h,
        "t4",
        json!({ "id": "t4", "room": "r1", "parts": [ { "type": ATTACHMENT, "attributes": {} }, { "type": DOCUMENT, "attributes": { "title": "winmail.dat" } }, { "type": "mail:TnefOrder", "attributes": {} } ], "content": { "sha256": "cd".repeat(32), "mediaType": "application/octet-stream" }, "references": { "mail": ["m1"] } }),
    );
    add_tnef_parts(
        &h,
        &ok(json!({ "id": "t4", "outcome": "skipped", "note": "tnef.invalid" })),
    )
    .unwrap();
}

#[test]
fn add_tnef_parts_keeps_or_ends_the_order_and_attaches_the_archive_order() {
    let p = |extra: Value| {
        let mut p = json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "outcome": "partial", "parts": [] });
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    // a partial report without progress (no new part, no new body) is refused: the worker reports
    // that attempt to the kernel, which counts
    let h = tnef_host(true);
    let e = add_tnef_parts(&h, &p(json!({}))).unwrap_err();
    assert_eq!(err_id(&e), "mail.no_progress");
    assert_eq!(crate::status("mail.no_progress"), 409);
    assert!(h.system_orders.borrow().is_empty());
    // a partial report with a new body keeps the order
    let out = add_tnef_parts(&h, &p(json!({ "body": { "md": "the RTF body" } }))).unwrap();
    assert_eq!(out["inboxDone"], false);
    let ops = sys_ops(&h);
    assert!(!ops.iter().any(|o| o["op"] == "detach"));
    let u = &ops.iter().find(|o| o["op"] == "update").unwrap()["types"][ATTACHMENT];
    assert!(u.get("tnefTries").is_none_or(Value::is_null));
    // the same body again is no progress
    let mut b = tnef_host(true);
    b.texts
        .push(("t1".into(), crate::TEXT_MD.into(), "the RTF body".into()));
    assert_eq!(
        err_id(&add_tnef_parts(&b, &p(json!({ "body": { "md": "the RTF body" } }))).unwrap_err()),
        "mail.no_progress"
    );
    // the same upload twice
    let two = json!([
        tnef_part("u1", "x.pdf", &"33".repeat(32)),
        tnef_part("u1", "y.pdf", &"44".repeat(32))
    ]);
    assert_eq!(
        err_id(&add_tnef_parts(&h, &p(json!({ "parts": two }))).unwrap_err()),
        "mail.bad_params"
    );
    // a draft's TNEF is not unpacked
    let d = tnef_host(true);
    d.views.borrow_mut().retain(|(i, _)| i != "m1");
    add_view(
        &d,
        "m1",
        json!({ "id": "m1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft" } } ] }),
    );
    assert_eq!(
        err_id(&add_tnef_parts(&d, &p(json!({}))).unwrap_err()),
        "mail.not_waiting"
    );
    // the last report on the mail's only TNEF attachment: the order is detached and the mail gets
    // its archive order, in one order; nothing freezes (the schedule does, later)
    let r = tnef_host(true);
    set_view(&r, "m1", &["_version"], json!(9));
    let out = add_tnef_parts(
        &r,
        &p(json!({ "outcome": "ok", "parts": [ tnef_part("u2", "b.xlsx", &"22".repeat(32)) ] })),
    )
    .unwrap();
    assert_eq!(out["frozen"], false);
    assert_eq!(out["inboxDone"], true);
    let so = r.system_orders.borrow();
    assert_eq!(so.len(), 1);
    let ops = so[0]["ops"].as_array().unwrap();
    assert!(ops.iter().any(|o| o["op"] == "create" && o["ref"] == "t1"));
    assert!(
        ops.iter()
            .any(|o| o["op"] == "detach" && o["id"] == "t1" && o["type"] == "mail:TnefOrder")
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "attach" && o["id"] == "m1" && o["type"] == "mail:ArchiveOrder")
    );
    assert!(!ops.iter().any(|o| o["op"] == "freeze"));
    drop(so);
    // partial with a new part: the attachment waits further, no archive order
    let w = tnef_host(true);
    let out = add_tnef_parts(
        &w,
        &p(json!({ "parts": [ tnef_part("u2", "b.xlsx", &"22".repeat(32)) ] })),
    )
    .unwrap();
    assert_eq!(out["inboxDone"], false);
    assert!(
        !sys_ops(&w)
            .iter()
            .any(|o| o["op"] == "attach" || o["op"] == "detach")
    );
    // a TNEF part of the TNEF attachment gets an order of its own
    let n = tnef_host(true);
    let mut inner = tnef_part("u2", "winmail.dat", &"22".repeat(32));
    inner["mediaType"] = json!("application/ms-tnef");
    let out = add_tnef_parts(&n, &p(json!({ "outcome": "ok", "parts": [inner] }))).unwrap();
    assert_eq!(out["inboxDone"], false);
    let ops = sys_ops(&n);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "attach" && o["id"] == "t1" && o["type"] == "mail:TnefOrder")
    );
    assert!(!ops.iter().any(|o| o["type"] == "mail:ArchiveOrder"));
    // another TNEF attachment of the mail still waits: no archive order
    let o = tnef_host(true);
    set_view(
        &o,
        "m1",
        &["references"],
        json!({ "attachments": ["t1", "t2"] }),
    );
    add_view(
        &o,
        "t2",
        json!({ "id": "t2", "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } }, { "type": DOCUMENT, "attributes": { "title": "winmail.dat" } }, { "type": "mail:TnefOrder", "attributes": {} } ],
        "content": { "mediaType": "application/vnd.ms-tnef" }, "references": { "mail": ["m1"] } }),
    );
    let out = add_tnef_parts(&o, &p(json!({ "outcome": "skipped" }))).unwrap();
    assert_eq!(out["inboxDone"], false);
    assert!(!sys_ops(&o).iter().any(|o| o["type"] == "mail:ArchiveOrder"));
}

fn tnef_order(h: &Fake) -> Vec<Value> {
    h.system_orders.borrow()[0]["ops"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn add_tnef_parts_names_types_and_depth() {
    let h = tnef_host(true);
    h.uploads.as_ref().unwrap().borrow_mut().extend([
        ("u3".to_string(), b"C".to_vec()),
        ("u4".to_string(), b"D".to_vec()),
    ]);
    h.views.borrow_mut().retain(|(i, _)| i != "t1");
    add_view(
        &h,
        "t1",
        json!({ "id": "t1", "room": "r1", "_version": 4,
        "parts": [ { "type": ATTACHMENT, "attributes": { "tnefDepth": 1 } }, { "type": DOCUMENT, "attributes": { "title": "winmail.dat" } }, { "type": "mail:TnefOrder", "attributes": {} } ],
        "content": { "sha256": "cd".repeat(32), "mediaType": "application/x-tnef" }, "references": { "mail": ["m1"], "tnefParts": ["p0"] } }),
    );
    let out = add_tnef_parts(&h, &json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "parts": [
        { "upload": "u1", "filename": "a.pdf", "mediaType": "Application/PDF; name=a.pdf", "sha256": "22".repeat(32) },
        { "upload": "u2", "filename": "invoice\u{202E}fdp.exe", "sha256": "33".repeat(32) },
        { "upload": "u3", "filename": "", "sha256": "44".repeat(32) } ] })).unwrap();
    assert_eq!(out["parts"].as_array().unwrap().len(), 3);
    let ops = tnef_order(&h);
    let contents: Vec<&Value> = ops.iter().filter(|o| o["op"] == "content").collect();
    assert_eq!(
        contents[0]["filename"], "a_2.pdf",
        "a.pdf is taken by an earlier part with other bytes"
    );
    assert_eq!(contents[0]["mediaType"], "application/pdf");
    assert_eq!(contents[1]["filename"], "invoicefdp.exe");
    assert_eq!(contents[1]["mediaType"], "application/octet-stream");
    assert_eq!(contents[2]["filename"], "part-44444444");
    let made = ops.iter().find(|o| o["op"] == "create").unwrap();
    assert_eq!(made["types"][ATTACHMENT]["tnefDepth"], 2);
    assert_eq!(made["types"][ATTACHMENT]["title"], "a_2.pdf");
    // the same call again: a_2.pdf stands for a.pdf, nothing new
    h.views.borrow_mut().retain(|(i, _)| i != "t1");
    add_view(
        &h,
        "t1",
        json!({ "id": "t1", "room": "r1", "_version": 5,
        "parts": [ { "type": ATTACHMENT, "attributes": { "tnefDepth": 1, "tnefStatus": "partial" } }, { "type": "mail:TnefOrder", "attributes": {} } ],
        "content": { "sha256": "cd".repeat(32), "mediaType": "application/x-tnef" }, "references": { "mail": ["m1"], "tnefParts": ["p0", "q1"] } }),
    );
    add_view(
        &h,
        "q1",
        json!({ "id": "q1", "parts": [], "content": { "sha256": "22".repeat(32), "filename": "a_2.pdf" } }),
    );
    let again = add_tnef_parts(&h, &json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "outcome": "ok", "parts": [ { "upload": "u4", "filename": "a.pdf", "sha256": "22".repeat(32) } ] })).unwrap();
    assert_eq!(again["skipped"], 1);
    // as partial, the same call stores nothing new: no progress
    let e = add_tnef_parts(&h, &json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "outcome": "partial", "parts": [ { "upload": "u4", "filename": "a.pdf", "sha256": "22".repeat(32) } ] })).unwrap_err();
    assert_eq!(err_id(&e), "mail.no_progress");
}

#[test]
fn add_tnef_parts_stops_at_the_mail_limit() {
    let h = tnef_host(true);
    h.views.borrow_mut().retain(|(i, _)| i != "m1");
    let many: Vec<String> = (0..99).map(|i| format!("x{i}")).collect();
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "room": "r1", "_version": 7, "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "attachments": many } }),
    );
    let out = add_tnef_parts(&h, &json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "outcome": "partial",
        "parts": [ tnef_part("u1", "b.pdf", &"22".repeat(32)), tnef_part("u2", "c.pdf", &"33".repeat(32)) ] })).unwrap();
    assert_eq!(
        (
            out["parts"].as_array().unwrap().len(),
            out["dropped"].clone(),
            out["outcome"].clone()
        ),
        (1, json!(1), json!("ok"))
    );
    let u = tnef_order(&h)
        .into_iter()
        .find(|o| o["op"] == "update" && o["id"] == "t1")
        .unwrap();
    assert!(
        u["types"][ATTACHMENT]["tnefNote"]
            .as_str()
            .unwrap()
            .contains("1 parts not stored")
    );
    // a list the kernel cut: nothing can be added
    let g = tnef_host(true);
    g.views.borrow_mut().retain(|(i, _)| i != "t1");
    add_view(
        &g,
        "t1",
        json!({ "id": "t1", "room": "r1", "_version": 4, "parts": [ { "type": ATTACHMENT, "attributes": {} }, { "type": "mail:TnefOrder", "attributes": {} } ],
        "content": { "sha256": "cd".repeat(32), "mediaType": "application/ms-tnef" }, "references": { "mail": ["m1"], "tnefParts": [] }, "referencesTruncated": ["tnefParts"] }),
    );
    assert_eq!(add_tnef_parts(&g, &json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "parts": [ tnef_part("u1", "b.pdf", &"22".repeat(32)) ] })).unwrap()["dropped"], 1);
}

#[test]
fn add_tnef_parts_body_cases_and_non_tnef_with_mail() {
    // the mail has an HTML body: the RTF body stays at the attachment
    let mut h = tnef_host(true);
    h.texts
        .push(("m1".into(), TEXT_HTML.into(), "<p>Hi</p>".into()));
    let out = add_tnef_parts(&h, &json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "parts": [], "body": { "md": "x".repeat(MAX_BODY_TEST + 10) } })).unwrap();
    assert_eq!(out["bodyToMail"], false);
    let ops = tnef_order(&h);
    let texts: Vec<&Value> = ops.iter().filter(|o| o["op"] == "text").collect();
    assert!(texts.iter().all(|o| o["id"] == "t1"));
    assert!(
        texts.iter().any(|o| o["content"]
            .as_str()
            .is_some_and(|c| c.len() == MAX_BODY_TEST)),
        "the body is cut at 4 MiB"
    );
    // a mail without a body gets the body, with its archive order
    let g = tnef_host(true);
    let out = add_tnef_parts(&g, &json!({ "id": "t1", "status": "done", "sha256": "cd".repeat(32), "parts": [], "body": { "md": "# Hi" } })).unwrap();
    assert_eq!(
        (out["bodyToMail"].clone(), out["inboxDone"].clone()),
        (json!(true), json!(true))
    );
    // a PDF attachment of a mail is not TNEF
    let p = tnef_host(true);
    add_view(
        &p,
        "pdf",
        json!({ "id": "pdf", "room": "r1", "parts": [ { "type": ATTACHMENT, "attributes": {} }, { "type": DOCUMENT, "attributes": { "title": "a.pdf" } } ], "content": { "sha256": "11".repeat(32), "mediaType": "application/pdf" }, "references": { "mail": ["m1"] } }),
    );
    assert_eq!(
        err_id(
            &add_tnef_parts(
                &p,
                &json!({ "id": "pdf", "status": "done", "sha256": "11".repeat(32), "parts": [] })
            )
            .unwrap_err()
        ),
        "mail.not_tnef"
    );
    assert_eq!(
        err_id(&tnef_job(&p, &json!({ "id": "pdf" })).unwrap_err()),
        "mail.not_tnef"
    );
}

const MAX_BODY_TEST: usize = 4 * 1024 * 1024;

#[test]
fn check_attachment_guards_the_worker() {
    let mut h = tnef_host(true);
    h.grants
        .push(("m1".into(), "write@mail:Mail".into(), false));
    let upd = |attrs: Value| json!({ "phase": "before", "on": "update", "id": "t1", "op": { "op": "update", "id": "t1", "types": { ATTACHMENT: attrs } } });
    assert_eq!(
        err_id(&check_attachment(&h, &upd(json!({ "tnefTries": null }))).unwrap_err()),
        "mail.tnef_fields"
    );
    assert_eq!(
        err_id(&check_attachment(&h, &upd(json!({ "tnefDepth": 0 }))).unwrap_err()),
        "mail.tnef_fields"
    );
    assert!(check_attachment(&h, &upd(json!({ "inline": true }))).is_ok());
    let commit = |on: &str, reference: &str, id: &str| {
        let t = json!({ "phase": "commit", "on": on, "id": id, "reference": reference });
        let mut p = t.clone();
        p["triggers"] = json!([t]);
        p
    };
    assert_eq!(
        err_id(
            &check_attachment(&h, &commit("unlink", "mail:MailAttachment.mail", "t1")).unwrap_err()
        ),
        "mail.attachment_fixed"
    );
    let part_link = |on: &str, id: &str, other: &str| {
        let t = json!({ "phase": "commit", "on": on, "id": id, "other": other, "reference": "mail:MailAttachment.fromTnef" });
        let mut p = t.clone();
        p["triggers"] = json!([t]);
        p
    };
    // p0 made by the module (tnefDepth 1, same mail) may be linked; an import attachment may not
    add_view(
        &h,
        "p5",
        json!({ "id": "p5", "parts": [ { "type": ATTACHMENT, "attributes": { "tnefDepth": 1 } } ], "references": { "mail": ["m1"], "fromTnef": ["t1"] } }),
    );
    add_view(
        &h,
        "p6",
        json!({ "id": "p6", "parts": [ { "type": ATTACHMENT, "attributes": {} } ], "references": { "mail": ["m1"], "fromTnef": ["t1"] } }),
    );
    add_view(
        &h,
        "p7",
        json!({ "id": "p7", "parts": [ { "type": ATTACHMENT, "attributes": { "tnefDepth": 1 } } ], "references": { "mail": ["m9"], "fromTnef": ["t1"] } }),
    );
    assert!(check_attachment(&h, &part_link("link", "p5", "t1")).is_ok());
    assert!(
        check_attachment(&h, &part_link("link", "t1", "p5")).is_ok(),
        "seen from the TNEF end"
    );
    assert_eq!(
        err_id(&check_attachment(&h, &part_link("link", "p6", "t1")).unwrap_err()),
        "mail.tnef_fields"
    );
    assert_eq!(
        err_id(&check_attachment(&h, &part_link("link", "p7", "t1")).unwrap_err()),
        "mail.tnef_fields"
    );
    assert_eq!(
        err_id(&check_attachment(&h, &part_link("unlink", "t1", "p5")).unwrap_err()),
        "mail.tnef_fields"
    );
    assert!(
        check_attachment(&h, &part_link("unlink", "t1", "gone")).is_ok(),
        "the part is deleted"
    );
    // called directly about an object the caller cannot read: nothing to tell
    let mut q = tnef_host(true);
    q.hidden.push("t1".into());
    assert_eq!(
        check_attachment(&q, &commit("unlink", "mail:MailAttachment.mail", "t1")).unwrap(),
        json!({})
    );
    assert!(
        check_attachment(&h, &commit("unlink", "other:Thing.mail", "t1")).is_ok(),
        "another reference with an end mail"
    );
    assert!(
        check_attachment(&h, &commit("unlink", "mail:MailAttachment.mail", "gone")).is_ok(),
        "deleted in the same order"
    );
    // whoever may write the mail (the module as system, a clerk) may set them
    let g = tnef_host(true);
    assert!(check_attachment(&g, &upd(json!({ "tnefStatus": "ok" }))).is_ok());
}

#[test]
fn same_name_finds_cut_and_numbered_names() {
    let long = format!("{}.pdf", "n".repeat(196));
    let names = crate::clean::unique(&[long.clone(), long.clone()]);
    assert_ne!(names[0], names[1]);
    assert!(crate::tnef::same_name_for_tests(&names[1], &long));
    assert!(crate::tnef::same_name_for_tests("a_2.pdf", "a.pdf"));
    assert!(!crate::tnef::same_name_for_tests("ab_2.pdf", "a.pdf"));
}

// ---- deposit in the drafts folder ----

fn deposit_host() -> Fake {
    let mut h = sending_host();
    h.may = true;
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "_version": 3, "parts": [ { "type": MAILBOX, "attributes": { "name": "Office", "server": "imap.example.org", "account": "office@example.org", "credentialRef": "office", "draftsFolderName": "Entwürfe", "draftsUidValidity": 17, "smtpServer": "smtp.example.org" } } ] });
    add_view(&h, "d1", draft_view("draft"));
    add_view(
        &h,
        "att1",
        json!({ "id": "att1", "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } } ], "content": { "filename": "offer.pdf", "mediaType": "application/pdf" } }),
    );
    add_view(
        &h,
        "acct-person",
        json!({ "id": "acct-person", "parts": [ { "type": "base:Account", "attributes": {} }, { "type": "base:PersonAccount", "attributes": {} } ] }),
    );
    add_view(
        &h,
        "acct-agent",
        json!({ "id": "acct-agent", "parts": [ { "type": "base:Account", "attributes": {} }, { "type": "base:AgentAccount", "attributes": {} } ] }),
    );
    h
}

fn sys_ops(h: &Fake) -> Vec<Value> {
    h.system_orders
        .borrow()
        .iter()
        .flat_map(|o| {
            o.get("ops")
                .unwrap_or(o)
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

/// The draft d1 with deposit dep1 in the given state, made from a real preview.
fn with_deposit(h: &mut Fake, status: &str) -> (String, String) {
    // an operation of its own, before and after what the test calls
    h.next_operation();
    let out = deposit_preview(h, &json!({ "id": "d1" })).unwrap();
    h.next_operation();
    let ops = sys_ops(h);
    // the frozen message as the kernel stores it, readable as the deposit's content
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "d")
        .unwrap()
        .clone();
    let eml = h.upload(c["upload"].as_str().unwrap()).unwrap();
    h.contents.push(("dep1".into(), eml));
    let a = create(&ops, "d")["types"][DEPOSIT].clone();
    let fp = out["fingerprint"].as_str().unwrap().to_string();
    let mut a = a.as_object().unwrap().clone();
    a.insert("depositStatus".into(), json!(status));
    if status != "preview" {
        a.insert("confirmedBy".into(), json!("acct-person"));
        // as the kernel gives it back
        a.insert("confirmedAt".into(), json!("2026-11-29T17:00:00+00:00"));
    }
    add_view(
        h,
        "dep1",
        json!({ "id": "dep1", "_version": 5, "parts": [ { "type": DEPOSIT, "attributes": a } ] }),
    );
    // the draft now points to its deposit
    let mut v = draft_view("draft");
    v["references"]["deposit"] = json!(["dep1"]);
    h.views.borrow_mut().retain(|(i, _)| i != "d1");
    add_view(h, "d1", v);
    h.system_orders.borrow_mut().clear();
    (fp, a["target"].as_str().unwrap().to_string())
}

#[test]
fn preview_freezes_the_message_with_bcc_and_the_target() {
    let h = deposit_host();
    let out = deposit_preview(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(out["folder"], "Entwürfe");
    assert_eq!(out["bcc"], json!(["dave@example.com"]));
    assert_eq!(out["attachments"][0]["name"], "offer.pdf");
    assert!(h.orders.borrow().is_empty(), "written only as the carrier");
    let ops = sys_ops(&h);
    let d = &create(&ops, "d")["types"][DEPOSIT];
    assert_eq!(d["depositStatus"], "preview");
    assert_eq!(
        d["access"], "imap-password",
        "no access means a password over IMAP"
    );
    let target = d["target"].as_str().unwrap();
    assert_eq!(
        target,
        r#"{"access":"imap-password","account":"office@example.org","credentialRef":"office","flags":["\\Draft"],"folder":"Entwürfe","mail":"d1","mailbox":"mb1","server":"imap.example.org","uidValidity":17}"#
    );
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "d")
        .unwrap();
    let eml = h.upload(c["upload"].as_str().unwrap()).unwrap();
    let text = String::from_utf8(eml.clone()).unwrap();
    assert!(text.contains("Bcc: dave@example.com\r\n"), "{text}");
    assert!(text.contains(&format!(
        "X-I3cm-Deposit-Id: {}\r\n",
        d["depositId"].as_str().unwrap()
    )));
    assert_eq!(
        out["fingerprint"],
        json!(crate::deposit::fingerprint(&eml, target))
    );
    assert_eq!(out["fingerprint"], d["fingerprint"]);
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_DEPOSIT
        && o["from"] == "d"
        && o["to"] == "d1"));
    // the message to send still carries no Bcc
    send(&h, &json!({ "id": "d1" })).unwrap();
    let sc = sys_ops(&h)
        .into_iter()
        .find(|o| o["op"] == "content" && o["id"] == "d1")
        .unwrap();
    assert!(
        !String::from_utf8(h.upload(sc["upload"].as_str().unwrap()).unwrap())
            .unwrap()
            .contains("Bcc")
    );
}

#[test]
fn preview_needs_a_known_drafts_folder_and_a_writable_draft() {
    let h = deposit_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["draftsFolderName"] = Value::Null;
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.no_drafts_folder"
    );
    let h = deposit_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["draftsFolder"] = json!("Drafts");
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.no_drafts_folder",
        "folder found differs from the one set"
    );
    let mut h = deposit_host();
    h.deny();
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_a_mail"
    );
    let h = deposit_host();
    h.views.borrow_mut().retain(|(i, _)| i != "d1");
    add_view(&h, "d1", draft_view("queued"));
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_a_draft"
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn a_new_preview_replaces_one_not_yet_queued() {
    let mut h = deposit_host();
    with_deposit(&mut h, "confirmed");
    h.next_operation();
    deposit_preview(&h, &json!({ "id": "d1" })).unwrap();
    let ops = sys_ops(&h);
    assert_eq!(ops[0], json!({ "op": "delete", "id": "dep1" }));
    assert_eq!(
        h.system_orders.borrow()[0]["expectVersions"]["dep1"],
        5,
        "deleted only as read"
    );
    for st in ["queued", "deposited"] {
        let mut h = deposit_host();
        with_deposit(&mut h, st);
        assert_eq!(
            err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
            "mail.deposit_busy"
        );
    }
}

#[test]
fn any_account_writing_the_draft_confirms_only_the_previewed_fingerprint() {
    // an agent that may write the draft confirms; the record names its account
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "preview");
    h.me = "acct-agent".into();
    let out = confirm_deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap();
    assert_eq!(out["confirmedBy"], "acct-agent");
    assert_eq!(
        h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT]["confirmedBy"],
        "acct-agent"
    );
    // the carrier need not read the caller's account (any account type)
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "preview");
    h.me = "acct-unknown".into();
    assert_eq!(
        confirm_deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap()["confirmedBy"],
        "acct-unknown"
    );
    // an account that may not write the draft does not, person or not
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "preview");
    h.grants
        .push(("d1".into(), "write@mail:Mail".into(), false));
    assert_eq!(
        err_id(&confirm_deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
        "mail.not_a_mail"
    );
    assert!(h.system_orders.borrow().is_empty());
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "preview");
    assert_eq!(
        err_id(
            &confirm_deposit(&h, &json!({ "id": "d1", "fingerprint": "sha256:00" })).unwrap_err()
        ),
        "mail.preview_stale"
    );
    assert!(h.system_orders.borrow().is_empty());
    let out = confirm_deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap();
    assert_eq!(out["confirmedBy"], "acct-person");
    let o = h.system_orders.borrow()[0].clone();
    assert_eq!(o["expectVersions"]["dep1"], 5);
    let u = &o["ops"][0]["types"][DEPOSIT];
    assert_eq!(u["depositStatus"], "confirmed");
    assert_eq!(u["confirmedBy"], "acct-person");
}

#[test]
fn deposit_needs_the_confirmation_and_an_unchanged_mailbox() {
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "preview");
    assert_eq!(
        err_id(&deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
        "mail.not_confirmed"
    );
    let mut h = deposit_host();
    with_deposit(&mut h, "confirmed");
    assert_eq!(
        err_id(&deposit(&h, &json!({ "id": "d1", "fingerprint": "sha256:00" })).unwrap_err()),
        "mail.preview_stale"
    );
    for (k, v) in [
        ("server", json!("imap.other.org")),
        ("account", json!("x@example.org")),
        ("access", json!("davmail")),
        ("draftsFolderName", json!("Drafts")),
        ("credentialRef", json!("other")),
    ] {
        let mut h = deposit_host();
        let (fp, _) = with_deposit(&mut h, "confirmed");
        h.views.borrow_mut()[0].1["parts"][0]["attributes"][k] = v;
        assert_eq!(
            err_id(&deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
            "mail.preview_stale",
            "{k}"
        );
    }
    // a message changed behind the module's back is not queued
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "confirmed");
    h.contents.retain(|(i, _)| i != "dep1");
    h.contents.push(("dep1".into(), b"other".to_vec()));
    assert_eq!(
        err_id(&deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
        "mail.preview_stale"
    );
    // the drone recording the folder again (same name and UIDVALIDITY) leaves the confirmation valid
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "confirmed");
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["draftsResolvedAt"] =
        json!("2026-12-04T08:00:00Z");
    h.views.borrow_mut()[0].1["_version"] = json!(9);
    let out = deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap();
    assert_eq!(out["depositStatus"], "queued");
    let u = &h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT];
    assert_eq!(u["depositStatus"], "queued");
    assert_eq!(u["depositAttempts"], 0);
}

fn queued_deposit_host() -> Fake {
    let mut h = deposit_host();
    with_deposit(&mut h, "queued");
    h
}

#[test]
fn deposit_job_hands_the_frozen_message_to_the_drone() {
    let mut h = queued_deposit_host();
    let job = deposit_job(&h, &json!({ "id": "dep1" })).unwrap();
    let eml = B64.decode(job["eml"].as_str().unwrap()).unwrap();
    assert!(
        String::from_utf8(eml)
            .unwrap()
            .contains("Bcc: dave@example.com")
    );
    assert_eq!(job["fingerprint"].as_str().unwrap().len(), 71);
    assert_eq!(job["target"]["folder"], "Entwürfe");
    assert_eq!(job["mailbox"], "mb1");
    assert_eq!(job["flags"], json!(["\\Draft"]));
    // a message changed behind the module's back no longer gives the fingerprint
    h.contents.retain(|(i, _)| i != "dep1");
    h.contents.push(("dep1".into(), b"other".to_vec()));
    assert_eq!(
        err_id(&deposit_job(&h, &json!({ "id": "dep1" })).unwrap_err()),
        "mail.preview_stale"
    );
    let mut h2 = deposit_host();
    with_deposit(&mut h2, "confirmed");
    assert_eq!(
        err_id(&deposit_job(&h2, &json!({ "id": "dep1" })).unwrap_err()),
        "mail.not_deposit_queued"
    );
}

#[test]
fn deposited_records_the_report() {
    let h = queued_deposit_host();
    let out = deposited(&h, &json!({ "id": "dep1", "status": "deposited", "uid": 42, "uidValidity": 17, "folder": "Entwürfe" })).unwrap();
    assert_eq!(out["depositStatus"], "deposited");
    let u = h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT].clone();
    assert_eq!(u["uid"], 42);
    assert_eq!(u["depositedAt"], "2026-11-29T18:00:00Z");
    // another folder, or another UIDVALIDITY: failed, whatever the drone says
    for p in [
        json!({ "id": "dep1", "status": "deposited", "folder": "Drafts", "uidValidity": 17 }),
        json!({ "id": "dep1", "status": "deposited", "folder": "Entwürfe", "uidValidity": 18 }),
    ] {
        let h = queued_deposit_host();
        let out = deposited(&h, &p).unwrap();
        assert_eq!(out["depositStatus"], "failed");
        let u = h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT].clone();
        assert_eq!(u["depositStatus"], "failed");
        assert!(
            u["depositError"]
                .as_str()
                .unwrap()
                .contains("mail.folder_mismatch")
        );
    }
}

#[test]
fn deposited_retry_waits_and_gives_up() {
    let h = queued_deposit_host();
    let out = deposited(&h, &json!({ "id": "dep1", "status": "retry", "folder": "Entwürfe", "error": { "class": "network", "code": "timeout", "text": "secret server text" } })).unwrap();
    assert_eq!(out["depositStatus"], "queued");
    let u = h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT].clone();
    assert_eq!(u["retryAfter"], "2026-11-29T18:01:00Z");
    assert_eq!(
        u["depositError"],
        json!({ "class": "network", "code": "timeout" }).to_string(),
        "no server text kept"
    );
    // a longer wait asked by the drone counts
    let h = queued_deposit_host();
    deposited(
        &h,
        &json!({ "id": "dep1", "status": "retry", "folder": "Entwürfe", "retryAfter": 600 }),
    )
    .unwrap();
    assert_eq!(
        h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT]["retryAfter"],
        "2026-11-29T18:10:00Z"
    );
    // a shorter one does not
    let h = queued_deposit_host();
    deposited(
        &h,
        &json!({ "id": "dep1", "status": "retry", "folder": "Entwürfe", "retryAfter": 5 }),
    )
    .unwrap();
    assert_eq!(
        h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT]["retryAfter"],
        "2026-11-29T18:01:00Z"
    );
    // the 8th report gives up
    let h = queued_deposit_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "dep1")
        .unwrap()
        .1["parts"][0]["attributes"]["depositAttempts"] = json!(7);
    let out = deposited(
        &h,
        &json!({ "id": "dep1", "status": "retry", "folder": "Entwürfe" }),
    )
    .unwrap();
    assert_eq!(out["depositStatus"], "failed");
    // an error with words outside the allowed set is dropped
    let h = queued_deposit_host();
    deposited(&h, &json!({ "id": "dep1", "status": "failed", "folder": "Entwürfe", "error": { "class": "auth", "code": "LOGIN failed: pw=x" } })).unwrap();
    assert!(
        h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT]
            .get("depositError")
            .is_none()
    );
}

#[test]
fn deposited_only_for_the_depositor_and_queued() {
    let mut h = queued_deposit_host();
    h.grants
        .push((ROOM_DEPOSIT.into(), "create@mail:Report".into(), false));
    assert_eq!(err_id(&deposited(&h, &json!({ "id": "dep1", "status": "deposited", "folder": "Entwürfe", "uidValidity": 17 })).unwrap_err()), "mail.not_depositor");
    h.grants.clear();
    assert_eq!(
        err_id(
            &deposited(
                &h,
                &json!({ "id": "dep1", "status": "maybe", "folder": "Entwürfe" })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(
            &deposited(
                &h,
                &json!({ "id": "dep1", "status": "deposited", "uidValidity": 17 })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(
            &deposited(
                &h,
                &json!({ "id": "dep1", "status": "deposited", "folder": "Entwürfe" })
            )
            .unwrap_err()
        ),
        "mail.bad_params",
        "uidValidity needed"
    );
    let mut h = deposit_host();
    with_deposit(&mut h, "deposited");
    assert_eq!(err_id(&deposited(&h, &json!({ "id": "dep1", "status": "deposited", "folder": "Entwürfe", "uidValidity": 17 })).unwrap_err()), "mail.not_deposit_queued");
}

#[test]
fn the_drone_records_the_drafts_folder() {
    let h = deposit_host();
    let out = drafts_folder_found(
        &h,
        &json!({ "mailbox": "mb1", "name": "Drafts", "uidValidity": 99 }),
    )
    .unwrap();
    assert_eq!(out["draftsFolderName"], "Drafts");
    let o = h.system_orders.borrow()[0].clone();
    assert_eq!(o["expectVersions"]["mb1"], 3);
    assert_eq!(o["ops"][0]["types"][MAILBOX]["draftsUidValidity"], 99);
    // the same folder again: nothing written
    let h = deposit_host();
    let out = drafts_folder_found(
        &h,
        &json!({ "mailbox": "mb1", "name": "Entwürfe", "uidValidity": 17 }),
    )
    .unwrap();
    assert_eq!(out["unchanged"], true);
    assert!(h.system_orders.borrow().is_empty());
    let mut h = deposit_host();
    h.grants
        .push((ROOM_DEPOSIT.into(), "create@mail:Report".into(), false));
    assert_eq!(
        err_id(
            &drafts_folder_found(
                &h,
                &json!({ "mailbox": "mb1", "name": "Drafts", "uidValidity": 99 })
            )
            .unwrap_err()
        ),
        "mail.not_depositor",
        "known by its create right on deposits"
    );
    let h = deposit_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["draftsFolder"] = json!("Entwürfe");
    assert_eq!(
        err_id(
            &drafts_folder_found(
                &h,
                &json!({ "mailbox": "mb1", "name": "Drafts", "uidValidity": 99 })
            )
            .unwrap_err()
        ),
        "mail.folder_mismatch"
    );
    let mut h = deposit_host();
    h.deny();
    assert_eq!(
        err_id(
            &drafts_folder_found(
                &h,
                &json!({ "mailbox": "mb1", "name": "Drafts", "uidValidity": 99 })
            )
            .unwrap_err()
        ),
        "mail.not_depositor"
    );
    assert_eq!(
        err_id(
            &drafts_folder_found(
                &deposit_host(),
                &json!({ "mailbox": "mb1", "name": "Drafts" })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
}

#[test]
fn only_the_module_writes_deposits() {
    let mut h = deposit_host();
    with_deposit(&mut h, "queued");
    let before = json!({ "id": "dep1", "phase": "before", "on": "update" });
    assert_eq!(
        err_id(&check_deposit(&h, &before).unwrap_err()),
        "mail.deposit_fixed"
    );
    assert_eq!(
        err_id(
            &check_deposit(
                &h,
                &json!({ "id": "dep1", "phase": "before", "on": "create" })
            )
            .unwrap_err()
        ),
        "mail.deposit_fixed"
    );
    h.system = true;
    assert!(check_deposit(&h, &before).is_ok());
    // linked only to the mail its target names, unlinked only when one end is gone
    let link = |other: &str| json!({ "id": "dep1", "phase": "commit", "triggers": [ { "on": "link", "end": "mail", "other": other } ] });
    assert!(check_deposit(&h, &link("d1")).is_ok());
    assert_eq!(
        err_id(&check_deposit(&h, &link("d2")).unwrap_err()),
        "mail.deposit_fixed"
    );
    let unlink = json!({ "id": "dep1", "phase": "commit", "triggers": [ { "on": "unlink", "end": "mail", "other": "d1" } ] });
    assert_eq!(
        err_id(&check_deposit(&h, &unlink).unwrap_err()),
        "mail.deposit_fixed"
    );
    h.system_hidden.push("d1".into());
    assert!(check_deposit(&h, &unlink).is_ok(), "the mail is gone");
    h.system_hidden.push("dep1".into());
    assert!(
        check_deposit(&h, &link("d2")).is_ok(),
        "the deposit is gone"
    );
}

#[test]
fn a_deposit_moved_to_another_draft_is_stale_there() {
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "preview");
    // the deposit made for d1 now hangs at d2 (a draft of the same mailbox)
    let mut v = draft_view("draft");
    v["id"] = json!("d2");
    v["references"]["deposit"] = json!(["dep1"]);
    add_view(&h, "d2", v);
    assert_eq!(
        err_id(&confirm_deposit(&h, &json!({ "id": "d2", "fingerprint": fp })).unwrap_err()),
        "mail.preview_stale"
    );
}

#[test]
fn header_injection_is_not_possible_on_the_deposit_path() {
    let eml = crate::send::build_message(&crate::send::Outgoing {
        write_bcc: true,
        frame: None,
        bcc: &[
            "dave@example.com\r\nX-Evil: 1".into(),
            "eve@example.com".into(),
        ],
        extra: &[("X-Ok".into(), "a\r\nX-Evil: 2".into())],
        from: "office@example.org",
        from_name: None,
        reply_to: &[],
        to: &[],
        cc: &[],
        subject: "s",
        date: Utc.with_ymd_and_hms(2026, 11, 29, 18, 0, 0).unwrap(),
        message_id: "i3cm.1@example.org",
        in_reply_to: None,
        references: &[],
        body: "b",
        files: &[],
    })
    .unwrap()
    .eml;
    let text = String::from_utf8(eml).unwrap();
    assert!(!text.contains("\r\nX-Evil"), "{text}");
    assert!(text.contains("Bcc: eve@example.com\r\n"));
    assert!(
        text.contains("To: undisclosed-recipients:;\r\n"),
        "only Bcc: the To header says so"
    );
    // a header name that is none is refused, naming the header
    let e = crate::send::build_message(&crate::send::Outgoing {
        write_bcc: false,
        frame: None,
        bcc: &[],
        extra: &[("Bad Name:".into(), "x".into())],
        from: "office@example.org",
        from_name: None,
        reply_to: &[],
        to: &["bob@example.com".into()],
        cc: &[],
        subject: "s",
        date: Utc.with_ymd_and_hms(2026, 11, 29, 18, 0, 0).unwrap(),
        message_id: "i3cm.1@example.org",
        in_reply_to: None,
        references: &[],
        body: "b",
        files: &[],
    })
    .err()
    .unwrap();
    assert_eq!(err_id(&e), "mail.bad_params");
    assert!(e.contains("Bad Name:"), "{e}");
}

#[test]
fn a_folder_mismatch_forgets_the_drafts_folder() {
    let h = queued_deposit_host();
    let out = deposited(&h, &json!({ "id": "dep1", "status": "deposited", "folder": "Entwürfe", "uid": 3, "uidValidity": 99 })).unwrap();
    assert_eq!(out["folderMismatch"], true);
    let orders = h.system_orders.borrow();
    let last = orders.last().unwrap();
    assert_eq!(last["ops"][0]["id"], "mb1");
    assert_eq!(
        last["ops"][0]["types"]["mail:Mailbox"]["draftsFolderName"],
        Value::Null
    );
    assert!(last["expectVersions"]["mb1"].is_i64());
}

#[test]
fn retry_and_failed_need_no_folder() {
    let h = queued_deposit_host();
    let before = h.system_orders.borrow().len();
    let out = deposited(&h, &json!({ "id": "dep1", "status": "retry", "error": { "class": "job", "code": "unreadable" } })).unwrap();
    assert_eq!(out["depositStatus"], "queued");
    assert_eq!(out["folderMismatch"], false);
    assert_eq!(
        h.system_orders.borrow().len(),
        before + 1,
        "no mailbox change"
    );
    let out = deposited(&h, &json!({ "id": "dep1", "status": "failed" })).unwrap();
    assert_eq!(out["depositStatus"], "failed");
}

// ---- deposit over a mailbox connection (postzugang) ----

fn conn_view(status: &str, address: &str, generation: i64) -> Value {
    json!({ "id": "conn1", "room": "r-conn", "parts": [ { "type": "postzugang:Connection", "attributes": { "status": status, "address": address, "generation": generation, "createdById": "acct-person" } } ], "references": {} })
}

fn connection_host() -> Fake {
    let h = deposit_host();
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "_version": 3, "parts": [ { "type": MAILBOX, "attributes": { "name": "pia@example.org", "server": "postzugang", "account": "pia@example.org", "access": "davmail", "connection": "conn1", "draftsFolderName": "Entwürfe", "draftsUidValidity": 17 } } ] });
    add_view(&h, "conn1", conn_view("verbunden", "Pia@Example.org", 3));
    h
}

fn set_conn(h: &Fake, v: Value) {
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "conn1")
        .unwrap()
        .1 = v;
}

#[test]
fn preview_over_a_connection_freezes_connection_generation_and_address() {
    let h = connection_host();
    let out = deposit_preview(&h, &json!({ "id": "d1" })).unwrap();
    let t: Value = serde_json::from_str(
        create(&sys_ops(&h), "d")["types"][DEPOSIT]["target"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(t["connection"], "conn1");
    assert_eq!(t["generation"], 3);
    assert_eq!(t["address"], "pia@example.org");
    assert!(t.get("credentialRef").is_none());
    assert!(t.get("owner").is_none());
    assert_eq!(out["access"], "davmail");
    assert_eq!(
        (
            out["connection"].clone(),
            out["generation"].clone(),
            out["address"].clone()
        ),
        (json!("conn1"), json!(3), json!("pia@example.org")),
        "shown to the person"
    );
    // unreadable, not connected, another account, or credentials beside the connection
    let mut h = connection_host();
    h.hidden.push("conn1".into());
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.connection_unavailable"
    );
    let h = connection_host();
    set_conn(&h, conn_view("abgelaufen", "pia@example.org", 3));
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.connection_not_ready"
    );
    let h = connection_host();
    set_conn(&h, conn_view("verbunden", "other@example.org", 3));
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.connection_mismatch"
    );
    let h = connection_host();
    set_conn(&h, conn_view("verbunden", "", 3));
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.connection_mismatch"
    );
    let h = connection_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["credentialRef"] = json!("office");
    assert_eq!(
        err_id(&deposit_preview(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.mailbox_access"
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn confirming_over_a_connection_needs_it_readable_and_unchanged() {
    // an agent confirming: the same checks as for a person
    let mut h = connection_host();
    h.me = "acct-agent".into();
    let (fp, _) = with_deposit(&mut h, "preview");
    h.hidden.push("conn1".into());
    assert_eq!(
        err_id(&confirm_deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
        "mail.connection_unavailable"
    );
    h.hidden.clear();
    set_conn(&h, conn_view("verbunden", "pia@example.org", 4));
    assert_eq!(
        err_id(&confirm_deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
        "mail.preview_stale",
        "signed in again since the preview"
    );
    set_conn(&h, conn_view("verbunden", "pia@example.org", 3));
    assert!(h.system_orders.borrow().is_empty());
    let out = confirm_deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap();
    assert_eq!(out["confirmedBy"], "acct-agent");
}

#[test]
fn deposit_over_a_connection_and_the_job_for_the_drone() {
    let mut h = connection_host();
    let (fp, _) = with_deposit(&mut h, "confirmed");
    // an agent queues it without reading the connection
    h.hidden.push("conn1".into());
    assert_eq!(
        deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap()["depositStatus"],
        "queued"
    );
    let h = {
        let mut h = connection_host();
        with_deposit(&mut h, "queued");
        h
    };
    let job = deposit_job(&h, &json!({ "id": "dep1" })).unwrap();
    assert_eq!(job["target"]["connection"], "conn1");
    assert_eq!(job["target"]["generation"], 3);
    assert_eq!(job["confirmedBy"], "acct-person");
    assert_eq!(job["confirmedAt"], "2026-11-29T17:00:00Z");
}

#[test]
fn a_confirmation_older_than_seven_days_is_stale() {
    let mut h = deposit_host();
    let (fp, _) = with_deposit(&mut h, "confirmed");
    let set = |h: &Fake, v: Value| {
        h.views
            .borrow_mut()
            .iter_mut()
            .find(|(i, _)| i == "dep1")
            .unwrap()
            .1["parts"][0]["attributes"]["confirmedAt"] = v
    };
    set(&h, json!("2026-11-22T17:59:00Z"));
    assert_eq!(
        err_id(&deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
        "mail.preview_stale"
    );
    set(&h, Value::Null);
    assert_eq!(
        err_id(&deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
        "mail.preview_stale",
        "no time, no confirmation"
    );
    set(&h, json!("2026-11-22T18:00:00Z"));
    assert_eq!(
        deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap()["depositStatus"],
        "queued"
    );
    assert!(
        h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT]
            .as_object()
            .unwrap()
            .contains_key("pendingSince"),
        "cleared on queueing"
    );
}

#[test]
fn a_pending_drone_uses_up_no_attempts_for_thirty_minutes() {
    let pending = json!({ "id": "dep1", "status": "retry", "error": { "class": "pending", "code": "pz.not_yet_injected" }, "retryAfter": 60 });
    let h = queued_deposit_host();
    let out = deposited(&h, &pending).unwrap();
    assert_eq!(out["depositStatus"], "queued");
    assert_eq!(out["depositAttempts"], 0);
    let u = h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT].clone();
    assert_eq!(u["pendingSince"], "2026-11-29T18:00:00Z");
    assert_eq!(u["retryAfter"], "2026-11-29T18:01:00Z");
    // even after seven attempts, while the first pending report is less than 30 minutes old
    let h = queued_deposit_host();
    {
        let mut v = h.views.borrow_mut();
        let a = &mut v.iter_mut().find(|(i, _)| i == "dep1").unwrap().1["parts"][0]["attributes"];
        a["depositAttempts"] = json!(7);
        a["pendingSince"] = json!("2026-11-29T17:30:00Z");
    }
    let out = deposited(&h, &pending).unwrap();
    assert_eq!(
        (out["depositStatus"].clone(), out["depositAttempts"].clone()),
        (json!("queued"), json!(7))
    );
    assert!(
        h.system_orders.borrow()[0]["ops"][0]["types"][DEPOSIT]
            .get("pendingSince")
            .is_none(),
        "the first time is kept"
    );
    // later it counts again
    let h = queued_deposit_host();
    {
        let mut v = h.views.borrow_mut();
        let a = &mut v.iter_mut().find(|(i, _)| i == "dep1").unwrap().1["parts"][0]["attributes"];
        a["depositAttempts"] = json!(7);
        a["pendingSince"] = json!("2026-11-29T17:29:00Z");
    }
    assert_eq!(deposited(&h, &pending).unwrap()["depositStatus"], "failed");
    // a failed report of class pending is failed
    let h = queued_deposit_host();
    let out = deposited(
        &h,
        &json!({ "id": "dep1", "status": "failed", "error": { "class": "pending", "code": "x" } }),
    )
    .unwrap();
    assert_eq!(out["depositStatus"], "failed");
}

fn connection_mailbox_host() -> Fake {
    let mut h = Fake::with_uploads(&[]);
    h.may = true;
    h.me = "acct-drone".into();
    add_view(&h, "conn1", conn_view("verbunden", "Pia@Example.org", 1));
    for acct in ["acct-person", "acct-old"] {
        add_view(
            &h,
            acct,
            json!({ "id": acct, "parts": [ { "type": "base:PersonAccount", "attributes": {} } ] }),
        );
    }
    h
}

#[test]
fn create_connection_mailbox_makes_one_mailbox_per_connection() {
    let h = connection_mailbox_host();
    let out = create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap();
    assert_eq!(
        out,
        json!({ "mailbox": "id-mb", "room": "id-r", "created": true })
    );
    assert!(h.orders.borrow().is_empty(), "written only as the carrier");
    assert_eq!(
        h.system_orders.borrow().len(),
        1,
        "mailbox and room in one order"
    );
    let ops = sys_ops(&h);
    let mb = create(&ops, "mb");
    assert_eq!(mb["room"], ROOM_PRIVATE);
    assert_eq!(
        mb["types"][MAILBOX],
        json!({ "name": "pia@example.org", "server": "postzugang", "account": "pia@example.org", "access": "davmail", "connection": "conn1" })
    );
    // its room below the connection's room; the mailbox is placed there and stays in mail-private
    let r = create(&ops, "r");
    assert_eq!(r["room"], "r-conn");
    assert!(
        ops.iter()
            .any(|o| o["reference"] == LINK_PARENT && o["from"] == "r" && o["to"] == "r-conn")
    );
    assert!(
        ops.iter()
            .any(|o| *o == json!({ "op": "place", "id": "mb", "room": "r" }))
    );
    assert!(
        ops.iter()
            .any(|o| o["reference"] == LINK_MAILBOX_ROOM && o["from"] == "mb" && o["to"] == "r")
    );
    assert!(!ops.iter().any(|o| o["op"] == "move" || o["op"] == "remove"));
    // nobody is made a reader
    assert!(!ops.iter().any(|o| o["reference"] == LINK_READERS));
    assert!(
        h.queries
            .borrow()
            .iter()
            .any(|(t, f)| t == "system:mail:Mailbox" && f == &json!({ "connection": "conn1" }))
    );
    // an existing one with its room is returned as it is
    let mut h = connection_mailbox_host();
    h.mailboxes
        .push(json!({ "id": "mb7", "connection": "conn1" }));
    add_view(
        &h,
        "mb7",
        json!({ "id": "mb7", "parts": [ { "type": MAILBOX, "attributes": { "server": "postzugang", "access": "davmail", "account": "pia@example.org", "connection": "conn1" } } ], "references": { "room": ["r7"] } }),
    );
    assert_eq!(
        create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap(),
        json!({ "mailbox": "mb7", "room": "r7", "created": false })
    );
    assert!(h.system_orders.borrow().is_empty());
    // one without its room gets it now
    h.views.borrow_mut().last_mut().unwrap().1["references"] = json!({});
    assert_eq!(
        create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap(),
        json!({ "mailbox": "mb7", "room": "id-r", "created": false })
    );
    let ops = sys_ops(&h);
    assert_eq!(create(&ops, "r")["room"], "r-conn");
    assert!(
        ops.iter()
            .any(|o| *o == json!({ "op": "place", "id": "mb7", "room": "r" }))
    );
    // two calls at the same moment: the order expects the version read, so one fails and finds the
    // room when called again
    assert_eq!(h.system_orders.borrow()[0]["expectVersions"]["mb7"], 1);
    h.system_orders.borrow_mut().clear();
    // one that does not fit the connection (another account) is not handed out
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "mb7")
        .unwrap()
        .1["parts"][0]["attributes"]["account"] = json!("eve@example.org");
    assert_eq!(
        err_id(&create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap_err()),
        "mail.connection_mismatch"
    );
    h.grants.push((
        "conn1".into(),
        "create@mail:Mailbox+dms:Channel".into(),
        false,
    ));
    assert_eq!(
        err_id(&create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap_err()),
        "rights.denied",
        "no id for others"
    );
}

#[test]
fn create_connection_mailbox_only_for_the_drone_and_a_connected_connection() {
    let mut h = connection_mailbox_host();
    h.grants.push((
        "conn1".into(),
        "create@mail:Mailbox+dms:Channel".into(),
        false,
    ));
    assert_eq!(
        err_id(&create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap_err()),
        "rights.denied"
    );
    let mut h = connection_mailbox_host();
    h.hidden.push("conn1".into());
    assert_eq!(
        err_id(&create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap_err()),
        "mail.connection_unavailable"
    );
    let h = connection_mailbox_host();
    set_conn(&h, conn_view("anmeldung", "pia@example.org", 1));
    assert_eq!(
        err_id(&create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap_err()),
        "mail.connection_not_ready"
    );
    let h = connection_mailbox_host();
    set_conn(&h, conn_view("verbunden", " ", 1));
    assert_eq!(
        err_id(&create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap_err()),
        "mail.connection_not_ready"
    );
    let h = connection_mailbox_host();
    assert_eq!(
        err_id(&create_connection_mailbox(&h, &json!({})).unwrap_err()),
        "mail.bad_params"
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn create_connection_mailbox_takes_over_the_mailbox_of_a_removed_connection() {
    let old_box = |connection: &str| json!({ "id": "mb9", "_version": 4, "room": "r9", "parts": [ { "type": MAILBOX, "attributes": { "name": "pia@example.org", "server": "postzugang", "account": "pia@example.org", "access": "davmail", "connection": connection } } ], "references": { "readers": ["acct-old"], "room": ["r9"] } });
    let mut h = connection_mailbox_host();
    h.mailboxes
        .push(json!({ "id": "mb9", "server": "postzugang", "account": "pia@example.org" }));
    add_view(&h, "mb9", old_box("conn0"));
    let out = create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap();
    assert_eq!(
        (
            &out["mailbox"],
            &out["room"],
            &out["created"],
            &out["adopted"]
        ),
        (&json!("mb9"), &json!("id-r"), &json!(false), &json!(true))
    );
    // its mails are moved by prepareStock, not in this order
    assert_eq!(out["stockPending"], true);
    assert!(out["hint"].as_str().unwrap().contains("prepareStock"));
    let o = h.system_orders.borrow()[0].clone();
    assert_eq!(o["expectVersions"]["mb9"], 4);
    let ops = o["ops"].as_array().unwrap().clone();
    assert_eq!(ops[0]["types"][MAILBOX], json!({ "connection": "conn1" }));
    // a new room below the new connection's room; the old room is left
    assert_eq!(create(&ops, "r")["room"], "r-conn");
    assert!(ops.contains(&json!({ "op": "place", "id": "mb9", "room": "r" })));
    assert!(ops.contains(
        &json!({ "op": "unlink", "id": "mb9", "end": "room", "reference": LINK_MAILBOX_ROOM })
    ));
    assert!(ops.contains(&json!({ "op": "remove", "id": "mb9", "room": "r9" })));
    assert!(ops.contains(
        &json!({ "op": "link", "reference": LINK_MAILBOX_ROOM, "from": "mb9", "to": "r" })
    ));
    assert!(!ops.iter().any(|o| o["reference"] == LINK_READERS));
    assert_eq!(h.system_orders.borrow().len(), 1, "no new mailbox");
    // only for the drone
    let mut h2 = connection_mailbox_host();
    h2.mailboxes
        .push(json!({ "id": "mb9", "server": "postzugang", "account": "pia@example.org" }));
    add_view(&h2, "mb9", old_box("conn0"));
    h2.grants.push((
        "conn1".into(),
        "create@mail:Mailbox+dms:Channel".into(),
        false,
    ));
    assert_eq!(
        err_id(&create_connection_mailbox(&h2, &json!({ "connection": "conn1" })).unwrap_err()),
        "rights.denied"
    );
    // a mailbox whose connection is still there is not taken
    h.system_orders.borrow_mut().clear();
    h.next_operation();
    h.mailboxes.retain(|m| m["id"] != "mb9");
    h.mailboxes
        .push(json!({ "id": "mb9", "server": "postzugang", "account": "pia@example.org" }));
    h.views.borrow_mut().retain(|(i, _)| i != "mb9");
    add_view(&h, "mb9", old_box("conn2"));
    add_view(&h, "conn2", conn_view("getrennt", "pia@example.org", 1));
    assert_eq!(
        create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap()["created"],
        true
    );
}

#[test]
fn only_the_carrier_sets_the_connection_of_a_mailbox() {
    let mut h = Fake::new();
    for op in ["create", "update"] {
        let p = json!({ "phase": "before", "on": op, "type": MAILBOX, "id": "mb1", "op": { "op": op, "id": "mb1", "types": { MAILBOX: { "connection": "conn1" } } } });
        assert_eq!(
            err_id(&check_mailbox_room(&h, &p).unwrap_err()),
            "mail.connection_fixed",
            "{op}"
        );
    }
    let other = json!({ "phase": "before", "on": "update", "type": MAILBOX, "id": "mb1", "op": { "op": "update", "id": "mb1", "types": { MAILBOX: { "name": "x" } } } });
    check_mailbox_room(&h, &other).unwrap();
    h.system = true;
    let p = json!({ "phase": "before", "on": "update", "type": MAILBOX, "id": "mb1", "op": { "op": "update", "id": "mb1", "types": { MAILBOX: { "connection": "conn1" } } } });
    check_mailbox_room(&h, &p).unwrap();
}

// ---------------------------------------------------------------- forward

fn forward_host() -> Fake {
    let h = sending_host();
    add_view(
        &h,
        "o1",
        json!({ "id": "o1", "room": "r1",
        "parts": [ { "type": MAIL, "attributes": { "subject": "Offer", "from": "anna@example.org", "to": ["office@example.org"], "cc": ["carol@example.com"], "dateAsWritten": "Thu, 26 Nov 2026 10:00:00 +0100", "messageId": "m-1@example.org" } },
                   { "type": DOCUMENT, "attributes": { "title": "Offer", "sender": "Anna Beispiel" } } ],
        "texts": [TEXT_MD],
        "content": { "filename": "mail.eml", "mediaType": "message/rfc822" },
        "references": { "mailbox": ["mb1"], "attachments": ["att1", "img1"] } }),
    );
    add_view(
        &h,
        "att1",
        json!({ "id": "att1", "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } }, { "type": DOCUMENT, "attributes": { "title": "offer.pdf" } } ], "content": { "filename": "offer.pdf", "mediaType": "application/pdf" } }),
    );
    add_view(
        &h,
        "img1",
        json!({ "id": "img1", "parts": [ { "type": ATTACHMENT, "attributes": { "inline": true, "contentId": "logo" } } ], "content": { "filename": "logo.png", "mediaType": "image/png" } }),
    );
    let mut h = h;
    h.texts
        .push(("o1".into(), TEXT_MD.into(), "Hello,\n\nthe offer.".into()));
    h.contents.push(("o1".into(), PLAIN.as_bytes().to_vec()));
    h
}

#[test]
fn forward_quotes_the_original_and_references_its_attachments() {
    let h = forward_host();
    let out = forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"], "additionalText": { "txt": "See *below* <now>" } })).unwrap();
    assert_eq!(out["mail"], "id-m");
    assert_eq!(
        out["forwarded"],
        json!(["att1"]),
        "the same object, not a copy; inline parts stay out"
    );
    let ops = h.ops();
    let m = &create(&ops, "m")["types"][MAIL];
    assert_eq!(m["subject"], "Fwd: Offer");
    assert_eq!(m["sendStatus"], "draft");
    assert_eq!(m["forwarded"], json!(["att1"]));
    assert_eq!(m["to"], json!(["eve@example.com"]));
    assert!(m.get("inReplyTo").is_none(), "a forward starts no thread");
    assert!(
        !ops.iter().any(|o| o["op"] == "create" && o["ref"] != "m"),
        "no attachment is copied"
    );
    let md = text_of(&ops, "m", TEXT_MD).unwrap();
    assert_eq!(
        md,
        "See \\*below\\* \\<now>\n\n---------- Forwarded message ----------\nFrom: Anna Beispiel <anna@example.org>\nDate: Thu, 26 Nov 2026 10:00:00 +0100\nSubject: Offer\nTo: office@example.org\nCc: carol@example.com\n\n> Hello,\n>\n> the offer."
    );
}

#[test]
fn forward_takes_the_prefix_once_and_new_text_as_md_or_html() {
    let h = forward_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "o1")
        .unwrap()
        .1["parts"][0]["attributes"]["subject"] = json!("FWD: Offer");
    forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"], "additionalText": { "md": "**Bitte prüfen**" } })).unwrap();
    let ops = h.ops();
    assert_eq!(create(&ops, "m")["types"][MAIL]["subject"], "FWD: Offer");
    assert!(
        text_of(&ops, "m", TEXT_MD)
            .unwrap()
            .starts_with("**Bitte prüfen**\n\n")
    );
    let h = forward_host();
    forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"], "subjectPrefix": "WG: ", "additionalText": { "html": "<p>Bitte <b>prüfen</b></p>" } })).unwrap();
    let ops = h.ops();
    assert_eq!(create(&ops, "m")["types"][MAIL]["subject"], "WG: Offer");
    assert!(
        text_of(&ops, "m", TEXT_MD)
            .unwrap()
            .starts_with("Bitte **prüfen**\n\n"),
        "{:?}",
        text_of(&ops, "m", TEXT_MD)
    );
}

#[test]
fn forward_as_attachment_sends_the_original_as_rfc822() {
    let h = forward_host();
    let out = forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"], "asAttachment": true, "additionalText": { "md": "FYI" } })).unwrap();
    assert_eq!(out["forwarded"], json!(["o1"]));
    let ops = h.ops();
    assert_eq!(create(&ops, "m")["types"][MAIL]["forwarded"], json!(["o1"]));
    assert_eq!(
        text_of(&ops, "m", TEXT_MD).as_deref(),
        Some("FYI"),
        "no quote when the original goes along"
    );
    // sending the draft builds the message with the original as a file Offer.eml
    let h = forward_host();
    add_view(
        &h,
        "d1",
        json!({ "id": "d1", "room": "r1",
        "parts": [ { "type": MAIL, "attributes": { "subject": "Fwd: Offer", "to": ["eve@example.com"], "sendStatus": "draft", "forwarded": ["o1", "att1"] } } ],
        "texts": [TEXT_MD], "references": { "mailbox": ["mb1"] } }),
    );
    send(&h, &json!({ "id": "d1" })).unwrap();
    let ops = sys_ops(&h);
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "d1")
        .unwrap();
    let text = String::from_utf8(h.upload(c["upload"].as_str().unwrap()).unwrap()).unwrap();
    assert!(text.contains("Content-Type: message/rfc822\r\nContent-Transfer-Encoding: 7bit\r\nContent-Disposition: attachment;\r\n filename=\"Offer.eml\"\r\n"), "{text}");
    // read back: the original is a message part of the sent one
    let parsed = crate::parse::parse(text.as_bytes(), None).unwrap();
    assert_eq!(parsed.mail.embedded.len(), 1, "a message part");
    // an original that is not 7bit goes as a file in base64
    let raw = b"From: a@example.org\r\nSubject: x\r\n\r\nGr\xc3\xbc\xc3\x9fe\r\n".to_vec();
    let eml = crate::send::build_message(&crate::send::Outgoing {
        write_bcc: false,
        frame: None,
        bcc: &[],
        extra: &[],
        from: "office@example.org",
        from_name: None,
        reply_to: &[],
        to: &["bob@example.com".into()],
        cc: &[],
        subject: "s",
        date: Utc.with_ymd_and_hms(2026, 11, 29, 18, 0, 0).unwrap(),
        message_id: "i3cm.1@example.org",
        in_reply_to: None,
        references: &[],
        body: "b",
        files: &[crate::send::File {
            name: "Offer.eml".into(),
            media_type: Some("message/rfc822".into()),
            data: raw,
        }],
    })
    .unwrap()
    .eml;
    let t8 = String::from_utf8(eml).unwrap();
    assert!(
        t8.contains(
            "Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: base64\r\n"
        ),
        "{t8}"
    );
    assert!(text.contains("filename=\"offer.pdf\""), "{text}");
}

#[test]
fn forward_refuses_bad_input_and_send_an_unreadable_forwarded_object() {
    let h = forward_host();
    for (p, e) in [
        (json!({ "to": ["eve@example.com"] }), "mail.bad_params"),
        (
            json!({ "id": "mb1", "to": ["eve@example.com"] }),
            "mail.not_a_mail",
        ),
        (
            json!({ "id": "o1", "to": ["eve@example.com"], "additionalText": { "md": "a", "txt": "b" } }),
            "mail.bad_params",
        ),
        (
            json!({ "id": "o1", "to": ["eve@example.com"], "additionalText": { "rtf": "a" } }),
            "mail.bad_params",
        ),
        (
            json!({ "id": "o1", "to": ["eve@example.com"], "asAttachment": "yes" }),
            "mail.bad_params",
        ),
        (json!({ "id": "o1" }), "mail.no_recipient"),
    ] {
        assert_eq!(err_id(&forward(&h, &p).unwrap_err()), e, "{p}");
    }
    // a mail without original cannot go along as an attachment
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "o1")
        .unwrap()
        .1
        .as_object_mut()
        .unwrap()
        .remove("content");
    assert_eq!(
        err_id(
            &forward(
                &h,
                &json!({ "id": "o1", "to": ["eve@example.com"], "asAttachment": true })
            )
            .unwrap_err()
        ),
        "mail.no_content"
    );
    assert!(h.orders.borrow().is_empty());
    // the sender must read what the draft forwards when it is sent
    let mut h = forward_host();
    add_view(
        &h,
        "d1",
        json!({ "id": "d1", "room": "r1",
        "parts": [ { "type": MAIL, "attributes": { "subject": "Fwd: Offer", "to": ["eve@example.com"], "sendStatus": "draft", "forwarded": ["att1"] } } ],
        "texts": [TEXT_MD], "references": { "mailbox": ["mb1"] } }),
    );
    h.hidden.push("att1".into());
    assert_eq!(
        err_id(&send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.forward_unreadable"
    );
    assert!(h.orders.borrow().is_empty());
}

#[test]
fn escaping_markdown_keeps_plain_text_as_written() {
    assert_eq!(
        forward::escape_markdown("# a\n1. b\n- c\n  + d\n> q\n*x* <y> [z](u) a_b"),
        "\\# a\n1\\. b\n\\- c\n  \\+ d\n\\> q\n\\*x\\* \\<y> \\[z\\](u) a\\_b"
    );
    assert_eq!(forward::forward_subject("Offer", "Fwd: "), "Fwd: Offer");
    assert_eq!(
        forward::forward_subject("fwd: Offer", "Fwd: "),
        "fwd: Offer"
    );
    assert_eq!(forward::forward_subject("Offer", ""), "Offer");
}

#[test]
fn forward_keeps_files_marked_inline_and_refuses_what_it_cannot_take_whole() {
    // a file marked inline without a Content-ID is a file; an image of the HTML body is not
    let h = forward_host();
    add_view(
        &h,
        "f2",
        json!({ "id": "f2", "parts": [ { "type": ATTACHMENT, "attributes": { "inline": true } } ], "content": { "filename": "scan.pdf", "mediaType": "application/pdf" } }),
    );
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "o1")
        .unwrap()
        .1["references"]["attachments"] = json!(["att1", "img1", "f2"]);
    assert_eq!(
        forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"] })).unwrap()["forwarded"],
        json!(["att1", "f2"])
    );
    // more attachments than the kernel lists: refused, not cut short
    let h = forward_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "o1")
        .unwrap()
        .1["referencesTruncated"] = json!(["attachments"]);
    assert_eq!(
        err_id(&forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"] })).unwrap_err()),
        "mail.too_many_parts"
    );
    // an attachment the caller cannot read
    let mut h = forward_host();
    h.hidden.push("att1".into());
    assert_eq!(
        err_id(&forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"] })).unwrap_err()),
        "mail.forward_unreadable"
    );
    assert!(h.orders.borrow().is_empty());
    // a prefix that is too long
    let h = forward_host();
    assert_eq!(
        err_id(
            &forward(
                &h,
                &json!({ "id": "o1", "to": ["eve@example.com"], "subjectPrefix": "x".repeat(21) })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
}

#[test]
fn forward_in_another_mailbox_and_a_non_ascii_original_as_a_file() {
    let h = forward_host();
    add_view(
        &h,
        "mb2",
        json!({ "id": "mb2", "room": "r2", "parts": [ { "type": MAILBOX, "attributes": { "name": "Sales", "server": "imap.example.org", "account": "sales@example.org", "smtpServer": "smtp.example.org" } } ] }),
    );
    forward(
        &h,
        &json!({ "id": "o1", "to": ["eve@example.com"], "mailbox": "mb2" }),
    )
    .unwrap();
    let ops = h.ops();
    assert_eq!(create(&ops, "m")["room"], "r2");
    assert_eq!(
        create(&ops, "m")["types"][MAIL]["from"],
        "sales@example.org"
    );
    // an original with 8-bit bytes goes as a base64 file, so no relay needs 8BITMIME
    let mut h = forward_host();
    h.contents.retain(|(i, _)| i != "o1");
    h.contents.push((
        "o1".into(),
        "Subject: Grüße\r\n\r\nHallo\r\n".as_bytes().to_vec(),
    ));
    add_view(
        &h,
        "d1",
        json!({ "id": "d1", "room": "r1",
        "parts": [ { "type": MAIL, "attributes": { "subject": "Fwd: Offer", "to": ["eve@example.com"], "sendStatus": "draft", "forwarded": ["o1"] } } ],
        "texts": [TEXT_MD], "references": { "mailbox": ["mb1"] } }),
    );
    send(&h, &json!({ "id": "d1" })).unwrap();
    let ops = sys_ops(&h);
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "d1")
        .unwrap();
    let text = String::from_utf8(h.upload(c["upload"].as_str().unwrap()).unwrap()).unwrap();
    assert!(!text.contains("message/rfc822") && text.contains("Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment;\r\n filename=\"Offer.eml\""), "{text}");
}

#[test]
fn forward_subject_takes_a_prefix_only_as_a_word() {
    assert_eq!(
        forward::forward_subject("Fwdx report", "Fwd"),
        "FwdFwdx report"
    );
    assert_eq!(forward::forward_subject("WG: Angebot", "WG"), "WG: Angebot");
    assert_eq!(forward::forward_subject("Fwd:Offer", "Fwd: "), "Fwd:Offer");
}

#[test]
fn forward_takes_attached_mails_along_and_quotes_nothing_without_text() {
    let h = forward_host();
    add_view(
        &h,
        "e1",
        json!({ "id": "e1", "parts": [ { "type": MAIL, "attributes": { "subject": "Inner" } } ], "content": { "filename": "inner.eml", "mediaType": "message/rfc822" } }),
    );
    {
        let mut v = h.views.borrow_mut();
        let o = &mut v.iter_mut().find(|(i, _)| i == "o1").unwrap().1;
        o["references"]["embedded"] = json!(["e1"]);
        o["texts"] = json!([]);
    }
    assert_eq!(
        forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"] })).unwrap()["forwarded"],
        json!(["att1", "e1"])
    );
    let md = text_of(&h.ops(), "m", TEXT_MD).unwrap();
    assert!(
        md.ends_with("Cc: carol@example.com"),
        "no lone quote mark: {md:?}"
    );
}

#[test]
fn check_forwarded_lets_the_writer_name_only_what_it_reads() {
    let hook = |h: &Fake, f: Value| {
        check_forwarded(
            h,
            &json!({ "phase": "before", "on": "update", "type": MAIL, "id": "d1", "op": { "op": "update", "id": "d1", "types": { MAIL: { "forwarded": f } } } }),
        )
    };
    let mut h = forward_host();
    assert!(hook(&h, json!(["att1", "o1"])).is_ok());
    assert!(hook(&h, Value::Null).is_ok());
    assert!(check_forwarded(&h, &json!({ "phase": "before", "on": "update", "op": { "op": "update", "id": "d1", "types": { MAIL: { "subject": "x" } } } })).is_ok(), "other writes pass");
    assert_eq!(
        err_id(&hook(&h, json!("att1")).unwrap_err()),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(&hook(&h, json!(["mb1"])).unwrap_err()),
        "mail.no_content",
        "a mailbox holds no file"
    );
    assert_eq!(
        err_id(&hook(&h, json!(vec!["att1"; 51])).unwrap_err()),
        "mail.too_many_parts"
    );
    h.hidden.push("att1".into());
    assert_eq!(
        err_id(&hook(&h, json!(["att1"])).unwrap_err()),
        "mail.forward_unreadable"
    );
}

// ---------------------------------------------------------------- building with compose, letterheads, sendRendered

const PNG_1X1: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

fn stored(h: &Fake, id: &str) -> String {
    let c = sys_ops(h)
        .into_iter()
        .find(|o| o["op"] == "content" && o["id"] == id)
        .unwrap();
    String::from_utf8(h.upload(c["upload"].as_str().unwrap()).unwrap()).unwrap()
}

/// A sending host with a letterhead `lh1` (a logo as its file) and the draft `d1` framed by it.
fn letterhead_host(md: &str) -> Fake {
    let mut h = sending_host();
    h.texts.retain(|(i, _, _)| i != "d1");
    h.texts.push(("d1".into(), TEXT_MD.into(), md.into()));
    let mut d = draft_view("draft");
    d["references"] = json!({ "mailbox": ["mb1"], "letterhead": ["lh1"] });
    add_view(&h, "d1", d);
    add_view(
        &h,
        "lh1",
        json!({ "id": "lh1", "parts": [ { "type": LETTERHEAD, "attributes": { "name": "Club", "html": "<html><body><img src=\"logo.png\" alt=\"Logo\" width=\"1\">{{ content }}</body></html>", "txt": "{{ content }}\n-- \nClub" } } ],
        "references": { "files": ["lf1"] } }),
    );
    add_view(
        &h,
        "lf1",
        json!({ "id": "lf1", "parts": [ { "type": LETTERHEAD_FILE, "attributes": { "name": "logo.png" } } ], "content": { "filename": "logo.png", "mediaType": "image/png" } }),
    );
    h.contents
        .push(("lf1".into(), B64.decode(PNG_1X1).unwrap()));
    h
}

#[test]
fn send_builds_a_text_and_an_html_part() {
    let h = sending_host();
    add_view(&h, "d1", draft_view("draft"));
    add_view(
        &h,
        "att1",
        json!({ "id": "att1", "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } } ], "content": { "filename": "offer.pdf", "mediaType": "application/pdf" } }),
    );
    send(&h, &json!({ "id": "d1" })).unwrap();
    let text = stored(&h, "d1");
    assert!(text.contains("Content-Type: multipart/mixed;"), "{text}");
    assert!(
        text.contains("Content-Type: multipart/alternative;"),
        "{text}"
    );
    let plain = text.find("Content-Type: text/plain").unwrap();
    let html = text.find("Content-Type: text/html").unwrap();
    assert!(plain < html, "text first");
    let parsed = crate::parse::parse(text.as_bytes(), None).unwrap();
    assert!(
        parsed
            .mail
            .html
            .as_deref()
            .unwrap()
            .contains("the offer is attached.")
    );
    assert!(
        text_of(&sys_ops(&h), "d1", TEXT_HTML).is_some(),
        "the HTML text is stored with the mail"
    );
    let up = sys_ops(&h)
        .into_iter()
        .find(|o| o["op"] == "update")
        .unwrap();
    assert_eq!(up["types"][MAIL]["letterheadName"], Value::Null);
    assert!(
        !h.ops().iter().any(|o| o["op"] == "unlink"),
        "no letterhead to remove"
    );
}

#[test]
fn compose_reply_and_forward_build_the_same_structure() {
    let h = sending_host();
    let out = compose(&h, &json!({ "mailbox": "mb1", "to": ["bob@example.com"], "subject": "Hi", "markdown": "**Hello**" })).unwrap();
    let text = String::from_utf8(B64.decode(out["eml"].as_str().unwrap()).unwrap()).unwrap();
    assert!(
        text.contains("multipart/alternative") && text.contains("<strong>Hello</strong>"),
        "{text}"
    );
    // a reply draft is a full message from the mailbox of the mail
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "parts": [ { "type": MAIL, "attributes": { "from": "anna@example.org", "sender": "Anna *Star*", "subject": "Hi", "receivedAt": "2026-11-26T09:00:00Z" } } ], "references": { "mailbox": ["mb1"] } }),
    );
    let r = reply(&h, &json!({ "id": "m1" })).unwrap();
    let text = String::from_utf8(B64.decode(r["eml"].as_str().unwrap()).unwrap()).unwrap();
    assert!(text.starts_with("From: office@example.org\r\n"), "{text}");
    assert!(
        text.contains("Date: Sun, 29 Nov 2026 18:00:00 +0000\r\n")
            && text.contains("Message-ID: <i3cm."),
        "{text}"
    );
    assert!(text.contains("multipart/alternative"), "{text}");
    assert!(
        r["markdown"]
            .as_str()
            .unwrap()
            .contains("Anna \\*Star\\* wrote:"),
        "names are text: {r}"
    );
}

#[test]
fn quoted_images_become_their_alternative_text() {
    assert_eq!(
        crate::forward::images_as_text("a ![Logo](x.png) b"),
        "a Logo b"
    );
    assert_eq!(
        crate::forward::images_as_text(
            "![a*b](https://e.example/y.png \"t\")\n\n[![in link](z.png)](https://e.example)"
        ),
        "a\\*b\n\n[in link](https://e.example)"
    );
    assert_eq!(
        crate::forward::images_as_text("no image, `![code](x)`"),
        "no image, `![code](x)`"
    );
    // forwarding an original with a relative image: the quote keeps its alt text, the draft can be sent
    let h = forward_host();
    let mut h = h;
    h.texts.retain(|(i, t, _)| !(i == "o1" && t == TEXT_MD));
    h.texts.push((
        "o1".into(),
        TEXT_MD.into(),
        "See ![the plan](attachments/plan.png/plan.png)".into(),
    ));
    if let Some(v) = h.views.borrow_mut().iter_mut().find(|(i, _)| i == "o1") {
        v.1["texts"] = json!([TEXT_MD]);
    }
    forward(&h, &json!({ "id": "o1", "to": ["eve@example.com"] })).unwrap();
    let md = text_of(&h.ops(), "m", TEXT_MD).unwrap();
    assert!(md.contains("> See the plan") && !md.contains("!["), "{md}");
}

#[test]
fn a_letterhead_frames_the_message_and_embeds_its_files() {
    let h = letterhead_host("Hello **Bob**");
    send(&h, &json!({ "id": "d1" })).unwrap();
    let text = stored(&h, "d1");
    assert!(text.contains("Content-Type: multipart/related;"), "{text}");
    assert!(
        text.contains("Content-ID: <img1.") && text.contains("@example.org>"),
        "content ids unique per mail: {text}"
    );
    let parsed = crate::parse::parse(text.as_bytes(), None).unwrap();
    let html = parsed.mail.html.clone().unwrap();
    assert!(
        html.contains("cid:img1") && html.contains("<strong>Bob</strong>"),
        "{html}"
    );
    assert!(
        parsed.mail.txt.as_deref().unwrap().contains("-- \nClub")
            || parsed.mail.txt.as_deref().unwrap().contains("Club")
    );
    let ops = sys_ops(&h);
    let up = ops.iter().find(|o| o["op"] == "update").unwrap();
    assert_eq!(up["types"][MAIL]["letterheadName"], "Club");
    assert!(
        !ops.iter().any(|o| o["op"] == "unlink"),
        "the queued mail keeps its letterhead"
    );
}

#[test]
fn the_letterhead_goes_when_the_mail_is_sent_and_stays_after_a_failure() {
    // a failed report keeps the reference: sending again builds in the same frame
    let mut h = letterhead_host("Hi");
    h.may = true;
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["sendStatus"] = json!("queued");
    sent(&h, &json!({ "id": "d1", "status": "failed" })).unwrap();
    assert!(!sys_ops(&h).iter().any(|o| o["op"] == "unlink"));
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["sendStatus"] = json!("failed");
    send(&h, &json!({ "id": "d1" })).unwrap();
    assert!(
        stored(&h, "d1").contains("cid:img1"),
        "built in the frame again"
    );
    // a sent report removes it, as the carrier
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["sendStatus"] = json!("queued");
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert!(sys_ops(&h).iter().any(|o| o["op"] == "unlink"
        && o["id"] == "d1"
        && o["end"] == "letterhead"
        && o["reference"] == LINK_LETTERHEAD));
}

#[test]
fn a_letterhead_the_caller_cannot_read_or_with_twice_a_name_stops_the_build() {
    // the caller's view leaves the letterhead out, the carrier sees it
    let h = letterhead_host("Hi");
    let mut caller = h
        .views
        .borrow()
        .iter()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1
        .clone();
    caller["references"] = json!({ "mailbox": ["mb1"] });
    struct Hiding(Fake, Value);
    impl Host for Hiding {
        fn get(&self, id: &str) -> Result<Value, String> {
            if id == "d1" {
                Ok(self.1.clone())
            } else {
                self.0.get(id)
            }
        }
        fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.0.query(t, f)
        }
        fn order(&self, o: &Value) -> Result<Value, String> {
            self.0.order(o)
        }
        fn order_as_system(&self, o: &Value) -> Result<Value, String> {
            self.0.order_as_system(o)
        }
        fn get_as_system(&self, id: &str) -> Result<Value, String> {
            self.0.get_as_system(id)
        }
        fn text(&self, id: &str, t: &str) -> Result<String, String> {
            self.0.text(id, t)
        }
        fn content(&self, id: &str) -> Result<Vec<u8>, String> {
            self.0.content(id)
        }
        fn now(&self) -> chrono::DateTime<Utc> {
            self.0.now()
        }
        fn may(&self, id: &str, art: &str) -> Result<bool, String> {
            self.0.may(id, art)
        }
    }
    let hid = Hiding(h, caller);
    assert_eq!(
        err_id(&send(&hid, &json!({ "id": "d1" })).unwrap_err()),
        "mail.bad_letterhead"
    );
    // two files of the same name
    let mut g = letterhead_host("Hi");
    add_view(
        &g,
        "lf2",
        json!({ "id": "lf2", "parts": [ { "type": LETTERHEAD_FILE, "attributes": { "name": "./logo.png" } } ], "content": { "filename": "x.png", "mediaType": "image/png" } }),
    );
    g.contents
        .push(("lf2".into(), B64.decode(PNG_1X1).unwrap()));
    g.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lh1")
        .unwrap()
        .1["references"]["files"] = json!(["lf1", "lf2"]);
    let e = send(&g, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead");
    assert!(e.contains("logo.png"), "{e}");
}

#[test]
fn remote_images_only_without_a_letterhead() {
    let h = letterhead_host("![x](https://e.example/a.png)");
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.remote_image");
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 400);
    // without a letterhead the image stays a link
    let h = sending_host();
    h.views.borrow_mut().retain(|(i, _)| i != "d1");
    let mut h = h;
    h.texts.retain(|(i, _, _)| i != "d1");
    h.texts.push((
        "d1".into(),
        TEXT_MD.into(),
        "![x](https://e.example/a.png)".into(),
    ));
    let mut d = draft_view("draft");
    d["references"] = json!({ "mailbox": ["mb1"] });
    add_view(&h, "d1", d.clone());
    send(&h, &json!({ "id": "d1" })).unwrap();
    assert!(stored(&h, "d1").contains("https://e.example/a.png"));
    // a relative image cannot be a link: the builder's refusal
    let mut g = sending_host();
    g.texts.retain(|(i, _, _)| i != "d1");
    g.texts
        .push(("d1".into(), TEXT_MD.into(), "![x](a.png)".into()));
    add_view(&g, "d1", d);
    let e = send(&g, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.compose_failed");
    assert!(e.contains("a.png"), "{e}");
}

#[test]
fn deposit_preview_names_the_letterhead_and_the_warnings() {
    let mut h = letterhead_host("Hello");
    h.may = true;
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "_version": 3, "parts": [ { "type": MAILBOX, "attributes": { "name": "Office", "server": "imap.example.org", "account": "office@example.org", "credentialRef": "office", "draftsFolderName": "Drafts", "smtpServer": "smtp.example.org" } } ] });
    let out = deposit_preview(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(out["letterheadName"], "Club");
    assert!(out["warnings"].is_array());
    let ops = sys_ops(&h);
    assert_eq!(
        create(&ops, "d")["types"][DEPOSIT]["letterheadName"],
        "Club"
    );
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "d")
        .unwrap();
    let text = String::from_utf8(h.upload(c["upload"].as_str().unwrap()).unwrap()).unwrap();
    assert!(
        text.contains("Bcc: dave@example.com\r\n")
            && text.contains("X-I3cm-Deposit-Id: ")
            && text.contains("cid:img1"),
        "{text}"
    );
    assert!(
        !ops.iter().any(|o| o["op"] == "unlink"),
        "the draft keeps its letterhead"
    );
}

#[test]
fn an_unusable_letterhead_is_refused() {
    let h = Fake::new();
    let hook = |html: Value, txt: Option<&str>, op: &str| {
        let mut a = json!({ "name": "x" });
        if !html.is_null() {
            a["html"] = html;
        }
        if let Some(t) = txt {
            a["txt"] = json!(t);
        }
        json!({ "phase": "before", "id": "lh1", "op": { "op": op, "types": { LETTERHEAD: a } } })
    };
    assert!(check_letterhead(&h, &hook(json!("<p>{{ content }}</p>"), None, "create")).is_ok());
    assert_eq!(
        err_id(&check_letterhead(&h, &hook(json!("<p>no slot</p>"), None, "create")).unwrap_err()),
        "mail.bad_letterhead"
    );
    assert_eq!(
        err_id(
            &check_letterhead(
                &h,
                &hook(json!("<p>{{ content }}</p>"), Some("no slot"), "create")
            )
            .unwrap_err()
        ),
        "mail.bad_letterhead"
    );
    assert_eq!(
        err_id(
            &check_letterhead(
                &h,
                &hook(
                    json!("<p>{{ content }} {{ sender.name }}</p>"),
                    None,
                    "create"
                )
            )
            .unwrap_err()
        ),
        "mail.bad_letterhead"
    );
    assert_eq!(
        err_id(
            &check_letterhead(&h, &hook(json!("<p>{{ content </p>"), None, "create")).unwrap_err()
        ),
        "mail.bad_letterhead"
    );
    // an update of txt alone is checked against the stored html
    add_view(
        &h,
        "lh1",
        json!({ "id": "lh1", "parts": [ { "type": LETTERHEAD, "attributes": { "name": "x", "html": "<p>{{ content }}</p>" } } ] }),
    );
    assert!(check_letterhead(&h, &hook(Value::Null, Some("{{ content }}"), "update")).is_ok());
    assert_eq!(
        err_id(&check_letterhead(&h, &hook(Value::Null, Some("plain"), "update")).unwrap_err()),
        "mail.bad_letterhead"
    );
    assert!(check_letterhead(&h, &json!({ "phase": "before", "id": "lh1", "op": { "op": "update", "types": { LETTERHEAD: { "description": "d" } } } })).is_ok());
    // a draft pointing to a letterhead it cannot read, or a broken one, is not sent
    let g = letterhead_host("Hi");
    g.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lh1")
        .unwrap()
        .1["parts"][0]["attributes"]["html"] = json!("<p>none</p>");
    assert_eq!(
        err_id(&send(&g, &json!({ "id": "d1" })).unwrap_err()),
        "mail.bad_letterhead"
    );
    let mut g = letterhead_host("Hi");
    g.hidden.push("lh1".into());
    assert_eq!(
        err_id(&send(&g, &json!({ "id": "d1" })).unwrap_err()),
        "mail.bad_letterhead"
    );
}

#[test]
fn send_rate_of_the_mailbox() {
    let h = ordered_host();
    assert_eq!(
        send_job(&h, &json!({ "id": "d1" })).unwrap()["sendRate"],
        30,
        "the default"
    );
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["sendRate"] = json!(10);
    assert_eq!(
        send_job(&h, &json!({ "id": "d1" })).unwrap()["sendRate"],
        10
    );
    let hook = |v: Value, op: &str| json!({ "phase": "before", "id": "mb1", "op": { "op": op, "types": { MAILBOX: { "sendRate": v } } } });
    for bad in [json!(0), json!(-3), json!(1.5), json!("30")] {
        let e = check_mailbox_room(&h, &hook(bad.clone(), "update")).unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_send_rate", "{bad}");
    }
    assert_eq!(
        err_id(&check_mailbox_room(&h, &hook(json!(0), "create")).unwrap_err()),
        "mail.bad_send_rate"
    );
    assert!(check_mailbox_room(&h, &hook(json!(1), "create")).is_ok());
    assert!(check_mailbox_room(&h, &hook(Value::Null, "update")).is_ok());
}

fn rendered_item(to: &str) -> Value {
    json!({ "to": [to], "subject": "News", "parts": { "text": "Hello", "html": "<p>Hello <img src=\"cid:logo\" alt=\"Logo\"></p>",
        "images": [ { "cid": "logo", "filename": "logo.png", "mediaType": "image/png", "data": PNG_1X1 } ] } })
}

/// A host whose caller may create mails in the room of the mailbox.
fn rendering_host() -> Fake {
    let mut h = sending_host();
    h.grants
        .push(("r1".into(), "create@mail:Mail".into(), true));
    h
}

fn stored_sys(h: &Fake, id: &str) -> String {
    let c = sys_ops(h)
        .into_iter()
        .find(|o| o["op"] == "content" && o["id"] == id)
        .unwrap();
    String::from_utf8(h.upload(c["upload"].as_str().unwrap()).unwrap()).unwrap()
}

#[test]
fn send_rendered_queues_one_mail_per_item() {
    let h = rendering_host();
    let mut with_bcc = rendered_item("bob@example.com");
    with_bcc["bcc"] = json!(["dave@example.com"]);
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "fromName": "Club", "headers": [["List-Unsubscribe", "<https://e.example/u/1>"]],
        "items": [ with_bcc, { "to": ["carol@example.com"], "parts": { "text": "x" } }, rendered_item("not an address"), "not an object",
            { "to": ["a@example.com"], "subject": "s", "parts": { "text": "t", "images": [ { "cid": "x", "filename": "x.png", "mediaType": "image/png", "data": PNG_1X1 } ] } },
            { "to": ["a@example.com"], "subject": "s", "parts": { "text": "t", "html": "<p>x</p>", "images": [ { "cid": "x", "filename": "x.png", "mediaType": "image/png", "data": "%%%" } ] } },
            rendered_item("carol@example.com") ] })).unwrap();
    let r = out["results"].as_array().unwrap();
    assert_eq!(r.len(), 7);
    assert_eq!(r[0]["id"], "id-m0");
    assert_eq!(
        r[0]["messageId"],
        create(&sys_ops(&h), "m0")["types"][MAIL]["messageId"]
    );
    assert!(
        r[0]["messageId"]
            .as_str()
            .is_some_and(|m| m.ends_with("@example.org"))
    );
    for (i, why) in [
        (1, "no subject"),
        (2, "a bad address"),
        (3, "not an object"),
        (4, "images without html"),
        (5, "bad base64"),
    ] {
        assert_eq!(
            r[i]["error"]["error_id"], "mail.bad_params",
            "{why}: {}",
            r[i]
        );
    }
    assert_eq!(r[6]["id"], "id-m6");
    assert!(h.orders.borrow().is_empty(), "written as the carrier");
    assert_eq!(h.system_orders.borrow().len(), 1, "one order for all mails");
    let ops = sys_ops(&h);
    let c = create(&ops, "m0");
    assert_eq!(c["room"], "r1");
    let m = &c["types"][MAIL];
    assert_eq!(m["sendStatus"], "draft");
    assert!(m.get("inWindow").is_none() && m.get("sendAttempts").is_none());
    assert_eq!(m["queueMailbox"], "mb1");
    let o = attach_of(&ops, "m0", crate::order::SEND_ORDER).unwrap();
    assert_eq!(o["values"]["lane"], "mb1");
    assert_eq!(o["values"]["bulk"], false, "no campaign");
    assert!(attach_of(&ops, "m0", crate::order::SEND_LOG).is_some());
    assert!(
        attach_of(&ops, "m1", crate::order::SEND_ORDER).is_none(),
        "a refused item gets none"
    );
    assert_eq!(m["folder"], "Sent");
    assert_eq!(m["prerendered"], true);
    assert_eq!(
        (m["archive"].clone(), m["sentCopy"].clone()),
        (json!(false), json!(false))
    );
    assert_eq!(
        m["recipients"],
        json!(["bob@example.com", "dave@example.com"]),
        "the envelope has the Bcc"
    );
    assert!(m.get("campaign").is_none() && m.get("campaignKey").is_none());
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_MAILBOX
        && o["from"] == "m0"
        && o["to"] == "mb1"));
    let text = stored_sys(&h, "m0");
    assert!(
        !text.contains("dave@example.com") && !text.contains("Bcc"),
        "no Bcc in the message: {text}"
    );
    assert!(
        text.starts_with("From: Club <office@example.org>\r\n"),
        "{text}"
    );
    assert!(
        text.contains("List-Unsubscribe: <https://e.example/u/1>\r\n"),
        "{text}"
    );
    assert!(
        text.contains("Content-Type: multipart/related;") && text.contains("Content-ID: <logo>"),
        "{text}"
    );
    let parsed = crate::parse::parse(text.as_bytes(), None).unwrap();
    assert_eq!(parsed.mail.key.as_deref(), m["contentHash"].as_str());
    assert!(text_of(&ops, "m0", TEXT_HTML).is_some() && text_of(&ops, "m0", TEXT_MD).is_some());
    // the drone gets the stored message as it is, without a copy for the sent folder
    let mut q = ordered_host();
    q.contents.clear();
    q.views.borrow_mut()[0].1["parts"][0]["attributes"]["appendSent"] = json!(true);
    q.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["prerendered"] = json!(true);
    q.contents.push(("d1".into(), text.clone().into_bytes()));
    let job = send_job(&q, &json!({ "id": "d1" })).unwrap();
    assert_eq!(
        B64.decode(job["eml"].as_str().unwrap()).unwrap(),
        text.into_bytes()
    );
    assert_eq!(job["sentCopy"]["wanted"], false, "{job}");
}

#[test]
fn send_rendered_needs_the_right_to_create_mails_and_checks_headers_and_attachments() {
    let one = json!([rendered_item("bob@example.com")]);
    let mut h = sending_host();
    h.deny();
    assert_eq!(
        err_id(&send_rendered(&h, &json!({ "mailbox": "mb1", "items": one })).unwrap_err()),
        "mail.not_sender"
    );
    let mut h = rendering_host();
    for (headers, what) in [
        (json!([["From", "x@example.org"]]), "From"),
        (json!([["X-I3cm-Deposit-Id", "1"]]), "X-I3cm-Deposit-Id"),
        (json!([["Content-Type", "x"]]), "Content-Type"),
        (json!([["Bad Name", "x"]]), "Bad Name"),
    ] {
        let e = send_rendered(
            &h,
            &json!({ "mailbox": "mb1", "headers": headers, "items": one }),
        )
        .unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_params", "{what}");
        assert!(e.contains(what), "{e}");
    }
    let many: Vec<Value> = (0..21).map(|i| json!([format!("X-H{i}"), "v"])).collect();
    assert_eq!(
        err_id(
            &send_rendered(
                &h,
                &json!({ "mailbox": "mb1", "headers": many, "items": one })
            )
            .unwrap_err()
        ),
        "mail.bad_params"
    );
    // attachments: readable, with a file, not too large
    add_view(
        &h,
        "doc1",
        json!({ "id": "doc1", "parts": [], "content": { "filename": "a.pdf", "mediaType": "application/pdf" } }),
    );
    assert_eq!(
        err_id(
            &send_rendered(
                &h,
                &json!({ "mailbox": "mb1", "attachments": ["doc1"], "items": one })
            )
            .unwrap_err()
        ),
        "mail.not_readable"
    );
    h.may_read = Some(true);
    h.grants.push(("doc1".into(), "read".into(), true));
    h.grants.push(("doc2".into(), "read".into(), true));
    add_view(&h, "doc2", json!({ "id": "doc2", "parts": [] }));
    assert_eq!(
        err_id(
            &send_rendered(
                &h,
                &json!({ "mailbox": "mb1", "attachments": ["doc2"], "items": one })
            )
            .unwrap_err()
        ),
        "mail.no_content"
    );
    h.contents
        .push(("doc1".into(), vec![0; crate::import::MAX_ORIGINAL + 1]));
    assert_eq!(
        err_id(
            &send_rendered(
                &h,
                &json!({ "mailbox": "mb1", "attachments": ["doc1"], "items": one })
            )
            .unwrap_err()
        ),
        "mail.too_large"
    );
    // too many images in one item
    let mut item = rendered_item("bob@example.com");
    item["parts"]["images"] = json!((0..101).map(|i| json!({ "cid": format!("c{i}"), "filename": "a.png", "mediaType": "image/png", "data": PNG_1X1 })).collect::<Vec<_>>());
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "items": [item] })).unwrap();
    assert_eq!(
        out["results"][0]["error"]["error_id"],
        "mail.too_many_parts"
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn send_rendered_limits_items_and_checks_the_campaign() {
    let h = rendering_host();
    let items: Vec<Value> = (0..51)
        .map(|i| rendered_item(&format!("r{i}@example.com")))
        .collect();
    let e = send_rendered(&h, &json!({ "mailbox": "mb1", "items": items })).unwrap_err();
    assert_eq!(err_id(&e), "mail.too_many_items");
    let mut keyed = rendered_item("bob@example.com");
    keyed["key"] = json!("row-1");
    let one = json!([keyed]);
    // without a mailing module (nothing to read) the campaign is not released
    let e = send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "campaign": "c1", "items": one }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_not_released");
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 409);
    let mailing = |status: &str, dispatcher: Value| json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": { "status": status, "dispatcher": dispatcher } } ], "references": { "mailbox": ["mb1"] } });
    for m in [
        mailing("draft", json!("acct-person")),
        mailing("approved", json!("acct-other")),
        mailing("approved", json!({ "id": "acct-person" })),
    ] {
        h.views.borrow_mut().retain(|(i, _)| i != "c1");
        add_view(&h, "c1", m);
        assert_eq!(
            err_id(
                &send_rendered(
                    &h,
                    &json!({ "mailbox": "mb1", "campaign": "c1", "items": one })
                )
                .unwrap_err()
            ),
            "mail.campaign_not_released"
        );
    }
    // read in the caller's identity only: a mailing only the carrier reads is not released
    let mut g = rendering_host();
    g.hidden.push("c1".into());
    add_view(&g, "c1", mailing("approved", json!("acct-person")));
    assert_eq!(
        err_id(
            &send_rendered(
                &g,
                &json!({ "mailbox": "mb1", "campaign": "c1", "items": one })
            )
            .unwrap_err()
        ),
        "mail.campaign_not_released"
    );
    assert!(h.system_orders.borrow().is_empty());
    // approved, with the caller as dispatcher; every item of a campaign needs a key
    h.views.borrow_mut().retain(|(i, _)| i != "c1");
    add_view(&h, "c1", mailing("approved", json!("acct-person")));
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "campaign": "c1", "items": [keyed.clone(), rendered_item("carol@example.com"), keyed.clone()] })).unwrap();
    assert_eq!(out["results"][0]["id"], "id-m0");
    assert_eq!(
        out["results"][1]["error"]["error_id"], "mail.bad_params",
        "no key"
    );
    assert_eq!(
        out["results"][2]["error"]["error_id"], "mail.bad_params",
        "a key twice"
    );
    let so = sys_ops(&h);
    let m = &create(&so, "m0")["types"][MAIL];
    assert_eq!(m["campaign"], "c1");
    assert_eq!(m["campaignKey"], "row-1");
    assert_eq!(m["campaignSlot"], "c1|row-1", "unique in the room");
    // the same key again: the mail queued before (whatever its state), nothing new
    h.found.borrow_mut().push(("campaignSlot = 'c1|row-1' and queueMailbox = 'mb1'".into(), json!([ { "id": "other-room", "room": "r9" }, { "id": "mail-9", "room": "r1", "attributes": { "sendStatus": "failed", "messageId": "i3cm.9@example.org" } } ])));
    let before = h.system_orders.borrow().len();
    let out = send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "campaign": "c1", "items": one }),
    )
    .unwrap();
    assert_eq!(
        out["results"][0],
        json!({ "id": "mail-9", "messageId": "i3cm.9@example.org", "existing": true, "sendStatus": "failed" })
    );
    assert!(
        h.queries.borrow().iter().any(|(_, f)| f["where"]
            .as_str()
            .is_some_and(|w| w.contains("queueMailbox = 'mb1'") && w.contains("campaignSlot"))),
        "the mailbox is part of the lookup"
    );
    assert_eq!(h.system_orders.borrow().len(), before, "nothing written");
    // a refusal of the kernel fails the whole call
    let mut k = rendering_host();
    k.fail_system_order = Some(error("rights.denied", "no", json!({})));
    assert_eq!(err_id(&send_rendered(&k, &json!({ "mailbox": "mb1", "items": [rendered_item("a@example.com"), rendered_item("b@example.com")] })).unwrap_err()), "rights.denied");
    assert_eq!(
        err_id(&send_rendered(&h, &json!({ "mailbox": "nope", "items": one })).unwrap_err()),
        "mail.not_a_mailbox"
    );
    assert_eq!(
        err_id(&send_rendered(&h, &json!({ "mailbox": "mb1", "items": [] })).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn a_failed_rendered_mail_is_queued_again_unchanged() {
    let mut h = sending_host();
    h.grants.push(("p1".into(), "write@mail:Mail".into(), true));
    h.grants
        .push(("p1".into(), "write@dms:Document".into(), true));
    add_view(
        &h,
        "p1",
        json!({ "id": "p1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "failed", "prerendered": true, "campaign": "c1", "messageId": "i3cm.7@example.org", "contentHash": "mailv2:abc", "sendAttempts": 3, "sendError": "x" } } ],
        "content": { "filename": "mail.eml", "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
    );
    assert_eq!(
        err_id(&send(&h, &json!({ "id": "p1" })).unwrap_err()),
        "mail.campaign_not_released",
        "the campaign is checked again"
    );
    add_view(
        &h,
        "c1",
        json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": { "status": "approved", "dispatcher": "acct-person" } } ], "references": { "mailbox": ["mb1"] } }),
    );
    let out = send(&h, &json!({ "id": "p1" })).unwrap();
    assert_eq!(out["messageId"], "i3cm.7@example.org");
    assert_eq!(out["sendStatus"], "queued");
    let ops = h.system_orders.borrow()[0].as_array().unwrap().clone();
    assert_eq!(
        ops.len(),
        3,
        "only the state and the order, no new content: {ops:?}"
    );
    let a = &ops[0]["types"][MAIL];
    assert_eq!(a["sendStatus"], "draft");
    assert!(a["sendAttempts"].is_null());
    assert_eq!(a["sendError"], Value::Null);
    let o = attach_of(&ops, "p1", crate::order::SEND_ORDER).unwrap();
    assert_eq!(o["values"]["bulk"], true, "a mail of a campaign");
    assert_eq!(o["values"]["lane"], "mb1");
}

#[test]
fn only_the_module_writes_campaign_fields_and_only_drafts_get_a_letterhead() {
    let mut h = sending_host();
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "parts": [ { "type": MAIL, "attributes": { "campaign": "c1", "prerendered": true, "inWindow": false } } ] }),
    );
    for (k, v) in [
        ("campaign", json!("c2")),
        ("campaign", json!(null)),
        ("campaignKey", json!("k")),
        ("campaignSlot", json!("|k")),
        ("prerendered", json!(false)),
        ("inWindow", json!(true)),
        ("queueMailbox", json!("mb1")),
        ("archive", json!(true)),
        ("sentCopy", json!(true)),
    ] {
        let p = json!({ "phase": "before", "id": "m1", "op": { "op": "update", "types": { MAIL: { k: v } } } });
        let e = check_mail(&h, &p).unwrap_err();
        assert_eq!(err_id(&e), "mail.module_only", "{k}");
    }
    // written back unchanged (a client saving the whole object): passes
    assert!(check_mail(&h, &json!({ "phase": "before", "id": "m1", "op": { "op": "update", "types": { MAIL: { "campaign": "c1", "prerendered": true, "inWindow": false, "campaignKey": null } } } })).is_ok());
    assert_eq!(err_id(&check_mail(&h, &json!({ "phase": "before", "op": { "op": "create", "types": { MAIL: { "prerendered": true } } } })).unwrap_err()), "mail.module_only");
    // a stored value that cannot be read fails the hook with that error
    h.system_hidden.push("m1".into());
    assert_eq!(err_id(&check_mail(&h, &json!({ "phase": "before", "id": "m1", "op": { "op": "update", "types": { MAIL: { "campaign": "c1" } } } })).unwrap_err()), "object.not_found");
    h.system_hidden.clear();
    // a mail of a campaign is the mailing module's: other writers change nothing, its carrier may
    let title = json!({ "phase": "before", "id": "m1", "op": { "op": "update", "types": { MAIL: { "title": "x" } } } });
    h.grants
        .push(("m1".into(), "create@mail:CampaignWrite".into(), false));
    assert_eq!(
        err_id(&check_mail(&h, &title).unwrap_err()),
        "mail.module_only"
    );
    h.grants
        .push(("m1".into(), "create@mail:CampaignWrite".into(), true));
    assert!(check_mail(&h, &title).is_ok());
    h.system = true;
    assert!(check_mail(&h, &json!({ "phase": "before", "op": { "op": "create", "types": { MAIL: { "campaign": "c1", "prerendered": true } } } })).is_ok());
    add_view(&h, "d1", draft_view("draft"));
    add_view(
        &h,
        "s1",
        json!({ "id": "s1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "sent" } } ] }),
    );
    let link = |id: &str| json!({ "phase": "commit", "id": id, "triggers": [ { "on": "link", "end": "letterhead", "other": "lh1" } ] });
    assert!(check_mail(&h, &link("d1")).is_ok());
    assert_eq!(
        err_id(&check_mail(&h, &link("s1")).unwrap_err()),
        "mail.not_a_draft"
    );
}

#[test]
fn a_letterhead_with_a_remote_reference_or_without_name_is_refused() {
    let h = Fake::new();
    let hook = |a: Value| json!({ "phase": "before", "id": "lh1", "op": { "op": "create", "types": { LETTERHEAD: a } } });
    assert!(check_letterhead(&h, &hook(json!({ "name": "A", "html": "<img src=\"logo.png\"><link rel=\"stylesheet\" href=\"a.css\">{{ content }}" }))).is_ok(), "missing files are checked when a mail is built");
    assert!(check_letterhead(&h, &hook(json!({ "name": "A", "html": "<p style=\"background: url(bg.png)\">{{ content }}</p><style>td { background: url('img/tile.png') }</style>" }))).is_ok(), "local CSS images are stood in for");
    for html in [
        "<img src=\"https://e.example/a.png\">{{ content }}",
        "<p style=\"background: url(https://e.example/a.png)\">{{ content }}</p>",
        "<link rel=\"stylesheet\" href=\"https://e.example/a.css\">{{ content }}",
    ] {
        let e = check_letterhead(&h, &hook(json!({ "name": "A", "html": html }))).unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_letterhead", "{html}");
        assert!(e.contains("remote"), "{e}");
    }
    assert_eq!(
        err_id(
            &check_letterhead(&h, &hook(json!({ "name": " ", "html": "{{ content }}" })))
                .unwrap_err()
        ),
        "mail.bad_letterhead"
    );
    assert_eq!(
        err_id(&check_letterhead(&h, &hook(json!({ "html": "{{ content }}" }))).unwrap_err()),
        "mail.bad_letterhead"
    );
}

#[test]
fn reply_from_only_the_mailbox() {
    let h = sending_host();
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "parts": [ { "type": MAIL, "attributes": { "from": "anna@example.org", "to": ["me@example.org"], "receivedAt": "2026-11-26T09:00:00Z" } } ], "references": { "mailbox": ["mb1"] } }),
    );
    let r = reply(&h, &json!({ "id": "m1" })).unwrap();
    assert!(
        String::from_utf8(B64.decode(r["eml"].as_str().unwrap()).unwrap())
            .unwrap()
            .starts_with("From: office@example.org\r\n")
    );
    assert!(r["warnings"].as_array().unwrap().is_empty());
    let mut g = sending_host();
    g.hidden.push("mb1".into());
    add_view(
        &g,
        "m1",
        json!({ "id": "m1", "parts": [ { "type": MAIL, "attributes": { "from": "anna@example.org", "to": ["me@example.org"], "receivedAt": "2026-11-26T09:00:00Z" } } ], "references": { "mailbox": ["mb1"] } }),
    );
    let r = reply(&g, &json!({ "id": "m1" })).unwrap();
    assert!(
        String::from_utf8(B64.decode(r["eml"].as_str().unwrap()).unwrap())
            .unwrap()
            .starts_with("From: unknown@i3cm.invalid\r\n")
    );
    assert_eq!(r["warnings"][0]["error_id"], "mail.not_a_mailbox");
}

#[test]
fn compose_with_only_bcc_says_undisclosed_recipients_and_send_returns_warnings() {
    let h = sending_host();
    let out = compose(
        &h,
        &json!({ "mailbox": "mb1", "bcc": ["dave@example.com"], "subject": "Hi", "markdown": "x" }),
    )
    .unwrap();
    let text = String::from_utf8(B64.decode(out["eml"].as_str().unwrap()).unwrap()).unwrap();
    assert!(
        text.contains("To: undisclosed-recipients:;\r\n") && !text.contains("dave@example.com"),
        "{text}"
    );
    let h = letterhead_host("Hi");
    let out = send(&h, &json!({ "id": "d1" })).unwrap();
    assert!(out["warnings"].is_array(), "{out}");
}

#[test]
fn send_rate_is_at_most_600() {
    let h = Fake::new();
    let hook = |v: Value| json!({ "phase": "before", "id": "mb1", "op": { "op": "update", "types": { MAILBOX: { "sendRate": v } } } });
    assert!(check_mailbox_room(&h, &hook(json!(600))).is_ok());
    assert_eq!(
        err_id(&check_mailbox_room(&h, &hook(json!(601))).unwrap_err()),
        "mail.bad_send_rate"
    );
}

/// `n` mails of mb1 in the window, as a query of the carrier answers them.
fn window_of(n: usize) -> Value {
    json!((0..n).map(|i| json!({ "id": format!("w{i}"), "attributes": { "sendStatus": "queued", "inWindow": true } })).collect::<Vec<_>>())
}

fn plain_draft() -> Value {
    let mut d = draft_view("draft");
    d["references"] = json!({ "mailbox": ["mb1"] });
    d
}

const IN_WINDOW: &str = "inWindow = true and queueMailbox = 'mb1'";
const WAITING: &str = "inWindow = false and queueMailbox = 'mb1'";

fn window_update(h: &Fake, id: &str) -> Option<Value> {
    sys_ops(h)
        .into_iter()
        .rev()
        .find(|o| {
            o["op"] == "update" && o["id"] == id && o["types"][MAIL].get("inWindow").is_some()
        })
        .map(|o| o["types"][MAIL].clone())
}

#[test]
fn a_sent_mail_enters_the_window_while_there_is_a_place() {
    // the window of the queue of earlier versions (`send` places orders since 0.16); default 10: nine in the window, the tenth enters
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(9)));
    assert!(crate::window::enter(&h, "d1", "mb1", None).unwrap());
    let w = window_update(&h, "d1").unwrap();
    assert_eq!(w, json!({ "inWindow": true, "queueMailbox": "mb1" }));
    assert!(h.queries.borrow().iter().any(|(t, f)| {
        t == &format!("system:{MAIL}")
            && f["where"]
                .as_str()
                .unwrap()
                .contains("sendStatus = 'queued'")
    }));
    // the window full: it waits queued
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(10)));
    assert!(!crate::window::enter(&h, "d1", "mb1", None).unwrap());
    assert_eq!(window_update(&h, "d1").unwrap()["inWindow"], false);
    // a window of 2 set at the mailbox
    let h = sending_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["sendWindow"] = json!(2);
    add_view(&h, "d1", plain_draft());
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(2)));
    assert!(!crate::window::enter(&h, "d1", "mb1", None).unwrap());
}

#[test]
fn send_and_send_rendered_leave_the_window_of_earlier_versions_alone() {
    // the kernel's filter `readyToSend` is the send window of orders: nothing is counted or written
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(9)));
    let out = send(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(out["state"], "waiting");
    assert!(out.get("inWindow").is_none());
    let h2 = rendering_host();
    h2.found.borrow_mut().push((IN_WINDOW.into(), window_of(9)));
    send_rendered(&h2, &json!({ "mailbox": "mb1", "items": [rendered_item("a@example.com"), rendered_item("b@example.com")] })).unwrap();
    for f in [&h, &h2] {
        assert!(
            !f.queries
                .borrow()
                .iter()
                .any(|(_, q)| q["where"].as_str().is_some_and(|w| w.contains("inWindow"))),
            "the window is not read"
        );
        assert!(
            sys_ops(f)
                .iter()
                .all(|o| o["types"][MAIL].get("inWindow").is_none()),
            "nor written"
        );
    }
    let ops = sys_ops(&h2);
    assert_eq!(create(&ops, "m1")["types"][MAIL]["queueMailbox"], "mb1");
    for m in ["m0", "m1"] {
        assert!(
            attach_of(&ops, m, crate::order::SEND_ORDER).is_some(),
            "{m}"
        );
    }
}

#[test]
fn a_report_frees_the_place_for_the_oldest_waiting_mail() {
    let h = queued_host(true);
    let mut full = window_of(9);
    full.as_array_mut()
        .unwrap()
        .push(json!({ "id": "d1", "attributes": { "inWindow": true } }));
    h.found.borrow_mut().push((IN_WINDOW.into(), full));
    h.found.borrow_mut().push((WAITING.into(), json!([
        { "id": "late", "attributes": { "queuedAt": "2026-11-29T10:00:00Z", "inWindow": false } },
        { "id": "early", "attributes": { "queuedAt": "2026-11-29T09:00:00Z", "inWindow": false } } ])));
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert_eq!(
        window_update(&h, "d1").unwrap()["inWindow"],
        false,
        "the reported mail leaves"
    );
    assert_eq!(
        window_update(&h, "early").unwrap()["inWindow"],
        true,
        "the oldest waiting enters"
    );
    assert!(window_update(&h, "late").is_none());
    assert_eq!(h.system_orders.borrow().len(), 1, "one order");
    // a failed report frees the place as well
    let h = queued_host(true);
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([ { "id": "early", "attributes": { "queuedAt": "2026-11-29T09:00:00Z" } } ]),
    ));
    sent(
        &h,
        &json!({ "id": "d1", "status": "failed", "error": "550" }),
    )
    .unwrap();
    assert_eq!(window_update(&h, "early").unwrap()["inWindow"], true);
}

#[test]
fn a_retried_mail_goes_to_the_back_of_the_queue_and_the_window_never_grows() {
    // an outage: the window is full (d1 among the ten), d1 is retried
    let h = queued_host(true);
    let mut full = window_of(9);
    full.as_array_mut()
        .unwrap()
        .push(json!({ "id": "d1", "attributes": { "inWindow": true } }));
    h.found.borrow_mut().push((IN_WINDOW.into(), full));
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([
        { "id": "early", "attributes": { "queuedAt": "2026-11-29T09:00:00Z" } },
        { "id": "later", "attributes": { "queuedAt": "2026-11-29T09:30:00Z" } } ]),
    ));
    let out = sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "error": "451" }),
    )
    .unwrap();
    assert_eq!(out["sendStatus"], "queued");
    let ops = sys_ops(&h);
    let d = &ops
        .iter()
        .find(|o| o["op"] == "update" && o["id"] == "d1")
        .unwrap()["types"][MAIL];
    assert_eq!(d["inWindow"], false, "out of the window");
    assert_eq!(
        d["queuedAt"], "2026-11-29T18:00:00Z",
        "at the back of the queue: {d}"
    );
    assert!(d["retryAfter"].is_string());
    let moved_in: Vec<_> = ops
        .iter()
        .filter(|o| o["op"] == "update" && o["types"][MAIL]["inWindow"] == true)
        .collect();
    assert_eq!(
        moved_in.len(),
        1,
        "one out, one in: the window stays at ten"
    );
    assert_eq!(moved_in[0]["id"], "early");
    // every mail of the window counts, also one waiting for its retry
    assert!(h.queries.borrow().iter().any(|(_, f)| {
        f["where"]
            .as_str()
            .is_some_and(|w| w.contains(IN_WINDOW) && !w.contains("retryAfter"))
    }));
}

#[test]
fn the_oldest_waiting_mails_are_found_beyond_one_page() {
    // more than one page waits (next is set): one place is free, the cut-off is the oldest of the
    // page, and the mails queued before it are read again
    let h = queued_host(true);
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(9)));
    h.found.borrow_mut().push((
        "queuedAt < '".into(),
        json!([ { "id": "oldest", "attributes": { "queuedAt": "2026-11-29T08:00:00Z" } } ]),
    ));
    h.found.borrow_mut().push((
        WAITING.into(),
        json!({ "items": [
        { "id": "b", "attributes": { "queuedAt": "2026-11-29T11:00:00Z" } },
        { "id": "a", "attributes": { "queuedAt": "2026-11-29T10:00:00Z" } } ], "next": "b" }),
    ));
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert_eq!(
        window_update(&h, "oldest").unwrap()["inWindow"],
        true,
        "the oldest, beyond the first page"
    );
    assert!(window_update(&h, "a").is_none() && window_update(&h, "b").is_none());
}

#[test]
fn hooks_repair_the_window_of_earlier_versions() {
    // a larger window: the hook after the mailbox update fills it
    let h = sending_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["sendWindow"] = json!(20);
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(10)));
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([ { "id": "early", "attributes": { "queuedAt": "2026-11-29T09:00:00Z" } } ]),
    ));
    fill_window(&h, &json!({ "phase": "after", "on": "update", "type": MAILBOX, "id": "mb1", "op": { "op": "update", "types": { MAILBOX: { "sendWindow": 20 } } } })).unwrap();
    assert_eq!(window_update(&h, "early").unwrap()["inWindow"], true);
    // an update without sendWindow does nothing
    let g = sending_host();
    fill_window(&g, &json!({ "phase": "after", "id": "mb1", "op": { "op": "update", "types": { MAILBOX: { "name": "x" } } } })).unwrap();
    assert!(g.system_orders.borrow().is_empty());
}

#[test]
fn waiting_mails_are_read_one_page_at_most() {
    let h = queued_host(true);
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([ { "id": "w", "attributes": { "queuedAt": "2026-11-29T08:00:00Z" } } ]),
    ));
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    let q = h.queries.borrow();
    let waiting: Vec<_> = q
        .iter()
        .filter(|(_, f)| f["where"].as_str().is_some_and(|w| w.contains(WAITING)))
        .collect();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].1["limit"], 100);
}

fn waiting_mails(n: usize) -> Value {
    json!((0..n).map(|i| json!({ "id": format!("v{i:02}"), "attributes": { "queuedAt": format!("2026-11-29T09:{i:02}:00Z") } })).collect::<Vec<_>>())
}

#[test]
fn one_fill_moves_at_most_ten_mails_in_and_new_mails_stay_behind() {
    // the window grows from 10 to 100 while 30 mails wait: ten move in, the oldest
    let h = sending_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["sendWindow"] = json!(100);
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(10)));
    h.found
        .borrow_mut()
        .push((WAITING.into(), waiting_mails(30)));
    fill_window(&h, &json!({ "phase": "after", "id": "mb1", "op": { "op": "update", "types": { MAILBOX: { "sendWindow": 100 } } } })).unwrap();
    let moved: Vec<String> = sys_ops(&h)
        .iter()
        .filter(|o| o["types"][MAIL]["inWindow"] == true)
        .map(|o| o["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        moved,
        (0..10).map(|i| format!("v{i:02}")).collect::<Vec<_>>()
    );
    // a mail queued meanwhile waits behind the ones still waiting
    let h = sending_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["sendWindow"] = json!(100);
    add_view(&h, "d1", plain_draft());
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(10)));
    h.found
        .borrow_mut()
        .push((WAITING.into(), waiting_mails(30)));
    assert!(!crate::window::enter(&h, "d1", "mb1", None).unwrap());
    // with fewer waiting than places, it enters after them
    let h = sending_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["sendWindow"] = json!(100);
    add_view(&h, "d1", plain_draft());
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(10)));
    h.found
        .borrow_mut()
        .push((WAITING.into(), waiting_mails(5)));
    assert!(crate::window::enter(&h, "d1", "mb1", None).unwrap());
}

#[test]
fn a_cancel_call_writes_at_most_fifty_objects() {
    // three in the window and 47 waiting of the campaign; three other mails take the places, and the
    // campaign is created cancelled: 46 mails are cancelled in this call
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    let ids = |p: &str, n: usize, v: bool| {
        json!((0..n).map(|i| json!({ "id": format!("{p}{i:02}"), "_version": 1, "attributes": { "inWindow": v } })).collect::<Vec<_>>())
    };
    h.found.borrow_mut().push((
        format!("{CAMPAIGN_QUEUED} and (inWindow.empty() or inWindow = true)"),
        ids("c", 3, true),
    ));
    h.found.borrow_mut().push((
        format!("{CAMPAIGN_QUEUED} and inWindow = false"),
        ids("q", 47, false),
    ));
    h.found.borrow_mut().push((
        IN_WINDOW.into(),
        json!([ { "id": "c00" }, { "id": "c01" }, { "id": "c02" } ]),
    ));
    h.found
        .borrow_mut()
        .push((WAITING.into(), waiting_mails(3)));
    let out = cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap();
    assert_eq!(
        out,
        json!({ "cancelled": 46, "failing": 0, "started": 0, "unclear": 0, "more": true })
    );
    let ops = sys_ops(&h);
    assert_eq!(ops.len(), 50, "the campaign, 46 cancelled, 3 moved in");
    assert!(
        ops.iter()
            .any(|o| o["op"] == "create" && o["types"][CAMPAIGN]["cancelled"] == true)
    );
    for c in ["c00", "c01", "c02", "q00", "q42"] {
        assert!(
            ops.iter()
                .any(|o| o["id"] == c && o["types"][MAIL]["sendStatus"] == "cancelled"),
            "{c}"
        );
    }
    assert!(
        !ops.iter().any(|o| o["id"] == "q43"),
        "left for the next call"
    );
    assert_eq!(
        h.system_orders.borrow().last().unwrap()["expectVersions"]
            .as_object()
            .unwrap()
            .len(),
        46
    );
}

#[test]
fn send_rendered_asks_at_the_room_and_keeps_only_upload_handles() {
    // the room cannot be read, but creating mails there is granted (asked at a room, `may` answers
    // as an order creating there would); beside the mailbox it is not (since WIT 0.10 that would
    // mean every room the mailbox lies in, its work room too)
    let mut h = rendering_host();
    h.grants
        .push(("mb1".into(), "create@mail:Mail".into(), false));
    h.hidden.push("r1".into());
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "items": [rendered_item("a@example.com"), rendered_item("b@example.com")] })).unwrap();
    assert_eq!(out["results"][1]["id"], "id-m1");
    let ops = sys_ops(&h);
    let contents: Vec<_> = ops.iter().filter(|o| o["op"] == "content").collect();
    assert!(
        contents
            .iter()
            .all(|c| c["upload"].is_string() && c.get("base64").is_none())
    );
    // a concurrent call queued the key: the call fails, nothing stays
    let mut k = rendering_host();
    k.conflicts =
        Some(json!([ { "error_id": "integrity.not_unique", "attribute": "campaignSlot" } ]));
    let mut item = rendered_item("a@example.com");
    item["key"] = json!("row-1");
    assert_eq!(
        err_id(&send_rendered(&k, &json!({ "mailbox": "mb1", "items": [item] })).unwrap_err()),
        "mail.duplicate"
    );
}

#[test]
fn a_failed_mail_whose_letterhead_was_deleted_is_not_built_without_it() {
    let h = sending_host();
    let mut d = plain_draft();
    d["parts"][0]["attributes"]["sendStatus"] = json!("failed");
    d["parts"][0]["attributes"]["letterheadName"] = json!("Club");
    add_view(&h, "d1", d);
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead");
}

#[test]
fn the_compose_error_texts_mail_relies_on() {
    use i3cm_text::compose::{Assets, Body, ErrorKind, Format, Images, render};
    let embed = |html: &str| {
        let mut b = Body::new(Format::Html, html);
        b.images = Images::Embed;
        render(&b, &Value::Null, &Assets::default()).unwrap_err()
    };
    let e = embed("<img src=\"logo.png\">");
    assert_eq!(
        (e.kind, e.message.as_str()),
        (ErrorKind::Asset, "image logo.png: is not among the assets")
    );
    let e = embed("<p style=\"background: url(bg.png)\">x</p>");
    assert_eq!(
        (e.kind, e.message.as_str()),
        (ErrorKind::Asset, "CSS url(bg.png): is not among the assets")
    );
    let e = embed("<link rel=\"stylesheet\" href=\"a.css\">x");
    assert_eq!(
        (e.kind, e.message.as_str()),
        (ErrorKind::Asset, "stylesheet a.css is not among the assets")
    );
    for html in [
        "<img src=\"https://e.example/a.png\">",
        "<p style=\"background: url(https://e.example/a.png)\">x</p>",
        "<link rel=\"stylesheet\" href=\"https://e.example/a.css\">x",
    ] {
        let e = embed(html);
        assert_eq!(e.kind, ErrorKind::Asset, "{html}");
        assert!(
            e.message.contains("remote reference"),
            "{html}: {}",
            e.message
        );
    }
}

#[test]
fn send_window_is_a_whole_number_from_1_to_1000_and_written_only_by_the_module() {
    let h = Fake::new();
    let hook = |v: Value| json!({ "phase": "before", "id": "mb1", "op": { "op": "update", "types": { MAILBOX: { "sendWindow": v } } } });
    for ok in [json!(1), json!(1000), Value::Null] {
        assert!(check_mailbox_room(&h, &hook(ok.clone())).is_ok(), "{ok}");
    }
    for bad in [json!(0), json!(1001), json!(2.5), json!("10")] {
        assert_eq!(
            err_id(&check_mailbox_room(&h, &hook(bad.clone())).unwrap_err()),
            "mail.bad_send_window",
            "{bad}"
        );
    }
    assert_eq!(crate::window::size(&Map::new()), 10);
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "parts": [ { "type": MAIL, "attributes": {} } ] }),
    );
    for k in ["inWindow", "queueMailbox"] {
        let p = json!({ "phase": "before", "id": "m1", "op": { "op": "update", "types": { MAIL: { k: true } } } });
        assert_eq!(
            err_id(&check_mail(&h, &p).unwrap_err()),
            "mail.module_only",
            "{k}"
        );
    }
}

#[test]
fn too_many_parts_is_a_limit_with_status_400() {
    let h = rendering_host();
    let docs: Vec<String> = (0..51).map(|i| format!("doc{i}")).collect();
    let e = send_rendered(&h, &json!({ "mailbox": "mb1", "attachments": docs, "items": [rendered_item("a@example.com")] })).unwrap_err();
    assert_eq!(err_id(&e), "mail.too_many_parts");
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 400);
    let mut item = rendered_item("bob@example.com");
    item["parts"]["images"] = json!((0..101).map(|i| json!({ "cid": format!("c{i}"), "filename": "a.png", "mediaType": "image/png", "data": PNG_1X1 })).collect::<Vec<_>>());
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "items": [item] })).unwrap();
    assert_eq!(out["results"][0]["error"]["status"], 400);
}

#[test]
fn a_retried_mail_in_a_quiet_mailbox_re_enters_at_once() {
    // the only queued mail of the mailbox, window 10: after the retry it is in the window again
    let h = queued_host(true);
    h.found.borrow_mut().push((
        IN_WINDOW.into(),
        json!([ { "id": "d1", "attributes": { "inWindow": true } } ]),
    ));
    sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "error": "451" }),
    )
    .unwrap();
    let ops = sys_ops(&h);
    let d = &ops
        .iter()
        .find(|o| o["op"] == "update" && o["id"] == "d1")
        .unwrap()["types"][MAIL];
    assert_eq!(d["inWindow"], true, "{d}");
    assert!(
        d["retryAfter"].is_string(),
        "waits for its retry in the filter"
    );
    assert_eq!(d["queuedAt"], "2026-11-29T18:00:00Z");
    // a sent or failed report leaves the window for good
    let h = queued_host(true);
    sent(
        &h,
        &json!({ "id": "d1", "status": "failed", "error": "550" }),
    )
    .unwrap();
    assert_eq!(window_update(&h, "d1").unwrap()["inWindow"], false);
}

#[test]
fn send_rendered_refuses_an_empty_subject() {
    let h = rendering_host();
    let mut a = rendered_item("a@example.com");
    a["subject"] = json!("");
    let mut b = rendered_item("b@example.com");
    b["subject"] = json!("  \t ");
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "items": [a, b] })).unwrap();
    for i in 0..2 {
        assert_eq!(out["results"][i]["error"]["error_id"], "mail.bad_params");
        assert_eq!(out["results"][i]["error"]["params"]["param"], "subject");
    }
}

#[test]
fn send_rendered_refuses_calls_over_2_mb() {
    let mut h = rendering_host();
    let big = "x".repeat(1024 * 1024);
    let item = |to: &str| json!({ "to": [to], "subject": "s", "parts": { "text": big, "html": "<p>x</p>" } });
    let e = send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "items": [item("a@example.com"), item("b@example.com")] }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.too_many_items");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["status"], 400);
    assert_eq!(v["params"]["limit"], 2 * 1024 * 1024);
    assert!(
        h.system_orders.borrow().is_empty() && h.uploads.as_ref().unwrap().borrow().len() <= 1,
        "nothing built"
    );
    // an attachment counts once per item
    h.may_read = Some(true);
    h.grants.push(("doc1".into(), "read".into(), true));
    add_view(
        &h,
        "doc1",
        json!({ "id": "doc1", "parts": [], "content": { "filename": "a.pdf", "mediaType": "application/pdf" } }),
    );
    h.contents.push(("doc1".into(), vec![0; 300 * 1024]));
    let items: Vec<Value> = (0..5)
        .map(|i| rendered_item(&format!("r{i}@example.com")))
        .collect();
    assert!(
        send_rendered(
            &h,
            &json!({ "mailbox": "mb1", "attachments": ["doc1"], "items": items })
        )
        .is_ok(),
        "5 × 400 KB"
    );
    let items: Vec<Value> = (0..5)
        .map(|i| rendered_item(&format!("r{i}@example.com")))
        .collect();
    let mut more = items.clone();
    more.push(rendered_item("r9@example.com"));
    assert_eq!(
        err_id(
            &send_rendered(
                &h,
                &json!({ "mailbox": "mb1", "attachments": ["doc1"], "items": more })
            )
            .unwrap_err()
        ),
        "mail.too_many_items",
        "6 × 400 KB"
    );
}

#[test]
fn an_item_over_2_mb_fails_alone() {
    let h = rendering_host();
    // 1 600 000 bytes of text are 2 133 336 as base64: over the limit
    let big = json!({ "to": ["a@example.com"], "subject": "s", "parts": { "text": "x".repeat(1_600_000) } });
    let out = send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "items": [big, rendered_item("b@example.com")] }),
    )
    .unwrap();
    assert_eq!(
        out["results"][0]["error"]["error_id"],
        "mail.item_too_large"
    );
    assert_eq!(out["results"][0]["error"]["status"], 400);
    assert_eq!(out["results"][0]["error"]["params"]["size"], 2_133_336);
    assert_eq!(out["results"][1]["id"], "id-m1", "the others go on");
    // 1 500 000 bytes are 2 000 000 as base64: within it
    let fits = json!({ "to": ["a@example.com"], "subject": "s", "parts": { "text": "x".repeat(1_500_000) } });
    assert!(send_rendered(&h, &json!({ "mailbox": "mb1", "items": [fits] })).unwrap()["results"][0]["id"].is_string());
}

#[test]
fn items_bring_their_own_headers_after_those_of_the_call() {
    let h = rendering_host();
    let mut a = rendered_item("a@example.com");
    a["headers"] = json!([
        ["List-Unsubscribe", "<https://e.example/u/a>"],
        ["X-Row", "17"]
    ]);
    let mut too_many = rendered_item("b@example.com");
    too_many["headers"] = json!(
        (0..6)
            .map(|i| json!([format!("X-H{i}"), "v"]))
            .collect::<Vec<_>>()
    );
    let mut deposit = rendered_item("c@example.com");
    deposit["headers"] = json!([["X-I3cm-Deposit-Id", "1"]]);
    let mut reserved = rendered_item("d@example.com");
    reserved["headers"] = json!([["From", "x@example.org"]]);
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "headers": [["X-Campaign", "c"]], "items": [a, too_many, deposit, reserved] })).unwrap();
    assert_eq!(out["results"][0]["id"], "id-m0");
    for i in 1..4 {
        assert_eq!(
            out["results"][i]["error"]["error_id"], "mail.bad_params",
            "{i}"
        );
        assert_eq!(
            out["results"][i]["error"]["params"]["param"], "items[].headers",
            "{i}"
        );
    }
    let text = stored_sys(&h, "m0");
    let call = text.find("X-Campaign: c\r\n").unwrap();
    let own = text
        .find("List-Unsubscribe: <https://e.example/u/a>\r\n")
        .unwrap();
    assert!(call < own && text.contains("X-Row: 17\r\n"), "{text}");
    // 20 of the call and 5 of the item: 25, the most one message takes
    let call: Vec<Value> = (0..20).map(|i| json!([format!("X-C{i}"), "v"])).collect();
    let mut five = rendered_item("e@example.com");
    five["headers"] = json!(
        (0..5)
            .map(|i| json!([format!("X-I{i}"), "v"]))
            .collect::<Vec<_>>()
    );
    h.next_operation();
    assert!(
        send_rendered(
            &h,
            &json!({ "mailbox": "mb1", "headers": call, "items": [five] })
        )
        .unwrap()["results"][0]["id"]
            .is_string()
    );
}

fn mailing_of(h: &Fake, status: &str, dispatcher: &str) {
    h.views.borrow_mut().retain(|(i, _)| i != "c1");
    add_view(
        h,
        "c1",
        json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": { "status": status, "dispatcher": dispatcher } } ], "references": { "mailbox": ["mb1"] } }),
    );
}

const CAMPAIGN_QUEUED: &str = "campaign = 'c1' and queueMailbox = 'mb1' and sendStatus = 'queued'";

#[test]
fn cancel_campaign_cancels_the_queued_mails_in_chunks() {
    let h = rendering_host();
    // only the dispatcher, whatever the status of the mailing
    assert_eq!(
        err_id(&cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
    mailing_of(&h, "approved", "acct-other");
    let e = cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_campaign_dispatcher");
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 404);
    mailing_of(&h, "draft", "acct-person");
    assert_eq!(
        cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap(),
        json!({ "cancelled": 0, "failing": 0, "started": 0, "unclear": 0, "more": false })
    );
    // nothing queued: the campaign alone is created, cancelled
    let so = sys_ops(&h);
    assert_eq!(so.len(), 1, "{so:?}");
    assert_eq!(so[0]["op"], "create");
    assert_eq!(
        so[0]["types"][CAMPAIGN],
        json!({ "mailing": "c1", "queueMailbox": "mb1", "slot": "c1|mb1", "cancelled": true })
    );
    assert_eq!(so[0]["room"], "r1", "in the room of the mailbox");
    // from now on it is found (the kernel's next read sees it)
    h.found.borrow_mut().push((
        "slot = 'c1|mb1'".into(),
        json!([ { "id": "camp1", "_version": 4, "attributes": { "mailing": "c1", "cancelled": false } } ]),
    ));
    // the right to create mails beside the mailbox, as for sendRendered
    let mut g = sending_host();
    g.deny();
    mailing_of(&g, "approved", "acct-person");
    assert_eq!(
        err_id(&cancel_campaign(&g, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err()),
        "mail.not_sender"
    );
    // in-window mails first, then waiting ones; a mail changed since the query is left out
    let queued = |id: &str, v: i64| json!({ "id": id, "_version": v, "parts": [ { "type": MAIL, "attributes": { "sendStatus": "queued", "campaign": "c1" } } ] });
    add_view(&h, "q1", queued("q1", 3));
    add_view(&h, "q2", queued("q2", 1));
    h.found.borrow_mut().push((
        format!("{CAMPAIGN_QUEUED} and (inWindow.empty() or inWindow = true)"),
        json!([ { "id": "q1", "_version": 3 } ]),
    ));
    h.found.borrow_mut().push((
        format!("{CAMPAIGN_QUEUED} and inWindow = false"),
        json!({ "items": [ { "id": "q2", "_version": 1 } ], "next": "q2" }),
    ));
    h.found
        .borrow_mut()
        .push((IN_WINDOW.into(), json!([ { "id": "q1" }, { "id": "x1" } ])));
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([
        { "id": "q2", "attributes": { "queuedAt": "2026-11-29T08:00:00Z", "campaign": "c1" } },
        { "id": "q9", "attributes": { "queuedAt": "2026-11-29T08:30:00Z", "campaign": "c1" } },
        { "id": "w1", "attributes": { "queuedAt": "2026-11-29T09:00:00Z", "campaign": "c2" } } ]),
    ));
    add_view(
        &h,
        "c2",
        json!({ "id": "c2", "parts": [ { "type": "massmail:Mailing", "attributes": { "status": "approved" } } ] }),
    );
    let out = cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap();
    assert_eq!(
        out,
        json!({ "cancelled": 2, "failing": 0, "started": 0, "unclear": 0, "more": true })
    );
    let orders = h.system_orders.borrow().clone();
    let last = orders.last().unwrap();
    assert_eq!(
        last["expectVersions"],
        json!({ "q1": 3, "q2": 1, "camp1": 4 }),
        "versions as queried"
    );
    let ops = sys_ops(&h);
    for q in ["q1", "q2"] {
        assert!(
            ops.iter()
                .any(|o| o["id"] == q && o["types"][MAIL]["sendStatus"] == "cancelled"),
            "{q}"
        );
    }
    assert_eq!(
        window_update(&h, "w1").unwrap()["inWindow"],
        true,
        "a waiting mail of another campaign moves in"
    );
    assert!(
        window_update(&h, "q2").is_none() && window_update(&h, "q9").is_none(),
        "none of the cancelled campaign"
    );
    let q = h.queries.borrow();
    let first = q
        .iter()
        .rposition(|(_, f)| {
            f["where"]
                .as_str()
                .is_some_and(|w| w.starts_with(CAMPAIGN_QUEUED) && w.ends_with("inWindow = true)"))
        })
        .unwrap();
    let second = q
        .iter()
        .rposition(|(_, f)| {
            f["where"]
                .as_str()
                .is_some_and(|w| w.starts_with(CAMPAIGN_QUEUED) && w.contains("inWindow = false"))
        })
        .unwrap();
    assert!(first < second, "the window first");
    assert_eq!(q[first].1["limit"], 40, "room for the mails moving in");
    assert_eq!(q[second].1["limit"], 49);
    // the waiting mails looked at for the freed places leave the cancelled campaign out
    assert!(q.iter().any(|(_, f)| f["where"].as_str().is_some_and(
        |w| w.contains(WAITING) && w.contains("(campaign.empty() or (campaign != 'c1'))")
    )));
    drop(q);
    assert_eq!(
        err_id(&cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c'1" })).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn a_cancelled_mail_is_not_sent_again_and_only_its_sending_is_recorded() {
    let h = queued_host(true);
    cancel_d1(&h, true);
    // the drone held it and sent it: recorded
    let out = sent(&h, &json!({ "id": "d1", "status": "done" })).unwrap();
    assert_eq!(out["sendStatus"], "sent");
    let d = &sys_ops(&h)[0]["types"][MAIL];
    assert_eq!(d["sendStatus"], "sent");
    assert_eq!(d["inWindow"], false);
    // a failure or retry of it is not
    for s in ["failed", "retry"] {
        let h = queued_host(true);
        h.views
            .borrow_mut()
            .iter_mut()
            .find(|(i, _)| i == "d1")
            .unwrap()
            .1["parts"][0]["attributes"]["sendStatus"] = json!("cancelled");
        assert_eq!(
            err_id(&sent(&h, &json!({ "id": "d1", "status": s, "error": "x" })).unwrap_err()),
            "mail.not_queued",
            "{s}"
        );
    }
    // the drone may report only what it may write (cancelled from the window)
    let h = queued_host(false);
    cancel_d1(&h, true);
    assert_eq!(
        err_id(&sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap_err()),
        "mail.not_dispatcher"
    );
    // send and sendJob refuse it
    let h = sending_host();
    let mut d = plain_draft();
    d["parts"][0]["attributes"]["sendStatus"] = json!("cancelled");
    add_view(&h, "d1", d);
    assert_eq!(
        err_id(&send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_a_draft"
    );
    let mut q = queued_host(true);
    q.may = true;
    q.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["sendStatus"] = json!("cancelled");
    assert_eq!(
        err_id(&send_job(&q, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_waiting"
    );
    // only the module cancels
    let mut h = sending_host();
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "queued" } } ] }),
    );
    let p = json!({ "phase": "before", "id": "m1", "op": { "op": "update", "types": { MAIL: { "sendStatus": "cancelled" } } } });
    assert_eq!(err_id(&check_mail(&h, &p).unwrap_err()), "mail.module_only");
    h.system = true;
    assert!(check_mail(&h, &p).is_ok());
}

const PARKED: &str = "retryAfter > now()";

fn dead(n: usize) -> Value {
    json!((0..n).map(|i| json!({ "id": format!("p{i}"), "attributes": { "inWindow": true, "retryAfter": "2026-11-29T19:00:00Z" } })).collect::<Vec<_>>())
}

#[test]
fn at_most_half_the_window_waits_for_a_retry_inside_it() {
    // five of ten places parked: a retried mail stays out, at the back
    let h = queued_host(true);
    h.found.borrow_mut().push((PARKED.into(), dead(5)));
    h.found.borrow_mut().push((IN_WINDOW.into(), dead(5)));
    sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "error": "451" }),
    )
    .unwrap();
    let d = &sys_ops(&h).into_iter().find(|o| o["id"] == "d1").unwrap()["types"][MAIL];
    assert_eq!(d["inWindow"], false, "{d}");
    // four parked: it may park
    let h = queued_host(true);
    h.found.borrow_mut().push((PARKED.into(), dead(4)));
    h.found.borrow_mut().push((IN_WINDOW.into(), dead(4)));
    sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "error": "451" }),
    )
    .unwrap();
    assert_eq!(
        sys_ops(&h).into_iter().find(|o| o["id"] == "d1").unwrap()["types"][MAIL]["inWindow"],
        true
    );
    // ten dead-domain mails waiting, window 10, five parked: none moves in, a fresh mail does
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    h.found.borrow_mut().push((PARKED.into(), dead(5)));
    h.found.borrow_mut().push((IN_WINDOW.into(), dead(5)));
    h.found.borrow_mut().push((WAITING.into(), json!((0..10).map(|i| json!({ "id": format!("r{i}"), "attributes": { "queuedAt": format!("2026-11-29T09:0{i}:00Z"), "retryAfter": "2026-11-29T19:00:00Z" } })).collect::<Vec<_>>())));
    assert!(
        crate::window::enter(&h, "d1", "mb1", None).unwrap(),
        "a fresh mail still gets in"
    );
    assert!((0..10).all(|i| window_update(&h, &format!("r{i}")).is_none()));
    // fewer parked: dead mails move in up to half the window
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    h.found.borrow_mut().push((WAITING.into(), json!((0..10).map(|i| json!({ "id": format!("r{i}"), "attributes": { "queuedAt": format!("2026-11-29T09:0{i}:00Z"), "retryAfter": "2026-11-29T19:00:00Z" } })).collect::<Vec<_>>())));
    crate::window::enter(&h, "d1", "mb1", None).unwrap();
    assert_eq!(
        (0..10)
            .filter(|i| window_update(&h, &format!("r{i}")).is_some())
            .count(),
        5,
        "at most five parked"
    );
    // a window of 1 lets its one place park
    let h = queued_host(true);
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["sendWindow"] = json!(1);
    sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "error": "451" }),
    )
    .unwrap();
    assert_eq!(
        sys_ops(&h).into_iter().find(|o| o["id"] == "d1").unwrap()["types"][MAIL]["inWindow"],
        true
    );
    assert_eq!(crate::window::park_cap(1), 1);
    assert_eq!(crate::window::park_cap(10), 5);
    assert_eq!(crate::window::park_cap(3), 1);
}

#[test]
fn only_the_module_ends_a_cancellation() {
    let h = sending_host();
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "cancelled" } } ] }),
    );
    for s in ["queued", "sent", "draft"] {
        let p = json!({ "phase": "before", "id": "m1", "op": { "op": "update", "types": { MAIL: { "sendStatus": s } } } });
        assert_eq!(
            err_id(&check_mail(&h, &p).unwrap_err()),
            "mail.module_only",
            "{s}"
        );
    }
    // written back unchanged passes; other mails change status freely
    assert!(check_mail(&h, &json!({ "phase": "before", "id": "m1", "op": { "op": "update", "types": { MAIL: { "sendStatus": "cancelled" } } } })).is_ok());
    add_view(
        &h,
        "m2",
        json!({ "id": "m2", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "failed" } } ] }),
    );
    assert!(check_mail(&h, &json!({ "phase": "before", "id": "m2", "op": { "op": "update", "types": { MAIL: { "sendStatus": "draft" } } } })).is_ok());
    // a sent mail keeps its status: it is the module's until it freezes
    add_view(
        &h,
        "m3",
        json!({ "id": "m3", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "sent" } } ] }),
    );
    assert_eq!(
        err_id(&check_mail(&h, &json!({ "phase": "before", "id": "m3", "op": { "op": "update", "types": { MAIL: { "sendStatus": "failed" } } } })).unwrap_err()),
        "mail.module_only"
    );
    // the report of a cancelled mail that went out is written as the carrier
    let q = queued_host(true);
    cancel_d1(&q, true);
    sent(&q, &json!({ "id": "d1", "status": "done" })).unwrap();
    assert!(q.orders.borrow().is_empty() && !q.system_orders.borrow().is_empty());
}

#[test]
fn an_item_header_replaces_the_call_header_of_its_name() {
    let h = rendering_host();
    let mut a = rendered_item("a@example.com");
    a["headers"] = json!([["list-unsubscribe", "<https://e.example/u/a>"]]);
    send_rendered(&h, &json!({ "mailbox": "mb1", "headers": [["List-Unsubscribe", "<https://e.example/u/all>"], ["X-Campaign", "c"]], "items": [a, rendered_item("b@example.com")] })).unwrap();
    let ta = stored_sys(&h, "m0");
    assert!(
        ta.contains("<https://e.example/u/a>") && !ta.contains("/u/all"),
        "{ta}"
    );
    assert!(ta.contains("X-Campaign: c\r\n"));
    assert!(
        stored_sys(&h, "m1").contains("/u/all"),
        "the other item keeps the call's"
    );
}

#[test]
fn the_size_of_an_image_counts_its_decoded_bytes() {
    // 68 bytes of PNG: 92 as padded base64, 91 without padding, also with line breaks
    let padded = PNG_1X1;
    let unpadded = PNG_1X1.trim_end_matches('=');
    let wrapped = format!("{}\r\n{}", &padded[..40], &padded[40..]);
    for data in [padded.to_string(), unpadded.to_string(), wrapped] {
        let item = json!({ "parts": { "text": "", "images": [ { "data": data } ] } });
        assert_eq!(crate::rendered::item_size_for_test(&item), 92, "{data}");
    }
}

#[test]
fn a_mail_cancelled_while_waiting_cannot_be_reported() {
    // never in the window, so never handed out: a done report is refused
    let h = queued_host(true);
    cancel_d1(&h, false);
    assert_eq!(
        err_id(&sent(&h, &json!({ "id": "d1", "status": "done" })).unwrap_err()),
        "mail.not_queued"
    );
    // cancelled from the window: recorded
    let h = queued_host(true);
    cancel_d1(&h, true);
    assert_eq!(
        sent(&h, &json!({ "id": "d1", "status": "done" })).unwrap()["sendStatus"],
        "sent"
    );
}

fn cancel_d1(h: &Fake, in_window: bool) {
    let mut v = h.views.borrow_mut();
    let d = &mut v.iter_mut().find(|(i, _)| i == "d1").unwrap().1["parts"][0]["attributes"];
    d["sendStatus"] = json!("cancelled");
    d["inWindow"] = json!(in_window);
}

#[test]
fn a_clerk_cannot_queue_a_cancelled_mail_again() {
    // a clerk (not the carrier) writing sendStatus back onto a cancelled mail
    let h = sending_host();
    assert!(!h.system);
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "cancelled", "inWindow": true } } ] }),
    );
    let p = json!({ "phase": "before", "on": "update", "id": "m1", "op": { "op": "update", "id": "m1", "types": { MAIL: { "sendStatus": "queued", "subject": "x" } } } });
    let e = check_mail(&h, &p).unwrap_err();
    assert_eq!(err_id(&e), "mail.module_only");
    assert!(e.contains("sendStatus"), "{e}");
}

#[test]
fn header_values_with_line_breaks_are_refused() {
    let h = rendering_host();
    for v in ["line1\r\nInjected: x", "line1\nInjected: x", "a\u{0}b"] {
        let e = send_rendered(&h, &json!({ "mailbox": "mb1", "headers": [["X-Ok", v]], "items": [rendered_item("a@example.com")] })).unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_params", "{v:?}");
        let mut item = rendered_item("a@example.com");
        item["headers"] = json!([["X-Ok", v]]);
        let out = send_rendered(&h, &json!({ "mailbox": "mb1", "items": [item] })).unwrap();
        assert_eq!(
            out["results"][0]["error"]["error_id"], "mail.bad_params",
            "{v:?}"
        );
    }
    assert!(h.system_orders.borrow().is_empty());
    // a tab is fine
    let mut item = rendered_item("a@example.com");
    item["headers"] = json!([["X-Ok", "a\tb"]]);
    assert!(send_rendered(&h, &json!({ "mailbox": "mb1", "items": [item] })).unwrap()["results"][0]["id"].is_string());
}

#[test]
fn svg_images_are_not_supported() {
    let h = Fake::new();
    let hook = |a: Value| json!({ "phase": "before", "id": "lh1", "op": { "op": "create", "types": { LETTERHEAD: a } } });
    // an SVG as data URL, also hidden by escapes, in src, srcset or CSS
    for html in [
        "<img src=\"b.svg\">{{ content }}",
        "<p style=\"background: url(img/tile.svg)\">{{ content }}</p>",
        "<img src=\"data:image/svg+xml;base64,PHN2Zy8+\">{{ content }}",
        "<IMG SRC=\"DATA:Image/SVG+XML;utf8,<svg/>\">{{ content }}",
        "<img srcset=\"data: image/svg+xml,%3Csvg/%3E 2x\" src=\"cid:x\">{{ content }}",
        "<img src=\"data&#58;image&#x2F;svg&plus;xml,x\">{{ content }}",
        "<img src=\"data%3Aimage%2Fsvg%2Bxml,x\">{{ content }}",
        "<p style=\"background:url('data:image/svg+xml;charset=utf-8,%3Csvg%2F%3E')\">{{ content }}</p>",
        "<style>p { background: url(\"data\\3a image\\2f svg+xml,x\") }</style>{{ content }}",
        "<img src=\"data&amp;#58;image/svg+xml,x\">{{ content }}",
    ] {
        let e = check_letterhead(&h, &hook(json!({ "name": "A", "html": html }))).unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_letterhead", "{html}");
        assert!(
            e.contains("SVG images are not supported; use PNG or JPEG"),
            "{html}: {e}"
        );
    }
    // a file of a letterhead named .svg
    let f = json!({ "phase": "before", "id": "lf9", "op": { "op": "create", "types": { LETTERHEAD_FILE: { "name": "logo.svg" } } } });
    let e = check_letterhead(&h, &f).unwrap_err();
    assert!(
        err_id(&e) == "mail.bad_letterhead" && e.contains("not supported"),
        "{e}"
    );
    assert!(check_letterhead(&h, &json!({ "phase": "before", "id": "lf9", "op": { "op": "create", "types": { LETTERHEAD_FILE: { "name": "logo.png" } } } })).is_ok());
    // a file stored as SVG stops the build of a draft in that letterhead
    let g = letterhead_host("Hi");
    g.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lf1")
        .unwrap()
        .1["content"]["mediaType"] = json!("image/svg+xml");
    let e = send(&g, &json!({ "id": "d1" })).unwrap_err();
    assert!(
        err_id(&e) == "mail.bad_letterhead" && e.contains("not supported"),
        "{e}"
    );
    // a PNG as data URL and the word "data:" elsewhere pass the check for SVG
    assert!(!crate::letterhead::has_svg_data_url(
        "<img src=\"data:image/png;base64,iVBO\"><p>see image/svg+xml</p>"
    ));
    // an SVG image part of a rendered mail: that item is refused, the others go
    let r = rendering_host();
    let svg = |f: &str, m: &str| {
        json!({ "to": ["a@example.com"], "subject": "s", "parts": { "text": "t", "html": "<img src=\"cid:x\">",
        "images": [ { "cid": "x", "filename": f, "mediaType": m, "data": "PHN2Zy8+" } ] } })
    };
    let out = send_rendered(&r, &json!({ "mailbox": "mb1", "items": [svg("x.svg", "image/png"), svg("x.png", "Image/SVG+XML"), rendered_item("b@example.com")] })).unwrap();
    for i in 0..2 {
        let e = &out["results"][i]["error"];
        assert_eq!(e["error_id"], "mail.bad_params", "{e}");
        assert!(
            e["description"]
                .as_str()
                .is_some_and(|d| d.contains("SVG images are not supported; use PNG or JPEG")),
            "{e}"
        );
    }
    assert!(out["results"][2]["id"].is_string());
}

fn not_due(n: usize) -> Value {
    json!((0..n).map(|i| json!({ "id": format!("r{i}"), "attributes": { "queuedAt": format!("2026-11-29T08:0{i}:00Z"), "retryAfter": "2026-11-29T19:00:00Z" } })).collect::<Vec<_>>())
}

#[test]
fn mails_waiting_for_a_retry_never_block_the_mails_behind_them() {
    // two places free, four of five parked: one retried mail may park, the others are passed over
    // and a second query (due mails only) finds the fresh mail behind them
    let h = queued_host(true);
    let mut full = dead(4);
    full.as_array_mut()
        .unwrap()
        .extend(window_of(4).as_array().unwrap().clone());
    h.found.borrow_mut().push((PARKED.into(), dead(4)));
    h.found.borrow_mut().push((IN_WINDOW.into(), full));
    h.found.borrow_mut().push((
        "retryAfter.empty() or retryAfter <= now()".into(),
        json!([ { "id": "fresh", "attributes": { "queuedAt": "2026-11-29T10:00:00Z" } } ]),
    ));
    h.found
        .borrow_mut()
        .push((WAITING.into(), json!({ "items": not_due(7), "next": "r6" })));
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert_eq!(
        window_update(&h, "r0").unwrap()["inWindow"],
        true,
        "one parks"
    );
    assert_eq!(
        window_update(&h, "fresh").unwrap()["inWindow"],
        true,
        "the fresh mail gets the other place"
    );
    assert!(window_update(&h, "r1").is_none());
    // the cap reached from the start: the first query asks for due mails only
    let h = queued_host(true);
    h.found.borrow_mut().push((PARKED.into(), dead(5)));
    h.found.borrow_mut().push((IN_WINDOW.into(), dead(5)));
    h.found.borrow_mut().push((
        "retryAfter.empty() or retryAfter <= now()".into(),
        json!([ { "id": "fresh", "attributes": { "queuedAt": "2026-11-29T10:00:00Z" } } ]),
    ));
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert_eq!(window_update(&h, "fresh").unwrap()["inWindow"], true);
    // the counts read no more than they need: the window (and the reported mail), the cap
    let q = h.queries.borrow();
    let limit = |pred: &dyn Fn(&str) -> bool| {
        q.iter()
            .find(|(_, f)| f["where"].as_str().is_some_and(pred))
            .map(|(_, f)| f["limit"].clone())
            .unwrap()
    };
    assert_eq!(
        limit(&|w| w.contains(IN_WINDOW) && !w.contains("retryAfter")),
        11
    );
    assert_eq!(limit(&|w| w.contains(PARKED)), 6);
}

#[test]
fn waiting_mails_of_a_stopped_mailing_stay_out() {
    let h = queued_host(true);
    for (c, status) in [("cp", "paused"), ("cx", "cancelled"), ("ca", "approved")] {
        add_view(
            &h,
            c,
            json!({ "id": c, "parts": [ { "type": "massmail:Mailing", "attributes": { "status": status } } ] }),
        );
    }
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([
        { "id": "p1", "attributes": { "queuedAt": "2026-11-29T08:00:00Z", "campaign": "cp" } },
        { "id": "x1", "attributes": { "queuedAt": "2026-11-29T08:10:00Z", "campaign": "cx" } },
        { "id": "g1", "attributes": { "queuedAt": "2026-11-29T08:20:00Z", "campaign": "gone" } },
        { "id": "a1", "attributes": { "queuedAt": "2026-11-29T08:30:00Z", "campaign": "ca" } },
        { "id": "n1", "attributes": { "queuedAt": "2026-11-29T08:40:00Z" } } ]),
    ));
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(8)));
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    for m in ["p1", "x1", "n1"] {
        assert!(window_update(&h, m).is_none(), "{m}");
    }
    // a mailing the carrier cannot read holds nothing back
    assert_eq!(window_update(&h, "g1").unwrap()["inWindow"], true);
    assert_eq!(window_update(&h, "a1").unwrap()["inWindow"], true);
}

#[test]
fn senders_of_the_mailbox_stop_the_mails_of_a_cancelled_mailing() {
    let h = rendering_host();
    mailing_of(&h, "paused", "acct-other");
    assert_eq!(
        err_id(&cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
    mailing_of(&h, "cancelled", "acct-other");
    assert_eq!(
        cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap(),
        json!({ "cancelled": 0, "failing": 0, "started": 0, "unclear": 0, "more": false })
    );
    // still only with the right to send from the mailbox
    let mut g = sending_host();
    g.deny();
    mailing_of(&g, "cancelled", "acct-other");
    assert_eq!(
        err_id(&cancel_campaign(&g, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err()),
        "mail.not_sender"
    );
    // a drafter, who may create mails there but not send, stops no other's mailing
    let mut d = drafter_host();
    d.grants
        .push(("r1".into(), "create@mail:Mail".into(), true));
    mailing_of(&d, "cancelled", "acct-other");
    assert_eq!(
        err_id(&cancel_campaign(&d, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err()),
        "mail.not_sender"
    );
    assert!(d.system_orders.borrow().is_empty());
    // the dispatcher of the mailing stops its own mails without the marker
    mailing_of(&d, "approved", "acct-person");
    assert_eq!(
        cancel_campaign(&d, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap(),
        json!({ "cancelled": 0, "failing": 0, "started": 0, "unclear": 0, "more": false })
    );
}

/// The mailing module's carrier (`create@mail:CampaignWrite` at the mailbox's room) retires old
/// mailings on its upgrade: it cancels and deletes their campaigns without being the dispatcher and
/// whatever the mailing's status, but it does not pause or resume them.
#[test]
fn the_mailing_modules_carrier_cancels_and_deletes_a_campaign_without_being_its_dispatcher() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    let mut d = drafter_host();
    d.grants
        .push(("r1".into(), "create@mail:Mail".into(), true));
    // a mailing without a status, of another dispatcher
    add_view(
        &d,
        "c1",
        json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": { "dispatcher": "acct-other" } } ], "references": { "mailbox": ["mb1"] } }),
    );
    // without the marker: neither dispatcher nor sender
    assert_eq!(
        err_id(&cancel_campaign(&d, &params).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
    let refused = delete_campaign(
        &d,
        &json!({ "mailbox": "mb1", "campaign": "c1", "probe": true }),
    )
    .unwrap();
    assert_eq!(refused["allowed"], false);
    assert_eq!(refused["reason"], "mail.not_campaign_dispatcher");
    d.grants
        .push(("r1".into(), crate::guard::CAMPAIGN_WRITE.into(), true));
    // the marker opens nothing for a mailing the caller cannot read
    assert_eq!(
        err_id(&cancel_campaign(&d, &json!({ "mailbox": "mb1", "campaign": "cx" })).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
    let probe = delete_campaign(
        &d,
        &json!({ "mailbox": "mb1", "campaign": "c1", "probe": true }),
    )
    .unwrap();
    assert_eq!(probe["probe"], true, "{probe}");
    assert_eq!(probe["allowed"], true, "{probe}");
    assert_eq!(
        cancel_campaign(&d, &params).unwrap(),
        json!({ "cancelled": 0, "failing": 0, "started": 0, "unclear": 0, "more": false })
    );
    assert!(delete_campaign(&d, &params).is_ok());
    // pause and resume stay with the dispatcher and the senders of the mailbox
    assert_eq!(
        err_id(&resume_campaign(&d, &params).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
    assert_eq!(
        err_id(&pause_campaign(&d, &params).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
}

#[test]
fn a_cancelled_mailing_the_carrier_cannot_read_is_read_as_the_caller() {
    let mut h = rendering_host();
    h.system_hidden.push("c1".into());
    mailing_of(&h, "cancelled", "acct-other");
    assert_eq!(
        cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap(),
        json!({ "cancelled": 0, "failing": 0, "started": 0, "unclear": 0, "more": false })
    );
    mailing_of(&h, "paused", "acct-other");
    assert_eq!(
        err_id(&cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
}

#[test]
fn a_mail_queued_before_the_window_counts_as_in_it() {
    let h = queued_host(true);
    cancel_d1(&h, true);
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("inWindow");
    assert_eq!(
        sent(&h, &json!({ "id": "d1", "status": "done" })).unwrap()["sendStatus"],
        "sent"
    );
    let h = queued_host(true);
    cancel_d1(&h, false);
    assert_eq!(
        err_id(&sent(&h, &json!({ "id": "d1", "status": "done" })).unwrap_err()),
        "mail.not_queued"
    );
}

#[test]
fn image_parts_need_a_clean_cid_and_media_type() {
    let h = rendering_host();
    let item = |cid: &str, m: &str, data: &str| {
        json!({ "to": ["a@example.com"], "subject": "s", "parts": { "text": "t", "html": "<img src=\"cid:x\">",
        "images": [ { "cid": cid, "filename": "x.png", "mediaType": m, "data": data } ] } })
    };
    let wrapped = format!("{}\n{}", &PNG_1X1[..20], &PNG_1X1[20..]);
    let unpadded = PNG_1X1.trim_end_matches('=');
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "items": [
        item("x\r\nX-Evil: 1", "image/png", PNG_1X1), item("x", "image", PNG_1X1), item("x", "image/png\r\nX-Evil: 1", PNG_1X1), item("x", "image/p ng", PNG_1X1),
        item("x", "image/png", &wrapped), item("x", "image/png", unpadded) ] })).unwrap();
    let r = out["results"].as_array().unwrap();
    for (i, e) in r.iter().enumerate().take(4) {
        assert_eq!(e["error"]["error_id"], "mail.bad_params", "{i}: {e}");
    }
    assert!(
        r[4]["id"].is_string(),
        "line breaks inside the base64: {}",
        r[4]
    );
    assert!(r[5]["id"].is_string(), "without padding: {}", r[5]);
}

#[test]
fn letterhead_files_are_checked_by_content_and_stored_name() {
    let h = letterhead_host("Hi");
    let content = |m: &str, f: &str| json!({ "phase": "before", "on": "content", "type": LETTERHEAD_FILE, "id": "lf1", "op": { "op": "content", "id": "lf1", "mediaType": m, "filename": f } });
    let e = check_letterhead(&h, &content("image/svg+xml", "logo.png")).unwrap_err();
    assert!(
        err_id(&e) == "mail.bad_letterhead" && e.contains("not supported"),
        "{e}"
    );
    assert!(check_letterhead(&h, &content("image/png", "logo.svg")).is_err());
    assert!(check_letterhead(&h, &content("image/png", "logo.png")).is_ok());
    // an update without a name: the stored one counts
    let upd = json!({ "phase": "before", "on": "update", "id": "lf1", "op": { "op": "update", "types": { LETTERHEAD_FILE: { "letterhead": "lh1" } } } });
    assert!(check_letterhead(&h, &upd).is_ok());
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lf1")
        .unwrap()
        .1["parts"][0]["attributes"]["name"] = json!("logo.svg");
    assert_eq!(
        err_id(&check_letterhead(&h, &upd).unwrap_err()),
        "mail.bad_letterhead"
    );
    // blanks, tabs and line breaks inside the URL
    for html in [
        "<img src=\"data&Tab;:image/svg+xml,x\">",
        "<img src=\"da&NewLine;ta:image/svg+xml,x\">",
        "<img src=\"data:image/s\u{1}vg+xml,x\">",
    ] {
        assert!(crate::letterhead::has_svg_data_url(html), "{html}");
    }
}

#[test]
fn only_the_module_queues_a_mail() {
    // a clerk writing queued directly, from a draft or a failed mail, or creating a queued mail
    let h = sending_host();
    for (id, st) in [("q1", "draft"), ("q2", "failed"), ("q3", "sent")] {
        add_view(
            &h,
            id,
            json!({ "id": id, "parts": [ { "type": MAIL, "attributes": { "sendStatus": st } } ] }),
        );
        let p = json!({ "phase": "before", "id": id, "op": { "op": "update", "types": { MAIL: { "sendStatus": "queued" } } } });
        assert_eq!(
            err_id(&check_mail(&h, &p).unwrap_err()),
            "mail.module_only",
            "{st}"
        );
    }
    let create = json!({ "phase": "before", "op": { "op": "create", "types": { MAIL: { "sendStatus": "queued", "subject": "x" } } } });
    assert_eq!(
        err_id(&check_mail(&h, &create).unwrap_err()),
        "mail.module_only"
    );
    // a queued mail written back as queued passes; the carrier queues
    add_view(
        &h,
        "q4",
        json!({ "id": "q4", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "queued" } } ] }),
    );
    assert!(check_mail(&h, &json!({ "phase": "before", "id": "q4", "op": { "op": "update", "types": { MAIL: { "sendStatus": "queued" } } } })).is_ok());
    let mut s = sending_host();
    s.system = true;
    assert!(check_mail(&s, &create).is_ok());
    // send by a clerk who may write the draft still works, as the carrier
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    assert_eq!(
        send(&h, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "queued"
    );
    assert!(
        h.orders.borrow().is_empty(),
        "nothing written in the caller's identity"
    );
    assert!(attach_of(&sys_ops(&h), "d1", crate::order::SEND_ORDER).is_some());
    // a caller who may not write it is told the mail cannot be written (404), nothing is written
    let mut h = sending_host();
    h.deny();
    add_view(&h, "d1", plain_draft());
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_a_mail");
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 404);
    assert!(h.system_orders.borrow().is_empty());
}

fn paused_campaigns(h: &Fake, from: usize, to: usize) -> Value {
    for k in from..to {
        let c = format!("k{k}");
        add_view(
            h,
            &c,
            json!({ "id": c, "parts": [ { "type": "massmail:Mailing", "attributes": { "status": "paused" } } ] }),
        );
    }
    json!((from..to).map(|k| json!({ "id": format!("pk{k}"), "attributes": { "queuedAt": format!("2026-11-29T07:{k:02}:00Z"), "campaign": format!("k{k}") } })).collect::<Vec<_>>())
}

#[test]
fn stopped_campaigns_at_the_head_never_stall_the_mailbox() {
    // four paused campaigns ahead of a fresh mail: one pass learns them, the next finds the mail
    let h = queued_host(true);
    let head = paused_campaigns(&h, 0, 6);
    h.found.borrow_mut().push((
        "campaign != 'k5'".into(),
        json!([ { "id": "fresh", "attributes": { "queuedAt": "2026-11-29T09:00:00Z" } } ]),
    ));
    h.found
        .borrow_mut()
        .push((WAITING.into(), json!({ "items": head, "next": "x" })));
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(9)));
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert_eq!(window_update(&h, "fresh").unwrap()["inWindow"], true);
    // more stopped campaigns than one fill reads: the reads run out, a new mail still enters
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    let first = paused_campaigns(&h, 0, 6);
    let second = paused_campaigns(&h, 6, 12);
    h.found.borrow_mut().push((
        "campaign != 'k5'".into(),
        json!({ "items": second, "next": "y" }),
    ));
    h.found
        .borrow_mut()
        .push((WAITING.into(), json!({ "items": first, "next": "x" })));
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(9)));
    assert!(crate::window::enter(&h, "d1", "mb1", None).unwrap());
    let reads = h
        .queries
        .borrow()
        .iter()
        .filter(|(_, f)| f["where"].as_str().is_some_and(|w| w.contains(WAITING)))
        .count();
    // two passes (the second ran out of reads), each a page and its narrowings
    assert!(reads <= 10, "{reads} waiting queries");
}

#[test]
fn a_retried_mail_of_a_paused_campaign_waits_outside() {
    let h = queued_host(true);
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["campaign"] = json!("k0");
    paused_campaigns(&h, 0, 1);
    sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "error": "451" }),
    )
    .unwrap();
    assert_eq!(window_update(&h, "d1").unwrap()["inWindow"], false);
    // approved: it parks in the free place
    let h = queued_host(true);
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["campaign"] = json!("c1");
    mailing_of(&h, "approved", "acct-other");
    sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "error": "451" }),
    )
    .unwrap();
    assert_eq!(window_update(&h, "d1").unwrap()["inWindow"], true);
}

#[test]
fn send_needs_the_mail_its_document_and_the_mailbox() {
    for (i, a, e) in [
        ("d1", "write@dms:Document", "mail.not_a_mail"),
        ("r1", "create@mail:Mail", "mail.not_sender"),
    ] {
        let mut h = sending_host();
        add_view(&h, "d1", plain_draft());
        h.grants.push((i.into(), a.into(), false));
        assert_eq!(
            err_id(&send(&h, &json!({ "id": "d1" })).unwrap_err()),
            e,
            "{a}"
        );
        assert!(h.system_orders.borrow().is_empty());
    }
    // the message is an upload of the carrier, which the carrier's order may assign
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    send(&h, &json!({ "id": "d1" })).unwrap();
    let c = sys_ops(&h)
        .into_iter()
        .find(|o| o["op"] == "content")
        .unwrap();
    assert!(c["upload"].as_str().unwrap().starts_with("sys-"), "{c}");
}

#[test]
fn a_queued_mail_is_sent_as_it_was_queued() {
    let h = sending_host();
    add_view(
        &h,
        "q1",
        json!({ "id": "q1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "queued", "subject": "Hi", "to": ["a@example.com"] } } ] }),
    );
    let upd = |a: Value| json!({ "phase": "before", "on": "update", "id": "q1", "op": { "op": "update", "types": { MAIL: a } } });
    for a in [
        json!({ "sendStatus": "draft" }),
        json!({ "sendStatus": "failed" }),
        json!({ "subject": "Other" }),
        json!({ "to": ["b@example.com"] }),
        json!({ "queuedAt": "2026-11-29T00:00:00Z" }),
        json!({ "retryAfter": null, "subject": "Hi" }),
    ] {
        let r = check_mail(&h, &upd(a.clone()));
        if a.get("retryAfter").is_some() {
            assert!(r.is_ok(), "unchanged values pass: {r:?}");
            continue;
        }
        assert_eq!(err_id(&r.unwrap_err()), "mail.module_only", "{a}");
    }
    // every attribute of a queued mail is the module's, flags too: cancelSend first
    assert_eq!(
        err_id(&check_mail(&h, &upd(json!({ "subject": "Hi", "flags": ["x"] }))).unwrap_err()),
        "mail.module_only"
    );
    // content and the texts of the message; other texts are free
    let content = json!({ "phase": "before", "on": "content", "id": "q1", "op": { "op": "content", "id": "q1" } });
    assert_eq!(
        err_id(&check_mail(&h, &content).unwrap_err()),
        "mail.module_only"
    );
    let text = |t: &str| json!({ "phase": "before", "on": "text", "id": "q1", "textType": t, "op": { "op": "text", "id": "q1" } });
    assert!(check_mail(&h, &text(TEXT_HTML)).is_err());
    assert!(check_mail(&h, &text(TEXT_MD)).is_ok());
    // a draft is free, and the carrier writes anything
    add_view(
        &h,
        "d9",
        json!({ "id": "d9", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft" } } ] }),
    );
    assert!(check_mail(&h, &json!({ "phase": "before", "on": "content", "id": "d9", "op": { "op": "content", "id": "d9" } })).is_ok());
    let mut s = sending_host();
    s.system = true;
    add_view(
        &s,
        "q1",
        json!({ "id": "q1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "queued" } } ] }),
    );
    assert!(check_mail(&s, &content).is_ok());
    assert!(
        check_mail(
            &s,
            &upd(json!({ "sendStatus": "sent", "retryAfter": "2026-11-29T19:00:00Z" }))
        )
        .is_ok()
    );
}

#[test]
fn image_cids_and_media_types_are_strict() {
    let h = rendering_host();
    let item = |cid: &str, m: &str| {
        json!({ "to": ["a@example.com"], "subject": "s", "parts": { "text": "t", "html": "<img src=\"cid:x\">",
        "images": [ { "cid": cid, "filename": "x.png", "mediaType": m, "data": PNG_1X1 } ] } })
    };
    let out = send_rendered(&h, &json!({ "mailbox": "mb1", "items": [item("a b", "image/png"), item("<x>", "image/png"), item("x\"y", "image/png"), item("x", "application/pdf"), item("x", "Image/PNG")] })).unwrap();
    let r = out["results"].as_array().unwrap();
    for e in &r[..4] {
        assert_eq!(e["error"]["error_id"], "mail.bad_params", "{e}");
    }
    assert!(r[4]["id"].is_string(), "{}", r[4]);
}

#[test]
fn send_from_is_the_sender_address() {
    let mb = |a: Value| a.as_object().unwrap().clone();
    assert_eq!(crate::send::sender_of(&mb(json!({ "sendFrom": "news@example.org", "smtpAccount": "AKIAEXAMPLE", "account": "office@example.org" }))).as_deref(), Some("news@example.org"));
    assert_eq!(
        crate::send::sender_of(&mb(
            json!({ "smtpAccount": "smtp@example.org", "account": "office@example.org" })
        ))
        .as_deref(),
        Some("smtp@example.org")
    );
    assert_eq!(
        crate::send::sender_of(&mb(json!({ "account": "office@example.org" }))).as_deref(),
        Some("office@example.org")
    );
    assert_eq!(
        crate::send::sender_of(&mb(
            json!({ "smtpAccount": "AKIAEXAMPLE", "account": "office@example.org" })
        )),
        None,
        "a login that is no address and no sendFrom"
    );
    // a sent mail is from sendFrom
    let h = sending_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["sendFrom"] = json!("news@example.org");
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["smtpAccount"] = json!("AKIAEXAMPLE");
    add_view(&h, "d1", plain_draft());
    send(&h, &json!({ "id": "d1" })).unwrap();
    assert!(stored(&h, "d1").contains("From: news@example.org\r\n"));
    // written on the mailbox: an address, or nothing
    let hook = |v: Value| json!({ "phase": "before", "on": "update", "id": "mb1", "op": { "op": "update", "types": { MAILBOX: { "sendFrom": v } } } });
    let k = hook_host(&["r1"]);
    assert_eq!(
        err_id(&check_mailbox_room(&k, &hook(json!("AKIAEXAMPLE"))).unwrap_err()),
        "mail.bad_params"
    );
    assert!(check_mailbox_room(&k, &hook(json!("news@example.org"))).is_ok());
    assert!(check_mailbox_room(&k, &hook(Value::Null)).is_ok());
}

// ---------------------------------------------------------------- rooms and work rooms

/// A host with the module room, a mailbox `mbA` in room `rA` below it and a mailbox `mbP` of a
/// mailbox connection in room `rP`; objects added with `rooms` lie only where they say.
fn rooms_host() -> Fake {
    let mut h = Fake::with_uploads(&[]);
    h.may = true;
    add_view(
        &h,
        "mbA",
        json!({ "id": "mbA", "rooms": ["rA"], "parts": [ { "type": MAILBOX, "attributes": { "name": "A", "server": "s", "account": "a" } } ], "references": { "room": ["rA"] } }),
    );
    add_view(
        &h,
        "mbP",
        json!({ "id": "mbP", "rooms": ["rP"], "parts": [ { "type": MAILBOX, "attributes": { "name": "P", "server": "postzugang", "account": "p", "access": "davmail", "connection": "conn1" } } ], "references": { "room": ["rP"] } }),
    );
    add_view(
        &h,
        "rA",
        json!({ "id": "rA", "parts": [ { "type": ROOM, "attributes": { "name": "A" } } ], "references": { "parent": ["room-mail"] } }),
    );
    h
}

fn mail_in(id: &str, rooms: &[&str], mailbox: Option<&str>, status: Option<&str>) -> Value {
    let mut a = json!({ "subject": "s" });
    if let Some(s) = status {
        a["sendStatus"] = json!(s);
    }
    let mut v = json!({ "id": id, "rooms": rooms, "parts": [ { "type": MAIL, "attributes": a } ], "references": {} });
    if let Some(m) = mailbox {
        v["references"]["mailbox"] = json!([m]);
    }
    v
}

fn last_sys(h: &Fake) -> Value {
    h.system_orders
        .borrow()
        .last()
        .cloned()
        .unwrap_or(json!(null))
}

#[test]
fn place_work_puts_waiting_objects_into_their_work_rooms_and_out_again() {
    let h = rooms_host();
    add_view(
        &h,
        "q1",
        mail_in("q1", &["rA"], Some("mbA"), Some("queued")),
    );
    let hook = |on: &str, filter: &str, id: &str| json!({ "on": on, "filter": filter, "id": id });
    place_work(&h, &hook("enter", "@mail:reportable", "q1")).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "q1", "room": ROOM_SMTP }])
    );
    // leaving: out of the work room; entering again while it lies there: nothing
    h.views.borrow_mut().last_mut().unwrap().1["rooms"] = json!(["rA", ROOM_SMTP]);
    place_work(&h, &hook("enter", "@mail:reportable", "q1")).unwrap();
    assert_eq!(h.system_orders.borrow().len(), 1);
    place_work(&h, &hook("leave", "@mail:reportable", "q1")).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "remove", "id": "q1", "room": ROOM_SMTP }])
    );
    // a deleted object is left alone
    let n = h.system_orders.borrow().len();
    place_work(
        &h,
        &json!({ "on": "leave", "filter": "@mail:reportable", "id": "q1", "deleted": true }),
    )
    .unwrap();
    assert_eq!(h.system_orders.borrow().len(), n);
    // the archive order needs no work room: nothing placed
    add_view(&h, "m1", mail_in("m1", &["rA"], Some("mbA"), None));
    let n = h.system_orders.borrow().len();
    place_work(&h, &hook("enter", "@mail:needsArchivePdf", "m1")).unwrap();
    assert_eq!(h.system_orders.borrow().len(), n);
    // a mailbox the depositing drone reaches
    place_work(&h, &hook("enter", "@mail:reachedOverImap", "mbA")).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "mbA", "room": ROOM_DEPOSIT }])
    );
}

#[test]
fn place_work_puts_deposits_by_their_way_and_leaves_tnef_to_the_import() {
    let h = rooms_host();
    add_view(
        &h,
        "dep1",
        json!({ "id": "dep1", "rooms": ["rA"], "parts": [ { "type": DEPOSIT, "attributes": { "depositStatus": "queued", "way": "mail-imap-proposal" } } ] }),
    );
    add_view(
        &h,
        "dep2",
        json!({ "id": "dep2", "rooms": ["rA"], "parts": [ { "type": DEPOSIT, "attributes": { "depositStatus": "queued" } } ] }),
    );
    place_work(
        &h,
        &json!({ "on": "enter", "filter": "@mail:needsDeposit", "id": "dep1" }),
    )
    .unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "dep1", "room": ROOM_DEPOSIT }])
    );
    // without a way no work room
    let n = h.system_orders.borrow().len();
    place_work(
        &h,
        &json!({ "on": "enter", "filter": "@mail:needsDeposit", "id": "dep2" }),
    )
    .unwrap();
    assert_eq!(h.system_orders.borrow().len(), n);
    // TNEF attachments are placed by the import and the stock run, not by the filter
    add_view(&h, "dr", mail_in("dr", &["rA"], Some("mbA"), Some("draft")));
    add_view(&h, "rc", mail_in("rc", &["rA"], Some("mbA"), None));
    for (t, m) in [("t1", "dr"), ("t2", "rc")] {
        add_view(
            &h,
            t,
            json!({ "id": t, "rooms": ["rA"], "parts": [ { "type": ATTACHMENT, "attributes": {} } ], "references": { "mail": [m] } }),
        );
    }
    place_work(
        &h,
        &json!({ "on": "enter", "filter": "@mail:needsTnef", "id": "t1" }),
    )
    .unwrap();
    assert_eq!(h.system_orders.borrow().len(), n);
    place_work(
        &h,
        &json!({ "on": "enter", "filter": "@mail:needsTnef", "id": "t2" }),
    )
    .unwrap();
    assert_eq!(h.system_orders.borrow().len(), n);
}

#[test]
fn follow_mailbox_keeps_a_mail_in_the_room_of_its_mailbox() {
    let h = rooms_host();
    // linked: into the mailbox's room, out of the module room
    add_view(&h, "x1", mail_in("x1", &["room-mail"], Some("mbA"), None));
    follow_mailbox(&h, &json!({ "on": "link", "id": "x1", "other": "mbA" })).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x1", "room": "rA" }, { "op": "remove", "id": "x1", "room": "room-mail" }])
    );
    // unlinked and nowhere else: back into the module room
    add_view(&h, "x2", mail_in("x2", &["rA", ROOM_SMTP], None, None));
    follow_mailbox(&h, &json!({ "on": "unlink", "id": "x2", "other": "mbA" })).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x2", "room": "room-mail" }, { "op": "remove", "id": "x2", "room": "rA" }])
    );
    // a mailbox of a connection falls back to mail-private, never to mail
    add_view(&h, "x3", mail_in("x3", &["rP"], None, None));
    follow_mailbox(&h, &json!({ "on": "unlink", "id": "x3", "other": "mbP" })).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x3", "room": ROOM_PRIVATE }, { "op": "remove", "id": "x3", "room": "rP" }])
    );
    // still linked to a mailbox of that room: stays
    let n = h.system_orders.borrow().len();
    add_view(&h, "x4", mail_in("x4", &["rA"], Some("mbA"), None));
    follow_mailbox(&h, &json!({ "on": "unlink", "id": "x4", "other": "mbA" })).unwrap();
    assert_eq!(h.system_orders.borrow().len(), n);
    // a nested mail lies where its carrier lies: placed, never removed
    let mut x5 = mail_in("x5", &["room-mail"], Some("mbA"), None);
    x5["references"]["carrier"] = json!(["x1"]);
    add_view(&h, "x5", x5);
    follow_mailbox(&h, &json!({ "on": "link", "id": "x5", "other": "mbA" })).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x5", "room": "rA" }])
    );
}

#[test]
fn cancel_send_takes_a_queued_mail_out_of_the_queue() {
    let h = queued_host(true);
    let out = cancel_send(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(out["sendStatus"], "failed");
    let ops = sys_ops(&h);
    let u = ops
        .iter()
        .find(|o| o["op"] == "update" && o["id"] == "d1")
        .unwrap();
    assert_eq!(u["types"][MAIL]["sendStatus"], "failed");
    assert_eq!(u["types"][MAIL]["sendError"], "cancelSend");
    assert_eq!(u["types"][MAIL]["inWindow"], false);
    // a draft: nothing to cancel
    let h = sending_host();
    add_view(&h, "d1", draft_view("draft"));
    assert_eq!(
        err_id(&cancel_send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_queued"
    );
    // a caller who may not write the mail
    let h = queued_host(false);
    assert_eq!(
        err_id(&cancel_send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_a_mail"
    );
    assert!(h.system_orders.borrow().is_empty());
}

/// The caller writes drafts in the mailbox but holds no marker of sending (profile drafter).
fn drafter_host() -> Fake {
    let mut h = sending_host();
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    h
}

/// A drafter deletes a draft whose sending failed or was withdrawn: the whole delete takes the
/// send log with it (its own right on `mail:SendLog`); detaching the log alone stays the module's.
#[test]
fn a_drafter_deletes_a_draft_with_its_send_log() {
    let h = drafter_host();
    let log = crate::order::SEND_LOG;
    let whole = json!({ "phase": "before", "on": "delete", "type": log, "id": "d1", "op": { "op": "delete", "id": "d1" } });
    assert!(check_module_only(&h, &whole).is_ok());
    let detach = json!({ "phase": "before", "on": "delete", "type": log, "id": "d1", "op": { "op": "detach", "id": "d1", "type": log } });
    assert_eq!(
        err_id(&check_module_only(&h, &detach).unwrap_err()),
        "mail.module_only"
    );
    let m = include_str!("../../../i3cm/module.ts");
    let drafter = &m[m.find("{ name: \"drafter\"").unwrap()..];
    let drafter = &drafter[..drafter.find("] },").unwrap()];
    assert!(
        drafter.contains(
            "{ sign: \"+\", art: [\"delete\"], types: [\"mail:SendLog\"], room: \"mail\" }"
        )
    );
}

#[test]
fn a_drafter_writes_drafts_but_does_not_send() {
    let h = drafter_host();
    let out = draft(&h, &json!({ "mailbox": "mb1", "to": ["bob@example.com"], "subject": "Offer", "markdown": "Hello" })).unwrap();
    assert_eq!(out["mail"], "id-m");
    // changing a draft passes the module's hook
    add_view(&h, "d1", plain_draft());
    let edit = json!({ "phase": "before", "id": "d1", "op": { "op": "update", "types": { MAIL: { "subject": "Better offer" } } } });
    assert!(check_mail(&h, &edit).is_ok());
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_sender");
    assert!(e.contains("profile sender"), "{e}");
    assert!(h.system_orders.borrow().is_empty());
    // nor through sendRendered without a mailing
    let items = json!([rendered_item("bob@example.com")]);
    assert_eq!(
        err_id(&send_rendered(&h, &json!({ "mailbox": "mb1", "items": items })).unwrap_err()),
        "mail.not_sender"
    );
    assert!(h.system_orders.borrow().is_empty());
    // an approved mailing names who sends it: its dispatcher hands it over without the marker
    mailing_of(&h, "approved", "acct-person");
    let mut keyed = rendered_item("bob@example.com");
    keyed["key"] = json!("row-1");
    let out = send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "campaign": "c1", "items": [keyed] }),
    )
    .unwrap();
    assert_eq!(out["results"][0]["id"], "id-m0");
}

#[test]
fn a_sender_sends_and_takes_back() {
    // profile sender: the marker of sending at the room of the mailbox
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    assert_eq!(
        send(&h, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "queued"
    );
    let h = queued_host(true);
    assert_eq!(
        cancel_send(&h, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "failed"
    );
    // a drafter who may write the queued mail cannot take it back
    let mut h = queued_host(true);
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    let e = cancel_send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_sender");
    assert!(h.system_orders.borrow().is_empty());
    // the mailbox of a queued mail read from `queueMailbox` when the reference is gone
    let h = queued_host(true);
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["references"] = json!({});
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["queueMailbox"] = json!("mb1");
    let mut g = h;
    g.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    assert_eq!(
        err_id(&cancel_send(&g, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
}

#[test]
fn a_campaign_is_sent_only_from_the_mailing_s_mailbox() {
    // the dispatcher of an approved mailing of another mailbox sends nothing from this one, also
    // not without the marker of sending
    let h = drafter_host();
    mailing_of(&h, "approved", "acct-person");
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "c1")
        .unwrap()
        .1["references"] = json!({ "mailbox": ["mb2"] });
    let mut keyed = rendered_item("bob@example.com");
    keyed["key"] = json!("row-1");
    let p = json!({ "mailbox": "mb1", "campaign": "c1", "items": [keyed] });
    assert_eq!(
        err_id(&send_rendered(&h, &p).unwrap_err()),
        "mail.campaign_not_released"
    );
    // a mailing that names no mailbox the caller sees: the same
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "c1")
        .unwrap()
        .1["references"] = json!({});
    assert_eq!(
        err_id(&send_rendered(&h, &p).unwrap_err()),
        "mail.campaign_not_released"
    );
    assert!(h.system_orders.borrow().is_empty());
    // its own mailbox: queued
    mailing_of(&h, "approved", "acct-person");
    assert!(send_rendered(&h, &p).unwrap()["results"][0]["id"].is_string());
}

#[test]
fn a_drafter_neither_sends_again_nor_takes_back_a_mail_of_a_campaign() {
    // a failed mail of sendRendered is queued again by `send`, which needs the profile sender
    let h = drafter_host();
    mailing_of(&h, "approved", "acct-person");
    let mailing_mail = |status: &str| {
        json!({ "id": "d1", "room": "r1",
        "parts": [ { "type": MAIL, "attributes": { "subject": "News", "to": ["bob@example.com"], "sendStatus": status, "prerendered": true, "campaign": "c1", "campaignKey": "row-1" } } ],
        "references": { "mailbox": ["mb1"] } })
    };
    add_view(&h, "d1", mailing_mail("failed"));
    assert_eq!(
        err_id(&send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
    let h = drafter_host();
    add_view(&h, "d1", mailing_mail("queued"));
    assert_eq!(
        err_id(&cancel_send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
    assert!(h.system_orders.borrow().is_empty());
}

/// The caller's view of `d1` names no mailbox (the kernel hides a reference whose target the
/// caller cannot read); the carrier sees it.
struct MailboxHidden(Fake);
impl Host for MailboxHidden {
    fn get(&self, id: &str) -> Result<Value, String> {
        let mut v = self.0.get(id)?;
        if id == "d1" {
            v["references"] = json!({});
        }
        Ok(v)
    }
    fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
        self.0.query(t, f)
    }
    fn order(&self, o: &Value) -> Result<Value, String> {
        self.0.order(o)
    }
    fn order_as_system(&self, o: &Value) -> Result<Value, String> {
        self.0.order_as_system(o)
    }
    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        self.0.get_as_system(id)
    }
    fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
        self.0.query_as_system(t, f)
    }
    fn may(&self, i: &str, a: &str) -> Result<bool, String> {
        self.0.may(i, a)
    }
    fn now(&self) -> chrono::DateTime<Utc> {
        self.0.now()
    }
}

#[test]
fn cancel_send_finds_a_hidden_mailbox_as_the_carrier() {
    // a drafter who cannot see the mailbox is still refused
    let mut h = queued_host(true);
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    let hid = MailboxHidden(h);
    assert_eq!(
        err_id(&cancel_send(&hid, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
    assert!(hid.0.system_orders.borrow().is_empty());
    // a sender takes it back
    let hid = MailboxHidden(queued_host(true));
    assert_eq!(
        cancel_send(&hid, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "failed"
    );
    // the mailbox named only in `queueMailbox`: a drafter is refused, a sender takes it back
    let queue_only = |h: &Fake| {
        let mut views = h.views.borrow_mut();
        let v = &mut views.iter_mut().find(|(i, _)| i == "d1").unwrap().1;
        v["references"] = json!({});
        v["parts"][0]["attributes"]["queueMailbox"] = json!("mb1");
    };
    let mut h = queued_host(true);
    queue_only(&h);
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    assert_eq!(
        err_id(&cancel_send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
    let h = queued_host(true);
    queue_only(&h);
    assert_eq!(
        cancel_send(&h, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "failed"
    );
    // a mail that is not queued: nothing to cancel, before any question of rights
    let mut h = sending_host();
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    add_view(&h, "d1", plain_draft());
    assert_eq!(
        err_id(&cancel_send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_queued"
    );
    // a mail of no mailbox, not even for the carrier: nobody but the module takes it back
    let h = queued_host(true);
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["references"] = json!({});
    let e = cancel_send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_sender");
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn send_finds_a_hidden_mailbox_as_the_carrier() {
    // a drafter who cannot see the mailbox is still refused
    let mut h = drafter_host();
    add_view(&h, "d1", plain_draft());
    h.may = false;
    let hid = MailboxHidden(h);
    assert_eq!(
        err_id(&send(&hid, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
    assert!(hid.0.system_orders.borrow().is_empty());
    // a draft of no mailbox, not even for the carrier, is not sent
    let h = sending_host();
    let mut d = plain_draft();
    d["references"] = json!({});
    add_view(&h, "d1", d);
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_sender");
    assert!(e.contains("no mailbox"), "{e}");
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn a_connection_mailbox_sends_with_the_marker_in_mail_private() {
    // its mails lie in its room and in mail-private: the marker in either counts
    let connection = |h: &Fake| {
        h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "parts": [ { "type": MAILBOX, "attributes": { "name": "pia@example.org", "server": "postzugang", "account": "pia@example.org", "access": "davmail", "connection": "conn1", "smtpServer": "smtp.example.org" } } ] });
    };
    let at_private = |mut h: Fake| {
        connection(&h);
        h.grants
            .push(("r1".into(), "create@mail:SendRight".into(), false));
        h.room_grants
            .push((ROOM_PRIVATE.into(), "create@mail:SendRight".into()));
        h
    };
    let h = at_private(sending_host());
    add_view(&h, "d1", plain_draft());
    assert_eq!(
        send(&h, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "queued"
    );
    let h = at_private(queued_host(true));
    assert_eq!(
        cancel_send(&h, &json!({ "id": "d1" })).unwrap()["sendStatus"],
        "failed"
    );
    // in neither: refused
    let mut h = sending_host();
    connection(&h);
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    add_view(&h, "d1", plain_draft());
    assert_eq!(
        err_id(&send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
    let mut h = queued_host(true);
    connection(&h);
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    assert_eq!(
        err_id(&cancel_send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
}

#[test]
fn the_deprecated_clerk_still_sends() {
    // clerk includes sender: the profile grants the marker of sending
    let includes = |name: &str| {
        let src = include_str!("../../../i3cm/module.ts");
        let at = src.find(&format!("{{ name: \"{name}\"")).unwrap();
        let line = &src[at..at + src[at..].find('\n').unwrap()];
        let from = line.find("includes: [\"").unwrap() + 12;
        line[from..from + line[from..].find('"').unwrap()].to_string()
    };
    assert_eq!(includes("clerk"), "mail:sender");
    assert_eq!(includes("sender"), "mail:drafter");
    assert_eq!(includes("drafter"), "mail:importer");
    assert!(profile_rights("clerk").is_empty(), "no rights of its own");
    assert!(
        profile_rights("sender")
            .iter()
            .any(|(arts, types, room)| arts == &vec!["create".to_string()]
                && types == &vec!["mail:SendRight".to_string()]
                && room == "mail")
    );
    assert!(
        !profile_rights("drafter")
            .iter()
            .any(|(_, types, _)| types.iter().any(|t| t == "mail:SendRight")),
        "a drafter does not send"
    );
}

#[test]
fn send_needs_an_smtp_server_and_no_queued_deposit() {
    let h = sending_host();
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("smtpServer");
    add_view(&h, "d1", draft_view("draft"));
    assert_eq!(
        err_id(&send(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.no_smtp"
    );
    let mut h = queued_deposit_host();
    h.grants.push(("d1".into(), "write@mail:Mail".into(), true));
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.deposit_queued");
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn a_deposit_carries_its_way_and_needs_one() {
    let mut h = deposit_host();
    deposit_preview(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(
        create(&sys_ops(&h), "d")["types"][DEPOSIT]["way"],
        "mail-imap-proposal"
    );
    h.system_orders.borrow_mut().clear();
    let (fp, _) = with_deposit(&mut h, "confirmed");
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "dep1")
        .unwrap()
        .1["parts"][0]["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("way");
    assert_eq!(
        err_id(&deposit(&h, &json!({ "id": "d1", "fingerprint": fp })).unwrap_err()),
        "mail.no_deposit_way"
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn a_queued_mail_keeps_its_mailbox() {
    let h = sending_host();
    add_view(
        &h,
        "q1",
        mail_in("q1", &["r1"], Some("mb1"), Some("queued")),
    );
    add_view(&h, "dr", mail_in("dr", &["r1"], Some("mb1"), Some("draft")));
    for on in ["link", "unlink"] {
        let p = |id: &str| json!({ "phase": "before", "on": on, "id": id, "end": "mailbox", "other": "mb2" });
        assert_eq!(
            err_id(&check_mail(&h, &p("q1")).unwrap_err()),
            "mail.module_only",
            "{on}"
        );
        check_mail(&h, &p("dr")).unwrap();
    }
    let mut s = sending_host();
    s.system = true;
    add_view(
        &s,
        "q1",
        mail_in("q1", &["r1"], Some("mb1"), Some("queued")),
    );
    check_mail(
        &s,
        &json!({ "phase": "before", "on": "link", "id": "q1", "end": "mailbox", "other": "mb2" }),
    )
    .unwrap();
}

#[test]
fn create_mailbox_keeps_below_the_module_room() {
    let h = admin(Fake::with_uploads(&[]));
    add_view(
        &h,
        "pX",
        json!({ "id": "pX", "parts": [ { "type": ROOM, "attributes": { "name": "X" } } ] }),
    );
    assert_eq!(
        err_id(
            &create_mailbox(
                &h,
                &json!({ "name": "n", "server": "s", "account": "a", "parent": "pX" })
            )
            .unwrap_err()
        ),
        "mail.bad_parent"
    );
    assert!(h.orders.borrow().is_empty() && h.system_orders.borrow().is_empty());
    // a room below it passes, and readers are left to the tenant administrator
    add_view(
        &h,
        "pY",
        json!({ "id": "pY", "parts": [ { "type": ROOM, "attributes": { "name": "Y" } } ], "references": { "parent": ["room-mail"] } }),
    );
    let out = create_mailbox(
        &h,
        &json!({ "name": "n", "server": "s", "account": "a", "parent": "pY" }),
    )
    .unwrap();
    assert_eq!(out["readers"]["profile"], "mail:reader");
}

#[test]
fn mailbox_rooms_are_given_and_connection_mailboxes_and_readers_left_alone() {
    let mut h = rooms_host();
    // mbN lies in the module room without a room of its own; mbC is a connection's; mbO lies
    // outside the module room
    add_view(
        &h,
        "mbN",
        json!({ "id": "mbN", "rooms": ["room-mail"], "parts": [ { "type": MAILBOX, "attributes": { "name": "N", "server": "s", "account": "n" } } ] }),
    );
    add_view(
        &h,
        "mbC",
        json!({ "id": "mbC", "rooms": ["room-mail"], "parts": [ { "type": MAILBOX, "attributes": { "name": "C", "server": "postzugang", "account": "c", "access": "davmail", "connection": "conn2" } } ] }),
    );
    add_view(
        &h,
        "mbO",
        json!({ "id": "mbO", "rooms": ["rO"], "parts": [ { "type": MAILBOX, "attributes": { "name": "O", "server": "s", "account": "o" } } ] }),
    );
    add_view(
        &h,
        "rO",
        json!({ "id": "rO", "parts": [ { "type": ROOM, "attributes": { "name": "O" } } ] }),
    );
    h.mailboxes = vec![
        json!({ "id": "mbC" }),
        json!({ "id": "mbN" }),
        json!({ "id": "mbO" }),
    ];
    let out = prepare_stock(&h, &json!({ "after": "mailboxRooms:" })).unwrap();
    assert_eq!(out["done"], 1, "{out}");
    // the connection's mailbox is passed over; one outside the module room is reported, so what
    // is not taken over stays visible
    assert_eq!(out["skipped"], 1);
    assert_eq!(out["failed"], 1);
    assert_eq!(
        out["firstFailure"],
        json!({ "mailbox": "mbO", "error": "mail.mailbox_outside_module", "reason": "outside_module_room" })
    );
    let ops = sys_ops(&h);
    assert!(ops.iter().all(|o| o["id"] != "mbC" && o["from"] != "mbC"));
    assert!(!ops.iter().any(|o| o["reference"] == LINK_READERS));
    assert!(h.orders.borrow().is_empty(), "only as the carrier");
}

#[test]
fn prepare_stock_works_in_phases_and_batches() {
    let mut h = rooms_host();
    // phase mailboxes: mailboxes the depositing drone reaches go into its work room
    h.found
        .borrow_mut()
        .push(("@reachedOverImap".into(), json!([{ "id": "mbA" }])));
    h.found
        .borrow_mut()
        .push(("@localFolder".into(), json!([])));
    h.found
        .borrow_mut()
        .push(("@withoutChannel".into(), json!([])));
    let out = prepare_stock(&h, &json!({})).unwrap();
    assert_eq!(out["phase"], "folders");
    assert_eq!(out["next"], "mailboxRooms:");
    let out = prepare_stock(&h, &json!({ "after": out["next"] })).unwrap();
    assert_eq!(out["phase"], "mailboxRooms");
    assert_eq!(out["next"], "channel:");
    let out = prepare_stock(&h, &json!({ "after": out["next"] })).unwrap();
    assert_eq!(out["phase"], "channel");
    assert_eq!(out["next"], "mailboxes:");
    let out = prepare_stock(&h, &json!({ "after": out["next"] })).unwrap();
    assert_eq!(
        out,
        json!({ "phase": "mailboxes", "done": 1, "skipped": 0, "passed": 0, "next": "rooms:" })
    );
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "mbA", "room": ROOM_DEPOSIT }])
    );
    // phase rooms: a mail into the room of its mailbox; not one of a connection's mailbox, not one
    // of a mailbox the caller may not write
    add_view(&h, "x1", mail_in("x1", &["room-mail"], Some("mbA"), None));
    add_view(&h, "x2", mail_in("x2", &["rP"], Some("mbP"), None));
    add_view(
        &h,
        "mbN",
        json!({ "id": "mbN", "rooms": ["rN"], "parts": [ { "type": MAILBOX, "attributes": {} } ], "references": { "room": ["rN"] } }),
    );
    add_view(&h, "x3", mail_in("x3", &["room-mail"], Some("mbN"), None));
    h.grants
        .push(("mbN".into(), "write@mail:Mailbox".into(), false));
    h.found.borrow_mut().push((
        "@inMailbox".into(),
        json!({ "items": [{ "id": "x1" }, { "id": "x2" }, { "id": "x3" }], "next": "x3" }),
    ));
    let out = prepare_stock(&h, &json!({ "after": "rooms:", "limit": 3 })).unwrap();
    assert_eq!(
        out,
        json!({ "phase": "rooms", "done": 2, "skipped": 1, "passed": 0, "next": "rooms:x3" })
    );
    // a connection's mail goes into mail-private as well, never into mail
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x1", "room": "rA" }, { "op": "remove", "id": "x1", "room": "room-mail" },
               { "op": "place", "id": "x2", "room": ROOM_PRIVATE }])
    );
    let q = h.queries.borrow().last().unwrap().1.clone();
    assert_eq!(q["limit"], 3);
    // at most 50 mails per call in this phase
    prepare_stock(&h, &json!({ "after": "rooms:", "limit": 200 })).unwrap();
    assert_eq!(h.queries.borrow().last().unwrap().1["limit"], 50);
    // phase ways: the way from the access of the deposit
    add_view(
        &h,
        "dep9",
        json!({ "id": "dep9", "rooms": ["rA"], "parts": [ { "type": DEPOSIT, "attributes": { "access": "davmail" } } ], "references": { "mail": ["x1"] } }),
    );
    h.found
        .borrow_mut()
        .push(("way.empty()".into(), json!([{ "id": "dep9" }])));
    let out = prepare_stock(&h, &json!({ "after": "ways:" })).unwrap();
    assert_eq!(out["next"], "deposits:");
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "update", "id": "dep9", "types": { DEPOSIT: { "way": "mail-imap-proposal" } } }])
    );
    // the last phase ends
    let out = prepare_stock(&h, &json!({ "after": "deposits:" })).unwrap();
    assert_eq!(out["next"], "recheck:");
    let out = prepare_stock(&h, &json!({ "after": "recheck:" })).unwrap();
    assert_eq!(out["next"], "letterheads:");
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(out["next"], "letterheadDrafts:");
    let out = prepare_stock(&h, &json!({ "after": "letterheadDrafts:" })).unwrap();
    assert_eq!(out["next"], Value::Null);
    // nothing touches readers
    assert!(!sys_ops(&h).iter().any(|o| o["reference"] == LINK_READERS));
    for bad in [
        json!({ "limit": 0 }),
        json!({ "limit": 201 }),
        json!({ "after": "nope:" }),
    ] {
        assert_eq!(
            err_id(&prepare_stock(&h, &bad).unwrap_err()),
            "mail.bad_params",
            "{bad}"
        );
    }
}

#[test]
fn import_into_a_mailbox_needs_the_create_right_there() {
    let mut h = Fake::new();
    h.grants
        .push(("r1".into(), "create@mail:Mail".into(), false));
    assert_eq!(
        err_id(&import_eml(&h, PLAIN).unwrap_err()),
        "mail.not_importer"
    );
    // asked at the mailbox's room, not beside the mailbox: since WIT 0.10 that means every room
    // the mailbox lies in, also the work room of the depositing drone, where an importer holds no
    // right (the kernel answers `false` there)
    let mut h = Fake::new();
    h.grants
        .push(("mb1".into(), "create@mail:Mail".into(), false));
    h.grants
        .push(("mb1".into(), "create@mail:MailAttachment".into(), false));
    import_eml(&h, PLAIN).unwrap();
    // a mailbox without a `room` link: asked at the room it lies in apart from the work rooms
    let mut h = Fake::new();
    h.views.borrow_mut()[0].1["rooms"] = json!([ROOM_DEPOSIT, "r1"]);
    h.grants = vec![
        ("r1".into(), "create@mail:Mail".into(), true),
        ("r1".into(), "create@mail:MailAttachment".into(), true),
        (ROOM_DEPOSIT.into(), "create@mail:Mail".into(), false),
    ];
    import_eml(&h, PLAIN).unwrap();
    // the fetcher: written and searched as the carrier
    let h = Fake::new();
    import_eml(&h, PLAIN).unwrap();
    assert!(h.orders.borrow().is_empty());
    assert!(!h.system_orders.borrow().is_empty());
    // the mail in the mailbox's room is looked for as the carrier, originals elsewhere as the caller
    let q = h.queries.borrow();
    assert_eq!(q[0].0, format!("system:{MAIL}"));
    assert_eq!(q[1].0, MAIL);
}

#[test]
fn tickets_are_taken_as_uploads() {
    let mut v =
        json!({ "ticket": "t0", "upload": "u0", "parts": [ { "ticket": "t1" }, { "part": "2" } ] });
    crate::tickets_as_uploads(&mut v);
    assert_eq!(v["upload"], "u0", "an upload given stays");
    assert_eq!(v["parts"][0]["upload"], "t1");
    assert!(v["parts"][1].get("upload").is_none());
}

#[test]
fn no_profile_of_a_person_names_the_private_room() {
    let src = include_str!("../../../i3cm/module.ts");
    let start = src.find("export const profiles").unwrap();
    let end = src[start..].find("export const carriers").unwrap() + start;
    let profiles = &src[start..end];
    let mut seen = 0;
    for block in profiles.split("{ name: \"").skip(1) {
        let name = &block[..block.find('"').unwrap()];
        let person = matches!(
            name,
            "reader"
                | "importer"
                | "drafter"
                | "sender"
                | "clerk"
                | "mailboxAdmin"
                | "mailboxUser"
                | "letterheadEditor"
        );
        if person {
            seen += 1;
            assert!(
                !block.contains("room: \"mail-private\""),
                "profile {name} names mail-private"
            );
        }
        // no right carries a condition: the kernel refuses them
        assert!(!block.contains("when:"), "profile {name} has a condition");
    }
    assert_eq!(seen, 8);
}

#[test]
fn keeper_places_the_channel_part_wherever_it_places_a_mailbox() {
    use crate::channel::CHANNEL;
    let keeper = profile_rights("keeper");
    let moving = |arts: &Vec<String>| -> Vec<String> {
        arts.iter()
            .filter(|a| *a == "place" || *a == "remove")
            .cloned()
            .collect()
    };
    let mut mirrored = vec![];
    for (arts, types, room) in &keeper {
        if !types.iter().any(|t| t == MAILBOX || t == "*") || moving(arts).is_empty() {
            continue;
        }
        if room == "root" {
            continue;
        }
        for a in moving(arts) {
            assert!(
                keeper_holds(&a, CHANNEL, room),
                "keeper may {a} a mailbox in {room} but not its dms:Channel part"
            );
        }
        mirrored.push(room.clone());
    }
    assert_eq!(
        mirrored,
        [
            "mail",
            "mail-private",
            "mail-work/smtp",
            "mail-work/imap-proposal",
            "mail-work/tnef"
        ]
    );
    // at the root room (rooms below connections) the channel part stands beside the mailbox too
    for a in ["place", "remove"] {
        assert!(keeper_holds(a, MAILBOX, "root") && keeper_holds(a, CHANNEL, "root"));
    }
    // no other profile places or removes a mailbox: only the carrier moves mailboxes
    let src = include_str!("../../../i3cm/module.ts");
    let start = src.find("export const profiles").unwrap();
    let end = src[start..].find("export const carriers").unwrap() + start;
    let mut names = 0;
    for block in src[start..end].split("{ name: \"").skip(1) {
        let name = &block[..block.find('"').unwrap()];
        names += 1;
        if name == "keeper" {
            continue;
        }
        for (arts, types, room) in profile_rights(name) {
            assert!(
                moving(&arts).is_empty()
                    || !types
                        .iter()
                        .any(|t| t == MAILBOX || t == CHANNEL || t == "*"),
                "profile {name} places or removes mailboxes in {room}"
            );
        }
    }
    assert!(names > 5);
}

#[test]
fn the_fake_kernel_checks_the_channel_part_of_a_placed_mailbox() {
    let h = rooms_host();
    add_view(
        &h,
        "mbX",
        json!({ "id": "mbX", "room": "rX", "parts": [ { "type": MAILBOX, "attributes": { "name": "x" } } ] }),
    );
    // with both types granted at the root room the place of a mailbox is never refused for
    // its channel part; the check of each type stays (see keeper_places_the_channel_part_...)
    // where keeper places mailboxes it places their channel part as well
    h.order_as_system(&json!([{ "op": "place", "id": "mbX", "room": ROOM_DEPOSIT }]))
        .unwrap();
    h.order_as_system(&json!([{ "op": "remove", "id": "mbX", "room": "room-mail" }]))
        .unwrap();
}

// ---------------------------------------------------------------- profiles with fixed rooms

/// A drone or worker assigned without a room: it holds rights only in the rooms its profile names,
/// so `may` answers yes only for what `grants` says at the objects (and never `create` at a room).
fn fixed_room(mut h: Fake, grants: &[(&str, &str)]) -> Fake {
    h.may = false;
    h.may_read = Some(false);
    h.grants.clear();
    for (i, a) in grants {
        h.grants.push((i.to_string(), a.to_string(), true));
    }
    h
}

#[test]
fn import_and_connection_mailbox_are_checked_at_objects_for_fixed_room_profiles() {
    // the fetching drone: create mails and attachments at the mailbox, reading no mail
    let h = fixed_room(
        Fake::new(),
        &[
            ("r1", "create@mail:Mail"),
            ("r1", "create@mail:MailAttachment"),
        ],
    );
    import_eml(&h, PLAIN).unwrap();
    let h = fixed_room(Fake::new(), &[(ROOM_PRIVATE, "create@mail:Mail")]);
    assert_eq!(
        err_id(&import_eml(&h, PLAIN).unwrap_err()),
        "mail.not_importer"
    );
    // createConnectionMailbox: read the connection and create a mailbox in its room
    let h = fixed_room(
        connection_mailbox_host(),
        &[
            ("conn1", "read"),
            ("conn1", "create@mail:Mailbox+dms:Channel"),
        ],
    );
    create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap();
    for g in [
        vec![("conn1", "read")],
        vec![("conn1", "create@mail:Mailbox+dms:Channel")],
        vec![
            ("conn1", "read"),
            (ROOM_PRIVATE, "create@mail:Mailbox+dms:Channel"),
        ],
    ] {
        let h = fixed_room(connection_mailbox_host(), &g);
        assert_eq!(
            err_id(&create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap_err()),
            "rights.denied",
            "{g:?}"
        );
        assert!(h.system_orders.borrow().is_empty());
    }
}

#[test]
fn deposit_job_needs_only_the_deposit() {
    // the depositing drone reads deposits in its work room and mailboxes, no mail, no attachment
    let mut h = fixed_room(queued_deposit_host(), &[]);
    h.hidden = vec!["d1".into(), "att1".into()];
    let job = deposit_job(&h, &json!({ "id": "dep1" })).unwrap();
    let eml = B64.decode(job["eml"].as_str().unwrap()).unwrap();
    assert!(String::from_utf8(eml).unwrap().contains("Subject: Offer"));
    assert_eq!(job["mailbox"], "mb1");
}

#[test]
fn moved_mails_let_dms_align_their_loose_objects() {
    let mut h = rooms_host();
    h.offers = true;
    // x1 has 60 attachments and an embedded mail e1 with one more, e1 one level further e2 with one
    let mut x1 = mail_in("x1", &["room-mail"], Some("mbA"), None);
    let many: Vec<String> = (0..60).map(|i| format!("a{i:02}")).collect();
    x1["references"]["attachments"] = json!(many);
    x1["references"]["embedded"] = json!(["e1"]);
    add_view(&h, "x1", x1);
    add_view(
        &h,
        "e1",
        json!({ "id": "e1", "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "attachments": ["b1"], "embedded": ["e2"] } }),
    );
    add_view(
        &h,
        "e2",
        json!({ "id": "e2", "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "attachments": ["c1"] } }),
    );
    // the first batch twice (more), the second once
    h.answers.borrow_mut().extend([
        Ok(json!({ "placed": 50, "removed": 0, "more": true, "next": { "ids": ["a40", "a41"], "at": 3 } })),
        Ok(json!({ "placed": 10, "removed": 0 })),
        Ok(json!({ "placed": 12, "removed": 1 })),
    ]);
    follow_mailbox(&h, &json!({ "on": "link", "id": "x1", "other": "mbA" })).unwrap();
    let calls = h.calls.borrow().clone();
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|(op, _)| op == "dms:alignRooms"));
    let ids = |i: usize| calls[i].1["ids"].as_array().unwrap().clone();
    assert_eq!(ids(0).len(), 50);
    assert_eq!(
        calls[1].1,
        json!({ "ids": ["a40", "a41"], "at": 3 }),
        "next passed on unchanged while more"
    );
    assert_eq!(ids(2).len(), 12);
    assert!(ids(2).contains(&json!("b1")) && ids(2).contains(&json!("c1")));
    // a dms without the operation: nothing to align
    h.calls.borrow_mut().clear();
    h.answers
        .borrow_mut()
        .push(Err(error("dms.unknown_operation", "unknown", json!({}))));
    let mut x2 = mail_in("x2", &["room-mail"], Some("mbA"), None);
    x2["references"]["attachments"] = json!(many);
    add_view(&h, "x2", x2);
    follow_mailbox(&h, &json!({ "on": "link", "id": "x2", "other": "mbA" })).unwrap();
    assert_eq!(h.calls.borrow().len(), 1);
    // at most ten rounds per batch
    h.calls.borrow_mut().clear();
    for _ in 0..12 {
        h.answers.borrow_mut().push(Ok(
            json!({ "more": true, "next": { "ids": ["z1"], "at": 1 } }),
        ));
    }
    let mut x3 = mail_in("x3", &["room-mail"], Some("mbA"), None);
    x3["references"]["attachments"] = json!(["z1"]);
    add_view(&h, "x3", x3);
    follow_mailbox(&h, &json!({ "on": "link", "id": "x3", "other": "mbA" })).unwrap();
    assert_eq!(h.calls.borrow().len(), 10);
    // more without next: no blind repetition
    h.calls.borrow_mut().clear();
    h.answers.borrow_mut().clear();
    h.answers.borrow_mut().push(Ok(json!({ "more": true })));
    add_view(&h, "x6", {
        let mut x6 = mail_in("x6", &["room-mail"], Some("mbA"), None);
        x6["references"]["attachments"] = json!(["w1"]);
        x6
    });
    follow_mailbox(&h, &json!({ "on": "link", "id": "x6", "other": "mbA" })).unwrap();
    assert_eq!(h.calls.borrow().len(), 1);
    // prepareStock aligns each mail it moved
    h.calls.borrow_mut().clear();
    h.answers.borrow_mut().clear();
    let mut x4 = mail_in("x4", &["room-mail"], Some("mbA"), None);
    x4["references"]["attachments"] = json!(["y1"]);
    add_view(&h, "x4", x4);
    h.found
        .borrow_mut()
        .push(("@inMailbox".into(), json!([{ "id": "x4" }])));
    prepare_stock(&h, &json!({ "after": "rooms:" })).unwrap();
    assert_eq!(
        h.calls.borrow().clone(),
        vec![("dms:alignRooms".to_string(), json!({ "ids": ["y1"] }))]
    );
    // a mail without attachments, or a kernel that offers no calls: no call
    h.calls.borrow_mut().clear();
    add_view(&h, "x5", mail_in("x5", &["room-mail"], Some("mbA"), None));
    follow_mailbox(&h, &json!({ "on": "link", "id": "x5", "other": "mbA" })).unwrap();
    assert!(h.calls.borrow().is_empty());
    let h = rooms_host();
    let mut x1 = mail_in("x1", &["room-mail"], Some("mbA"), None);
    x1["references"]["attachments"] = json!(["a1"]);
    add_view(&h, "x1", x1);
    follow_mailbox(&h, &json!({ "on": "link", "id": "x1", "other": "mbA" })).unwrap();
    assert!(h.calls.borrow().is_empty());
}

#[test]
fn mails_of_a_connection_mailbox_lie_in_its_room_and_in_mail_private() {
    let mut h = Fake::with_uploads(&[]);
    h.grants
        .push(("rP".into(), "create@mail:Mail".into(), true));
    h.grants
        .push(("rP".into(), "create@mail:MailAttachment".into(), true));
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "rP", "rooms": ["rP", ROOM_PRIVATE], "parts": [ { "type": MAILBOX, "attributes": { "name": "p", "server": "postzugang", "account": "p@example.org", "access": "davmail", "connection": "conn1" } } ], "references": { "room": ["rP"] } });
    import_eml(&h, &with_files(&["a.pdf"])).unwrap();
    let ops = sys_ops(&h);
    assert_eq!(create(&ops, "m")["room"], ROOM_PRIVATE);
    // the mail is placed in the mailbox's room; its attachment leaves the room it was made in and
    // follows the mail
    assert!(ops.contains(&json!({ "op": "place", "id": "m", "room": "rP" })));
    assert!(ops.contains(&json!({ "op": "remove", "id": "m_a1", "room": ROOM_PRIVATE })));
    assert!(!ops.iter().any(|o| o["op"] == "place" && o["id"] == "m_a1"));
    // a relinked mail of such a mailbox stays in mail-private
    let h = rooms_host();
    add_view(&h, "x1", mail_in("x1", &[ROOM_PRIVATE], Some("mbP"), None));
    follow_mailbox(&h, &json!({ "on": "link", "id": "x1", "other": "mbP" })).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x1", "room": "rP" }])
    );
}

#[test]
fn a_mail_moves_between_private_and_module_rooms_with_its_mailbox() {
    let h = rooms_host();
    // linked to a connection's mailbox: out of mail, into mail-private and the mailbox's room
    add_view(&h, "x1", mail_in("x1", &["room-mail"], Some("mbP"), None));
    follow_mailbox(&h, &json!({ "on": "link", "id": "x1", "other": "mbP" })).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x1", "room": "rP" }, { "op": "place", "id": "x1", "room": ROOM_PRIVATE },
               { "op": "remove", "id": "x1", "room": "room-mail" }])
    );
    // and back: linked to a mailbox below mail, it leaves mail-private
    add_view(
        &h,
        "x2",
        mail_in("x2", &["rP", ROOM_PRIVATE], Some("mbA"), None),
    );
    follow_mailbox(&h, &json!({ "on": "link", "id": "x2", "other": "mbA" })).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x2", "room": "rA" }, { "op": "remove", "id": "x2", "room": ROOM_PRIVATE }])
    );
}

#[test]
fn imported_parts_follow_their_mail() {
    let h = Fake::new();
    import_eml(&h, &with_files(&["a.pdf", "b.pdf"])).unwrap();
    // the first system order moves the parts; a later one freezes the mail
    let first = h.system_orders.borrow()[0].clone();
    let ops = first
        .get("ops")
        .unwrap_or(&first)
        .as_array()
        .cloned()
        .unwrap();
    let room = create(&ops, "m")["room"].clone();
    for r in ["m_a1", "m_a2"] {
        assert!(
            ops.contains(&json!({ "op": "remove", "id": r, "room": room })),
            "{r}"
        );
    }
    // the removals come after the links that make them parts
    let last_link = ops.iter().rposition(|o| o["op"] == "link").unwrap();
    let first_remove = ops.iter().position(|o| o["op"] == "remove").unwrap();
    assert!(first_remove > last_link);
    assert!(!ops.iter().any(|o| o["op"] == "remove" && o["id"] == "m"));
}

#[test]
fn send_rendered_calls_into_one_mailbox_are_serialised() {
    let mut h = sending_host();
    h.views.borrow_mut()[0].1["_version"] = json!(7);
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["queueSeq"] = json!(4);
    h.grants
        .push(("r1".into(), "create@mail:Mail".into(), true));
    send_rendered(&h, &json!({ "mailbox": "mb1", "items": [ { "to": ["a@example.com"], "subject": "Hi", "parts": { "text": "Hello" } } ] })).unwrap();
    let o = h.system_orders.borrow().last().unwrap().clone();
    assert_eq!(o["expectVersions"]["mb1"], 7);
    assert!(o["ops"].as_array().unwrap().contains(
        &json!({ "op": "update", "id": "mb1", "types": { MAILBOX: { "queueSeq": 5 } } })
    ));
    // only the module writes queueSeq
    let p = json!({ "phase": "before", "on": "update", "type": MAILBOX, "id": "mb1", "op": { "op": "update", "id": "mb1", "types": { MAILBOX: { "queueSeq": 9 } } } });
    assert_eq!(
        err_id(&check_mailbox_room(&h, &p).unwrap_err()),
        "mail.module_only"
    );
    h.system = true;
    check_mailbox_room(&h, &p).unwrap();
}

#[test]
fn prepare_stock_takes_mails_of_a_taken_over_mailbox_out_of_its_earlier_room() {
    let h = rooms_host();
    // mbP was taken over: its mail still lies in the room below the removed connection's room
    add_view(
        &h,
        "x9",
        mail_in(
            "x9",
            &["rOld", "rProject", ROOM_PRIVATE, ROOM_SMTP],
            Some("mbP"),
            None,
        ),
    );
    // the earlier room was made by the module; another module placed the mail in rProject
    add_view(
        &h,
        "rOld",
        json!({ "id": "rOld", "created_by": SYSTEM_ACCOUNT, "parts": [ { "type": ROOM, "attributes": { "name": "old" } } ] }),
    );
    add_view(
        &h,
        "rProject",
        json!({ "id": "rProject", "created_by": "acct-projects", "parts": [ { "type": ROOM, "attributes": { "name": "p" } } ] }),
    );
    h.found
        .borrow_mut()
        .push(("@inMailbox".into(), json!([{ "id": "x9" }])));
    prepare_stock(&h, &json!({ "after": "rooms:" })).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "place", "id": "x9", "room": "rP" }, { "op": "remove", "id": "x9", "room": "rOld" }]),
        "only the room the module made is left"
    );
}

// ---------------------------------------------------------------- rooms the module gives existing mailboxes

/// The end state of a carrier order that gave mailbox `mb1` (made on 2026-11-01) the room `id-r`,
/// made now by `by`: the mailbox lies in it and points to it.
fn late_room_end_state(by: &str) -> Fake {
    let mut h = hook_host(&["id-r"]);
    {
        let mut v = h.views.borrow_mut();
        v[0].1["room"] = json!("id-r");
        v[0].1["rooms"] = json!(["id-r", ROOM_PRIVATE]);
        let mut r = room_view("id-r", "2026-11-29T18:00:00Z", &["mb1"]);
        r["created_by"] = json!(by);
        v[1] = ("id-r".into(), r);
    }
    h.mailboxes = vec![json!({ "id": "mb1", "room": "id-r" })];
    h
}

/// `checkMailboxRoom` in phase `commit` after such an order. The kernel runs it in the identity of
/// whoever started the order, not as the carrier, so only the room's creator tells it apart.
fn assert_the_hook_passes_a_room_the_module_made() {
    let link = json!({ "phase": "commit", "on": "link", "reference": LINK_MAILBOX_ROOM, "id": "mb1", "end": "room", "other": "id-r" });
    let h = late_room_end_state(SYSTEM_ACCOUNT);
    assert!(!h.is_system().unwrap());
    check_mailbox_room(&h, &link).unwrap();
    // a room someone else made after the mailbox is still refused
    let h = late_room_end_state("acct-admin");
    assert_eq!(
        err_id(&check_mailbox_room(&h, &link).unwrap_err()),
        "mail.no_room_of_its_own"
    );
    // and a mailbox made after the module's room cannot claim it
    let h = late_room_end_state(SYSTEM_ACCOUNT);
    h.views.borrow_mut()[0].1["created_at"] = json!("2026-11-29T18:00:30Z");
    assert_eq!(
        err_id(&check_mailbox_room(&h, &link).unwrap_err()),
        "mail.no_room_of_its_own"
    );
}

/// The order created a room (`r` below a connection's room, `room-<mailbox>` below a module
/// room) and pointed `mailbox` to it.
fn assert_room_given(ops: &[Value], mailbox: &str) {
    let own = format!("room-{mailbox}");
    let r = if ops
        .iter()
        .any(|o| o["op"] == "create" && o["ref"] == own.as_str())
    {
        own
    } else {
        "r".to_string()
    };
    assert!(
        ops.iter()
            .any(|o| o["op"] == "create" && o["ref"] == r.as_str())
    );
    assert!(
        ops.iter().any(|o| *o
            == json!({ "op": "link", "reference": LINK_MAILBOX_ROOM, "from": mailbox, "to": r }))
    );
}

#[test]
fn prepare_stock_moves_a_mailbox_out_of_its_room_never_out_of_its_work_room() {
    let mut h = rooms_host();
    // as at the runtime test: the mailboxes lie in the module room and, reached over IMAP, in the
    // work room of the depositing drone; the kernel wants `from` then
    for id in ["mbV", "mbW"] {
        add_view(
            &h,
            id,
            json!({ "id": id, "rooms": ["room-mail", ROOM_DEPOSIT], "parts": [ { "type": MAILBOX, "attributes": { "name": id, "server": "s", "account": id } } ] }),
        );
    }
    // one the carrier cannot read is reported and passed over
    h.system_hidden.push("mbX".into());
    h.mailboxes = vec![
        json!({ "id": "mbX" }),
        json!({ "id": "mbV" }),
        json!({ "id": "mbW" }),
    ];
    let out = prepare_stock(&h, &json!({ "after": "mailboxRooms:" })).unwrap();
    assert_eq!(out["done"], 2, "{out}");
    assert_eq!(out["failed"], 1, "{out}");
    // the caller cannot read it either: it is not named
    assert_eq!(out["firstFailure"]["mailbox"], Value::Null, "{out}");
    assert_eq!(out["next"], "channel:");
    let ops = sys_ops(&h);
    for id in ["mbV", "mbW"] {
        assert_room_given(&ops, id);
        let r = format!("room-{id}");
        assert!(
            ops.contains(&json!({ "op": "move", "id": id, "room": r, "from": "room-mail" })),
            "{ops:?}"
        );
    }
    assert!(!ops.iter().any(|o| o["from"] == ROOM_DEPOSIT));
}

#[test]
fn prepare_stock_gives_a_room_but_no_adoption_dms_would_refuse() {
    let mut h = rooms_host();
    h.offers = true;
    h.system_may = false;
    add_view(
        &h,
        "mbN",
        json!({ "id": "mbN", "rooms": ["room-mail"], "parts": [ { "type": MAILBOX, "attributes": { "name": "N", "server": "s", "account": "n" } } ] }),
    );
    h.mailboxes = vec![json!({ "id": "mbN" })];
    let out = prepare_stock(&h, &json!({ "after": "mailboxRooms:" })).unwrap();
    assert_eq!(out["done"], 1, "{out}");
    assert_eq!(out["failed"], 1, "{out}");
    assert_eq!(out["firstFailure"]["reason"], "not_writable");
    assert_room_given(&sys_ops(&h), "mbN");
    assert!(adopt_calls(&h).is_empty());
}

#[test]
fn repair_of_a_connection_mailbox_passes_the_room_hook() {
    let mut h = connection_mailbox_host();
    h.mailboxes
        .push(json!({ "id": "mb7", "connection": "conn1" }));
    add_view(
        &h,
        "mb7",
        json!({ "id": "mb7", "parts": [ { "type": MAILBOX, "attributes": { "server": "postzugang", "access": "davmail", "account": "pia@example.org", "connection": "conn1" } } ], "references": {} }),
    );
    create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap();
    assert_room_given(&sys_ops(&h), "mb7");
    assert_the_hook_passes_a_room_the_module_made();
}

#[test]
fn adopting_a_connection_mailbox_passes_the_room_hook() {
    let mut h = connection_mailbox_host();
    h.mailboxes
        .push(json!({ "id": "mb9", "server": "postzugang", "account": "pia@example.org" }));
    add_view(
        &h,
        "mb9",
        json!({ "id": "mb9", "_version": 4, "parts": [ { "type": MAILBOX, "attributes": { "name": "pia@example.org", "server": "postzugang", "account": "pia@example.org", "access": "davmail", "connection": "conn0" } } ], "references": { "room": ["r9"] } }),
    );
    let out = create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap();
    assert_eq!(out["adopted"], true);
    assert_room_given(&sys_ops(&h), "mb9");
    assert_the_hook_passes_a_room_the_module_made();
}

#[test]
fn setup_does_no_work_over_the_stock() {
    let mut h = rooms_host();
    add_view(
        &h,
        "mbN",
        json!({ "id": "mbN", "rooms": ["room-mail"], "parts": [ { "type": MAILBOX, "attributes": { "name": "N", "server": "s", "account": "n" } } ] }),
    );
    h.mailboxes = vec![json!({ "id": "mbN" })];
    let out = setup(&h, &json!({})).unwrap();
    assert_eq!(
        out,
        json!({ "linked": 0, "created": 0, "skipped": [], "more": false, "pendingMailboxRooms": true, "pendingChannels": true })
    );
    assert_only_the_cursor_key(&h);
    h.mailboxes = vec![];
    assert_eq!(setup(&h, &json!({})).unwrap()["pendingMailboxRooms"], false);
}

#[test]
fn prepare_stock_mailbox_rooms_pass_the_room_hook() {
    let mut h = rooms_host();
    add_view(
        &h,
        "mbN",
        json!({ "id": "mbN", "rooms": ["room-mail"], "parts": [ { "type": MAILBOX, "attributes": { "name": "N", "server": "s", "account": "n" } } ] }),
    );
    h.mailboxes = vec![json!({ "id": "mbN" })];
    let out = prepare_stock(&h, &json!({ "after": "mailboxRooms:" })).unwrap();
    assert_eq!(out["done"], 1, "{out}");
    assert_room_given(&sys_ops(&h), "mbN");
    assert_the_hook_passes_a_room_the_module_made();
}

#[test]
fn mailbox_rooms_reach_mailboxes_behind_those_left() {
    let mut h = rooms_host();
    // 150 mailboxes of connections come first in the query; mbZ needs a room
    for i in 0..150 {
        let id = format!("mbC{i:03}");
        add_view(
            &h,
            &id,
            json!({ "id": id, "rooms": ["room-mail"], "parts": [ { "type": MAILBOX, "attributes": { "name": "C", "server": "postzugang", "account": "c", "access": "davmail", "connection": format!("conn{i}") } } ] }),
        );
        h.mailboxes.push(json!({ "id": id }));
    }
    add_view(
        &h,
        "mbZ",
        json!({ "id": "mbZ", "rooms": ["room-mail"], "parts": [ { "type": MAILBOX, "attributes": { "name": "Z", "server": "s", "account": "z" } } ] }),
    );
    h.mailboxes.push(json!({ "id": "mbZ" }));
    let (mut after, mut done, mut skipped) = ("mailboxRooms:".to_string(), 0, 0);
    while after.starts_with("mailboxRooms:") {
        let out = prepare_stock(&h, &json!({ "after": after, "limit": 200 })).unwrap();
        done += out["done"].as_u64().unwrap();
        skipped += out["skipped"].as_u64().unwrap();
        after = out["next"].as_str().unwrap_or("").to_string();
    }
    assert_eq!((done, skipped), (1, 150));
    assert_room_given(&sys_ops(&h), "mbZ");
}

#[test]
fn send_rendered_fails_closed_without_the_mailbox_version() {
    let h = rendering_host();
    h.views.borrow_mut()[0].1["_version"] = json!("x");
    assert_eq!(
        err_id(&send_rendered(&h, &json!({ "mailbox": "mb1", "items": [ { "to": ["a@example.com"], "subject": "Hi", "parts": { "text": "Hello" } } ] })).unwrap_err()),
        "mail.kernel_too_old"
    );
    assert!(h.system_orders.borrow().is_empty());
}

// ---------------------------------------------------------------- freezing

fn import_into(h: &Fake, folder: Option<&str>, eml: &str) -> Result<Value, String> {
    let mut p = json!({ "mailbox": "mb1", "base64": b64(eml) });
    if let Some(f) = folder {
        p["folder"] = json!(f);
    }
    import(h, &p)
}

const PLAIN_MAIL: &str =
    "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\n\r\nhello\r\n";

#[test]
fn an_imported_mail_stays_open_with_its_marker_and_archive_order() {
    for folder in [None, Some("INBOX/Archiv"), Some("Junk")] {
        let h = Fake::new();
        let out = import_into(&h, folder, PLAIN_MAIL).unwrap();
        assert_eq!(out["frozen"], false, "{folder:?}");
        assert_eq!(out["waiting"], "archive");
        let last = h.system_orders.borrow().last().cloned().unwrap();
        let ops = last.as_array().unwrap();
        let imported = ops
            .iter()
            .find(|o| o["op"] == "attach" && o["type"] == "mail:Imported")
            .unwrap();
        assert_eq!(imported["id"], "id-m");
        assert_eq!(imported["values"]["importedVia"], "import");
        assert!(imported["values"]["importedAt"].is_string());
        assert!(
            ops.iter().any(|o| o["op"] == "attach"
                && o["id"] == "id-m"
                && o["type"] == "mail:ArchiveOrder")
        );
        assert!(!ops.iter().any(|o| o["op"] == "freeze"));
        assert!(
            !sys_ops(&h)
                .iter()
                .any(|o| o["types"].get(ARCHIVE_TASK).is_some())
        );
    }
    // archive false: no archive order, the flag is stored; the origin is named
    let h = Fake::new();
    let mut p = json!({ "mailbox": "mb1", "base64": b64(PLAIN_MAIL) });
    p["archive"] = json!(false);
    p["origin"] = json!("imap");
    let out = import(&h, &p).unwrap();
    assert!(out["waiting"].is_null());
    let ops = sys_ops(&h);
    assert!(!ops.iter().any(|o| o["type"] == "mail:ArchiveOrder"));
    assert!(
        ops.iter()
            .any(|o| o["op"] == "update" && o["types"][MAIL]["archive"] == false)
    );
    assert!(
        ops.iter()
            .any(|o| o["type"] == "mail:Imported" && o["values"]["importedVia"] == "imap")
    );
    let mut p = json!({ "mailbox": "mb1", "base64": b64(PLAIN_MAIL) });
    p["archive"] = json!("no");
    assert_eq!(
        err_id(&import(&Fake::new(), &p).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn trash_and_drafts_are_handled_like_any_folder() {
    for folder in ["Trash", "Drafts"] {
        let h = Fake::new();
        let out = import_into(&h, Some(folder), PLAIN_MAIL).unwrap();
        assert_eq!(out["frozen"], false);
        assert_eq!(out["waiting"], "archive");
        assert!(!sys_ops(&h).iter().any(|o| o["op"] == "freeze"), "{folder}");
        assert!(
            sys_ops(&h).iter().any(|o| o["type"] == "mail:ArchiveOrder"),
            "{folder}"
        );
        assert!(
            sys_ops(&h).iter().any(|o| o["type"] == "mail:Imported"),
            "{folder}"
        );
    }
}

#[test]
fn a_room_the_module_may_not_freeze_in_refuses_the_import() {
    let mut h = Fake::new();
    h.system_may = false;
    let e = import_into(&h, None, PLAIN_MAIL).unwrap_err();
    assert_eq!(err_id(&e), "mail.cannot_freeze");
    // in Trash as well: every folder freezes
    let mut t = Fake::new();
    t.system_may = false;
    assert_eq!(
        err_id(&import_into(&t, Some("Trash"), PLAIN_MAIL).unwrap_err()),
        "mail.cannot_freeze"
    );
}

#[test]
fn a_mail_with_winmail_dat_gets_a_tnef_order() {
    let eml = "From: a@example.org\r\nDate: Thu, 26 Nov 2026 09:00:00 +0000\r\nSubject: s\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: text/plain\r\n\r\nsee attached\r\n--M\r\nContent-Type: application/ms-tnef\r\nContent-Disposition: attachment; filename=\"winmail.dat\"\r\nContent-Transfer-Encoding: base64\r\n\r\neJ8+IhAA\r\n--M--\r\n";
    let h = Fake::new();
    let out = import_into(&h, None, eml).unwrap();
    assert_eq!(out["frozen"], false);
    assert_eq!(out["waiting"], "tnef");
    let att = out["attachments"][0].as_str().unwrap().to_string();
    let last = h.system_orders.borrow().last().cloned().unwrap();
    let ops = last.as_array().unwrap();
    assert!(
        ops.iter()
            .any(|o| o["op"] == "attach" && o["id"] == att && o["type"] == "mail:TnefOrder")
    );
    // no archive order yet: the TNEF parts come first
    assert!(!ops.iter().any(|o| o["type"] == "mail:ArchiveOrder"));
    assert!(
        !ops.iter()
            .any(|o| o["op"] == "place" || o["op"] == "freeze")
    );
}

#[test]
fn a_sent_mail_gets_its_archive_order_and_a_failed_one_does_not() {
    let h = queued_host(true);
    {
        let mut v = h.views.borrow_mut();
        let d = &mut v.iter_mut().find(|(i, _)| i == "d1").unwrap().1;
        d["parts"][0]["attributes"]["contentHash"] = json!("mailv2:ab");
        d["content"] = json!({ "sha256": "ab".repeat(32), "mediaType": "message/rfc822" });
    }
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    let ops = sys_ops(&h);
    assert!(!ops.iter().any(|o| o["op"] == "freeze"));
    assert!(
        ops.iter()
            .any(|o| o["op"] == "attach" && o["id"] == "d1" && o["type"] == "mail:ArchiveOrder")
    );
    // a mail of a mailing gets no archive PDF
    let p = queued_host(true);
    {
        let mut v = p.views.borrow_mut();
        let d = &mut v.iter_mut().find(|(i, _)| i == "d1").unwrap().1;
        d["parts"][0]["attributes"]["contentHash"] = json!("mailv2:ab");
        d["parts"][0]["attributes"]["prerendered"] = json!(true);
        d["content"] = json!({ "sha256": "ab".repeat(32), "mediaType": "message/rfc822" });
    }
    sent(&p, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert!(!sys_ops(&p).iter().any(|o| o["type"] == "mail:ArchiveOrder"));
    for status in ["failed", "retry"] {
        let f = queued_host(true);
        sent(
            &f,
            &json!({ "id": "d1", "status": status, "error": "550 no" }),
        )
        .unwrap();
        assert!(!sys_ops(&f).iter().any(|o| o["op"] == "freeze"), "{status}");
        assert!(
            !sys_ops(&f).iter().any(|o| o["type"] == "mail:ArchiveOrder"),
            "{status}"
        );
    }
}

#[test]
fn a_waiting_or_queued_mail_is_the_modules() {
    let mut h = Fake::new();
    add_view(
        &h,
        "w1",
        json!({ "id": "w1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "waitsFor": "tnef" } } ] }),
    );
    add_view(
        &h,
        "n1",
        json!({ "id": "n1", "room": "r1", "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "carrier": ["w1"] } }),
    );
    for id in ["w1", "n1"] {
        for p in [
            json!({ "phase": "before", "on": "delete", "id": id }),
            json!({ "phase": "before", "on": "content", "id": id }),
            json!({ "phase": "before", "on": "text", "textType": "txt", "id": id }),
            json!({ "phase": "before", "on": "unlink", "end": "carrier", "id": id }),
            json!({ "phase": "before", "on": "update", "id": id, "op": { "op": "update", "types": { DOCUMENT: { "title": "x" } } } }),
        ] {
            assert_eq!(
                err_id(&check_mail(&h, &p).unwrap_err()),
                "mail.module_only",
                "{p}"
            );
        }
        // derived texts and the key dms derives stay free
        check_mail(
            &h,
            &json!({ "phase": "before", "on": "text", "textType": "md", "id": id }),
        )
        .unwrap();
        check_mail(&h, &json!({ "phase": "before", "on": "update", "id": id, "op": { "op": "update", "types": { DOCUMENT: { "contentHash": "x" } } } })).unwrap();
    }
    // waitsFor is written by the module only
    assert_eq!(
        err_id(&check_mail(&h, &json!({ "phase": "before", "on": "update", "id": "w1", "op": { "op": "update", "types": { MAIL: { "waitsFor": null } } } })).unwrap_err()),
        "mail.module_only"
    );
    h.system = true;
    check_mail(
        &h,
        &json!({ "phase": "before", "on": "delete", "id": "w1" }),
    )
    .unwrap();
}

// ---------------------------------------------------------------- freezeStock

fn stock_mail(id: &str, attrs: Value, refs: Value) -> Value {
    let mut a = json!({ "subject": "s", "contentHash": format!("mailv2:{id}") });
    for (k, v) in attrs.as_object().unwrap() {
        a[k] = v.clone();
    }
    // its archive PDF made (a mail without one gets its archive order instead of the freeze)
    let mut r = json!({ "mailbox": ["mbA"], "archivePdf": [format!("pdf-{id}")] });
    for (k, v) in refs.as_object().unwrap() {
        r[k] = v.clone();
    }
    json!({ "id": id, "rooms": ["rA"], "parts": [ { "type": MAIL, "attributes": a } ],
        "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }, "references": r })
}

fn stock_host() -> Fake {
    let mut h = rooms_host();
    h.mailboxes = vec![json!({ "id": "mbA" })];
    h.hidden.push("s5".into());
    h.grants
        .push(("mbX".into(), "write@mail:Mailbox".into(), false));
    let mails = [
        stock_mail("s1", json!({}), json!({})),
        stock_mail("s2", json!({ "folder": "Trash" }), json!({})),
        stock_mail("s3", json!({}), json!({ "attachments": ["ta"] })),
        stock_mail(
            "s4",
            json!({ "sendStatus": "sent" }),
            json!({ "deposit": ["d1", "d2"] }),
        ),
        // hidden from the caller and in a mailbox it may not write
        stock_mail("s5", json!({}), json!({ "mailbox": ["mbX"] })),
        stock_mail("s7", json!({}), json!({ "mailbox": ["mbX"] })),
        stock_mail("s8", json!({ "folder": "Junk" }), json!({})),
    ];
    for m in mails {
        let id = m["id"].as_str().unwrap().to_string();
        add_view(&h, &id, m);
    }
    let mut s6 = stock_mail("s6", json!({}), json!({}));
    s6["frozen"] = json!(true);
    add_view(&h, "s6", s6);
    add_view(
        &h,
        "ta",
        json!({ "id": "ta", "rooms": ["rA"], "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } }, { "type": DOCUMENT, "attributes": { "title": "winmail.dat" } }, { "type": "mail:TnefOrder", "attributes": {} } ],
        "content": { "mediaType": "application/ms-tnef" }, "references": { "mail": ["s3"] } }),
    );
    add_view(
        &h,
        "d1",
        json!({ "id": "d1", "rooms": ["rA"], "parts": [ { "type": DEPOSIT, "attributes": { "depositStatus": "preview" } } ] }),
    );
    add_view(
        &h,
        "d2",
        json!({ "id": "d2", "rooms": ["rA", ROOM_DEPOSIT], "parts": [ { "type": DEPOSIT, "attributes": { "depositStatus": "queued" } } ] }),
    );
    let ids: Vec<Value> = ["s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8"]
        .iter()
        .map(|i| json!({ "id": i }))
        .collect();
    h.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!({ "items": ids, "next": "s8" }),
    ));
    h
}

#[test]
fn freeze_stock_freezes_waits_and_counts() {
    let h = stock_host();
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(
        out,
        json!({ "frozen": 4, "waiting": 1, "archiveOrders": 0, "open": 0, "skipped": 2, "skippedFor": { "notWritable": 2, "cannotFreeze": 0, "waiting": 0 }, "deposits": { "deleted": 1, "failed": 1, "referenced": 0 }, "firstFailure": null, "next": "s8", "dryRun": false })
    );
    assert_eq!(h.system_orders.borrow().len(), 4, "one order per mail");
    let ops = sys_ops(&h);
    // a mail in Trash freezes like any other
    for m in ["s1", "s2", "s4", "s8"] {
        assert!(ops.contains(&json!({ "op": "freeze", "id": m })), "{m}");
    }
    for m in ["s3", "s5", "s6", "s7"] {
        assert!(!ops.contains(&json!({ "op": "freeze", "id": m })), "{m}");
    }
    // s3 waits for its TNEF attachment: nothing written for it
    assert!(!ops.iter().any(|o| o["id"] == "s3" || o["id"] == "ta"));
    assert!(ops.contains(&json!({ "op": "delete", "id": "d1" })));
    assert!(ops.contains(&json!({ "op": "remove", "id": "d2", "room": ROOM_DEPOSIT })));
    assert!(!ops.iter().any(|o| o["types"].get(ARCHIVE_TASK).is_some()));
    // the page asked: default limit, only mails not frozen and not waiting
    let q = h
        .queries
        .borrow()
        .iter()
        .rfind(|(t, _)| t == "system:mail:Mail")
        .cloned()
        .unwrap()
        .1;
    assert_eq!(q["limit"], 50);
    // the named filter alone (a reference only so); the catalog declares what it holds
    assert_eq!(q["where"], "@readyToFreeze");
    let catalog = include_str!("../../../i3cm/module.ts");
    let decl = catalog
        .lines()
        .find(|l| l.trim_start().starts_with("readyToFreeze:"))
        .unwrap();
    assert!(
        decl.contains("_freezable = true")
            && decl.contains("carrier.empty()")
            && decl.contains("importedAt.exists()")
            && decl.contains("bounceUntil <= now()")
    );
}

#[test]
fn freeze_stock_writes_each_mail_alone_and_passes_over_refused_ones() {
    // a mail the kernel refuses (here at the end of its transaction, as a hook would) is skipped
    // as cannotFreeze; the others are frozen
    let h = stock_host();
    h.refuse_end_ids.borrow_mut().push("s2".into());
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["frozen"], 3, "{out}");
    assert_eq!(out["skippedFor"]["cannotFreeze"], 1, "{out}");
    assert_eq!(
        out["firstFailure"],
        json!({ "mail": "s2", "error": "integrity.violated", "params": { "id": "s2" } })
    );
    assert!(!sys_ops(&h).contains(&json!({ "op": "freeze", "id": "s2" })));
    assert!(h.tx_pending.borrow().is_empty());
    assert!(h.aborted.borrow().is_none(), "the request is not aborted");
    // with no room for another transaction at the first mail the call answers that error
    let busy = Fake {
        fail_system_order: Some(error("tx.too_many", "too many", json!({}))),
        ..stock_host()
    };
    assert_eq!(
        err_id(&freeze_stock(&busy, &json!({})).unwrap_err()),
        "tx.too_many"
    );
}

#[test]
fn freeze_stock_ends_before_a_mail_when_the_kernel_is_busy() {
    // the first mail (s1) goes through, then the kernel has no slot: `next` names s1, where the
    // next call goes on
    let h = stock_host();
    let r = {
        // the end of the second transaction runs out of slots
        struct Busy<'a>(&'a Fake, std::cell::Cell<u32>);
        impl Host for Busy<'_> {
            fn get(&self, id: &str) -> Result<Value, String> {
                self.0.get(id)
            }
            fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
                self.0.query(t, f)
            }
            fn order(&self, o: &Value) -> Result<Value, String> {
                self.0.order(o)
            }
            fn order_as_system(&self, o: &Value) -> Result<Value, String> {
                self.0.order_as_system(o)
            }
            fn get_as_system(&self, id: &str) -> Result<Value, String> {
                self.0.get_as_system(id)
            }
            fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
                self.0.query_as_system(t, f)
            }
            fn may(&self, id: &str, art: &str) -> Result<bool, String> {
                self.0.may(id, art)
            }
            fn may_as_system(&self, id: &str, art: &str) -> Result<bool, String> {
                self.0.may_as_system(id, art)
            }
            fn rooms(&self) -> Result<Value, String> {
                self.0.rooms()
            }
            fn now(&self) -> chrono::DateTime<Utc> {
                self.0.now()
            }
            fn transactions(&self) -> bool {
                true
            }
            fn begin_transaction_as_system(&self, r: &Value) -> Result<Value, String> {
                let n = self.1.get();
                self.1.set(n + 1);
                if n >= 1 {
                    return Err(error("server.busy", "no slot", json!({})));
                }
                self.0.begin_transaction_as_system(r)
            }
            fn order_in_transaction_as_system(&self, tx: &str, o: &Value) -> Result<Value, String> {
                self.0.order_in_transaction_as_system(tx, o)
            }
            fn end_transaction_as_system(&self, tx: &str, r: &Value) -> Result<Value, String> {
                self.0.end_transaction_as_system(tx, r)
            }
            fn rollback_transaction_as_system(&self, tx: &str) -> Result<Value, String> {
                self.0.rollback_transaction_as_system(tx)
            }
        }
        freeze_stock(&Busy(&h, std::cell::Cell::new(0)), &json!({})).unwrap()
    };
    assert_eq!(r["frozen"], 1, "{r}");
    assert_eq!(r["next"], "s1", "{r}");
}

#[test]
fn freeze_stock_dry_run_counts_without_writing() {
    let h = stock_host();
    let out = freeze_stock(&h, &json!({ "dryRun": true })).unwrap();
    assert_eq!(out["dryRun"], true);
    assert_eq!(out["frozen"], 4);
    assert_eq!(
        out["deposits"],
        json!({ "deleted": 1, "failed": 1, "referenced": 0 })
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn freeze_stock_checks_its_parameters_and_the_caller() {
    let h = stock_host();
    for p in [
        json!({ "limits": 5 }),
        json!({ "limit": 0 }),
        json!({ "limit": "5" }),
        json!({ "after": 3 }),
        json!({ "dryRun": "yes" }),
    ] {
        assert_eq!(
            err_id(&freeze_stock(&h, &p).unwrap_err()),
            "mail.bad_params",
            "{p}"
        );
    }
    // more than 100 counts as 100
    freeze_stock(&h, &json!({ "limit": 5000, "dryRun": true })).unwrap();
    let q = h
        .queries
        .borrow()
        .iter()
        .rfind(|(t, _)| t == "system:mail:Mail")
        .cloned()
        .unwrap()
        .1;
    assert_eq!(q["limit"], 100);
    // the time limit reached: the same after again, with a smaller limit
    freeze_stock(&h, &json!({ "after": "s4", "limit": 20, "dryRun": true })).unwrap();
    let q = h
        .queries
        .borrow()
        .iter()
        .rfind(|(t, _)| t == "system:mail:Mail")
        .cloned()
        .unwrap()
        .1;
    assert_eq!(
        (q["after"].clone(), q["limit"].clone()),
        (json!("s4"), json!(20))
    );
    // without a mailbox to write: refused
    let mut d = stock_host();
    d.may = false;
    assert_eq!(
        err_id(&freeze_stock(&d, &json!({})).unwrap_err()),
        "rights.denied"
    );
    assert!(d.system_orders.borrow().is_empty());
}

#[test]
fn freeze_stock_leaves_a_mail_with_its_archive_order_waiting() {
    let h = stock_host();
    {
        let mut v = h.views.borrow_mut();
        let m = &mut v.iter_mut().find(|(i, _)| i == "s4").unwrap().1;
        m["parts"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "type": "mail:ArchiveOrder", "attributes": {} }));
    }
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["waiting"], 2);
    assert!(!sys_ops(&h).contains(&json!({ "op": "freeze", "id": "s4" })));
}

// ---------------------------------------------------------------- addSource

#[test]
fn create_rights_at_a_mailbox_are_asked_at_its_room() {
    // a mailbox of the module: its room counts, mail-private does not
    let mut h = Fake::new();
    assert!(crate::work::may_create_at_mailbox(&h, "mb1", "create@mail:Mail").unwrap());
    h.grants
        .push(("r1".into(), "create@mail:Mail".into(), false));
    h.room_grants
        .push((ROOM_PRIVATE.into(), "create@mail:Mail".into()));
    assert!(!crate::work::may_create_at_mailbox(&h, "mb1", "create@mail:Mail").unwrap());
    // the room of a mailbox the carrier cannot read: none
    assert!(!crate::work::may_create_at_mailbox(&h, "nope", "create@mail:Mail").unwrap());
}

#[test]
fn create_rights_at_a_connection_mailbox_count_in_its_room_or_mail_private() {
    // its mails go to its room (below the connection's room) and to mail-private
    let mut h = Fake::new();
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "parts": [ { "type": MAILBOX, "attributes": { "name": "pia@example.org", "server": "postzugang", "account": "pia@example.org", "access": "davmail", "connection": "conn1" } } ] });
    h.grants
        .push(("r1".into(), "create@mail:Mail".into(), false));
    assert!(!crate::work::may_create_at_mailbox(&h, "mb1", "create@mail:Mail").unwrap());
    // a fetcher holding create in mail-private only
    h.room_grants
        .push((ROOM_PRIVATE.into(), "create@mail:Mail".into()));
    assert!(crate::work::may_create_at_mailbox(&h, "mb1", "create@mail:Mail").unwrap());
    // or create in its room only
    h.room_grants.clear();
    h.grants
        .push(("r1".into(), "create@mail:Mail".into(), true));
    assert!(crate::work::may_create_at_mailbox(&h, "mb1", "create@mail:Mail").unwrap());
}

/// A fetcher holds its rights in `mail-private`, none in the connection's room: it imports into a
/// connection mailbox, whose mails are created in `mail-private`.
#[test]
fn a_fetcher_with_rights_only_in_mail_private_imports_into_a_connection_mailbox() {
    let h = fixed_room(
        Fake::with_uploads(&[]),
        &[
            (ROOM_PRIVATE, "create@mail:Mail"),
            (ROOM_PRIVATE, "create@mail:MailAttachment"),
        ],
    );
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "rP", "rooms": ["rP", ROOM_PRIVATE], "parts": [ { "type": MAILBOX, "attributes": { "name": "p", "server": "postzugang", "account": "p@example.org", "access": "davmail", "connection": "conn1" } } ], "references": { "room": ["rP"] } });
    import_eml(&h, PLAIN).unwrap();
    assert_eq!(create(&sys_ops(&h), "m")["room"], ROOM_PRIVATE);
    // the channel of such a mailbox names mail-private alone
    assert_eq!(
        crate::channel::ingest_rooms(&h, "rP", true).unwrap(),
        vec![ROOM_PRIVATE.to_string()]
    );
    assert_eq!(
        crate::channel::ingest_rooms(&h, "r1", false).unwrap(),
        vec!["r1".to_string()]
    );
}

/// A connection mailbox adopted by an earlier version with two ingest rooms is set to
/// `mail-private` alone by the phase `channel` of `prepareStock` (filter `withoutChannel`), once.
#[test]
fn the_upgrade_sets_the_ingest_rooms_of_a_connection_mailbox_to_mail_private() {
    let m = include_str!("../../../i3cm/module.ts");
    assert!(m.contains("withoutChannel: { type: \"mail:Mailbox\", where: \"kind.empty() or (connection.exists() and ingestRooms.count() > 1) or formerRooms.exists()\" }"));
    let mut h = admin_host();
    h.offers = true;
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "rP", "rooms": ["rP", ROOM_PRIVATE], "parts": [
        { "type": MAILBOX, "attributes": { "name": "p", "server": "postzugang", "account": "p@example.org", "access": "davmail", "connection": "conn1" } },
        { "type": crate::channel::CHANNEL, "attributes": { "name": "p", "kind": "mailbox", "state": "active", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": ["rP", ROOM_PRIVATE] } } ],
        "references": { "room": ["rP"], "channelRoom": ["rP"] } });
    assert!(crate::channel::ensure(&h, "mb1", "rP").unwrap());
    assert_eq!(
        adopt_calls(&h),
        vec![
            json!({ "id": "mb1", "kind": "mailbox", "name": "p", "room": "rP", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": [ROOM_PRIVATE] })
        ]
    );
    // a repeat finds the lists fitting: no second call
    assert!(!crate::channel::ensure(&h, "mb1", "rP").unwrap());
    assert_eq!(adopt_calls(&h).len(), 1);
}

#[test]
fn add_source_records_a_further_source_once() {
    let mut h = rooms_host();
    h.may = false;
    add_view(
        &h,
        "s1",
        stock_mail("s1", json!({}), json!({ "sources": ["src1"] })),
    );
    add_view(
        &h,
        "src1",
        json!({ "id": "src1", "parts": [ { "type": SOURCE, "attributes": { "origin": "imap", "account": "a", "path": "INBOX" } } ] }),
    );
    let p = json!({ "mail": "s1", "origin": "import", "account": "profile1", "path": "box.mbox" });
    assert_eq!(
        err_id(&add_source(&h, &p).unwrap_err()),
        "mail.not_importer"
    );
    h.grants
        .push(("rA".into(), "create@mail:Mail".into(), true));
    let out = add_source(&h, &p).unwrap();
    assert_eq!(out["created"], true);
    let ops = sys_ops(&h);
    let c = ops.iter().find(|o| o["op"] == "create").unwrap();
    assert_eq!(c["types"][SOURCE]["origin"], "import");
    assert_eq!(c["room"], "rA");
    assert!(
        ops.iter()
            .any(|o| o["op"] == "link" && o["reference"] == LINK_SOURCE_MAIL && o["to"] == "s1")
    );
    // the same source again: nothing written
    let n = h.system_orders.borrow().len();
    h.next_operation();
    let again = add_source(
        &h,
        &json!({ "mail": "s1", "origin": "imap", "account": "a", "path": "INBOX" }),
    )
    .unwrap();
    assert_eq!(again["created"], false);
    assert_eq!(h.system_orders.borrow().len(), n);
    // a mail client (an add-on) is an origin of its own
    h.next_operation();
    let client = add_source(
        &h,
        &json!({ "mail": "s1", "origin": "client", "account": "thunderbird", "path": "Inbox" }),
    )
    .unwrap();
    assert_eq!(client["created"], true);
    assert!(
        sys_ops(&h)
            .iter()
            .any(|o| o["op"] == "create" && o["types"][SOURCE]["origin"] == "client")
    );
    for bad in [
        json!({ "mail": "s1", "origin": "ftp", "account": "a" }),
        json!({ "mail": "s1", "origin": "imap" }),
        json!({ "origin": "imap", "account": "a" }),
    ] {
        assert_eq!(
            err_id(&add_source(&h, &bad).unwrap_err()),
            "mail.bad_params",
            "{bad}"
        );
    }
}

// ---------------------------------------------------------------- review fixes

#[test]
fn a_refused_freeze_fails_the_import_after_its_store() {
    // the store order went in; the error returned aborts the operation's transaction with it
    let mut h = Fake::new();
    h.system_may = false;
    let e = import_into(&h, Some("INBOX"), PLAIN_MAIL).unwrap_err();
    assert_eq!(err_id(&e), "mail.cannot_freeze");
    assert_eq!(h.system_orders.borrow().len() + h.orders.borrow().len(), 1);
    assert!(
        !sys_ops(&h)
            .iter()
            .any(|o| o["op"] == "freeze" || o["op"] == "attach")
    );
}

#[test]
fn no_folder_name_keeps_a_mail_open() {
    for folder in [
        "INBOX/Trash",
        "Trash/old",
        "Papierkorb",
        "INBOX.Drafts",
        "trash",
        " DRAFTS ",
    ] {
        let h = Fake::new();
        assert_eq!(
            import_into(&h, Some(folder), PLAIN_MAIL).unwrap()["waiting"],
            "archive",
            "{folder}"
        );
    }
}

#[test]
fn a_sent_report_is_recorded_when_the_mail_cannot_freeze() {
    let mut h = queued_host(true);
    h.system_may = false;
    let out = sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert_eq!(out["sendStatus"], "sent");
    assert_eq!(out["warnings"][0]["error_id"], "mail.cannot_freeze");
    let ops = sys_ops(&h);
    assert!(!ops.iter().any(|o| o["op"] == "freeze"));
    assert!(ops.iter().any(|o| o["op"] == "update"
        && o["id"] == "d1"
        && o["types"][MAIL]["sendStatus"] == "sent"));
    // with the right no warning
    let f = queued_host(true);
    assert!(
        sent(&f, &json!({ "id": "d1", "status": "sent" }))
            .unwrap()
            .get("warnings")
            .is_none()
    );
}

#[test]
fn a_mail_is_not_nested_into_a_protected_one() {
    let h = Fake::new();
    add_view(
        &h,
        "w1",
        json!({ "id": "w1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "waitsFor": "tnef" } } ] }),
    );
    add_view(
        &h,
        "x1",
        json!({ "id": "x1", "room": "r1", "parts": [ { "type": MAIL, "attributes": {} } ] }),
    );
    let p = json!({ "phase": "before", "on": "link", "end": "carrier", "id": "x1", "other": "w1" });
    assert_eq!(err_id(&check_mail(&h, &p).unwrap_err()), "mail.module_only");
    // into an open mail: free
    add_view(
        &h,
        "o1",
        json!({ "id": "o1", "room": "r1", "parts": [ { "type": MAIL, "attributes": {} } ] }),
    );
    check_mail(
        &h,
        &json!({ "phase": "before", "on": "link", "end": "carrier", "id": "x1", "other": "o1" }),
    )
    .unwrap();
}

#[test]
fn freeze_stock_skips_mails_the_module_may_not_freeze() {
    let mut h = stock_host();
    h.system_may = false;
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["frozen"], 0);
    // the right is asked first: s3, which waits for its TNEF attachment, is skipped too, and no
    // archive order is attached where the mail could never freeze
    assert_eq!(out["waiting"], 0);
    assert_eq!(
        out["skippedFor"],
        json!({ "notWritable": 2, "cannotFreeze": 5, "waiting": 0 })
    );
    assert_eq!(out["skipped"], 7);
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn add_source_names_no_unknown_id_to_a_stranger() {
    let mut h = rooms_host();
    h.may = false;
    let e = add_source(
        &h,
        &json!({ "mail": "nope", "origin": "imap", "account": "a" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.not_importer");
    // an unknown id has no room to ask at: also a caller who may create mails elsewhere learns
    // nothing about it
    h.may = true;
    let e = add_source(
        &h,
        &json!({ "mail": "nope", "origin": "imap", "account": "a" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.not_importer");
    // an object that is no mail, in a room where the caller may create mails
    let e = add_source(
        &h,
        &json!({ "mail": "mbA", "origin": "imap", "account": "a" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.not_a_mail");
}

#[test]
fn tasks_and_sources_are_linked_only_by_the_module() {
    let mut h = Fake::new();
    for (t, end) in [(ARCHIVE_TASK, "source"), (SOURCE, "mail")] {
        for on in ["link", "unlink"] {
            let p = json!({ "phase": "before", "on": on, "type": t, "end": end, "id": "k1", "other": "m2" });
            assert_eq!(
                err_id(&check_module_only(&h, &p).unwrap_err()),
                "mail.module_only"
            );
        }
    }
    h.system = true;
    check_module_only(&h, &json!({ "phase": "before", "on": "link", "type": ARCHIVE_TASK, "end": "source", "id": "k1" })).unwrap();
}

#[test]
fn freeze_stock_asks_at_most_a_thousand_mailboxes_first() {
    let mut h = stock_host();
    h.may = false;
    h.mailboxes = (0..1500)
        .map(|i| json!({ "id": format!("mb{i:04}") }))
        .collect();
    // only the 1200th may be written: past the limit of the check, refused
    h.grants
        .push(("mb1199".into(), "write@mail:Mailbox".into(), true));
    assert_eq!(
        err_id(&freeze_stock(&h, &json!({ "dryRun": true })).unwrap_err()),
        "rights.denied"
    );
    // one early in the list: taken
    h.grants
        .push(("mb0009".into(), "write@mail:Mailbox".into(), true));
    freeze_stock(&h, &json!({ "dryRun": true })).unwrap();
}

// ---------------------------------------------------------------- links of frozen mails

#[test]
fn freeze_stock_ends_the_link_to_a_letterhead_before_freezing() {
    let h = stock_host();
    set_view(&h, "s4", &["references", "letterhead"], json!(["lh1"]));
    // a dry run writes nothing, the link included
    freeze_stock(&h, &json!({ "dryRun": true })).unwrap();
    assert!(h.system_orders.borrow().is_empty());
    freeze_stock(&h, &json!({})).unwrap();
    let ops = sys_ops(&h);
    let unlink =
        json!({ "op": "unlink", "id": "s4", "end": "letterhead", "reference": LINK_LETTERHEAD });
    let at = |o: &Value| ops.iter().position(|x| x == o);
    assert!(
        at(&unlink).unwrap() < at(&json!({ "op": "freeze", "id": "s4" })).unwrap(),
        "ended before the freeze"
    );
    // a mail without a letterhead gets no unlink
    assert_eq!(ops.iter().filter(|o| o["op"] == "unlink").count(), 1);
}

/// A frozen received mail, a frozen sent mail, a queued mail and a draft, with their attachments.
fn frozen_links_host() -> Fake {
    let h = Fake::new();
    let mail = |id: &str, frozen: bool, attrs: Value| {
        json!({ "id": id, "rooms": ["r1"], "frozen": frozen, "parts": [ { "type": MAIL, "attributes": attrs } ],
            "references": { "mailbox": ["mb1"], "attachments": [format!("a-{id}")] } })
    };
    add_view(&h, "fr", mail("fr", true, json!({ "folder": "INBOX" })));
    add_view(&h, "fs", mail("fs", true, json!({ "sendStatus": "sent" })));
    add_view(
        &h,
        "q1",
        mail("q1", false, json!({ "sendStatus": "queued" })),
    );
    add_view(
        &h,
        "dr",
        mail("dr", false, json!({ "sendStatus": "draft" })),
    );
    for m in ["fr", "fs", "q1", "dr"] {
        let a = format!("a-{m}");
        add_view(
            &h,
            &a,
            json!({ "id": a, "rooms": ["r1"], "frozen": m.starts_with('f'), "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } } ],
                "references": { "mail": [m] } }),
        );
    }
    add_view(
        &h,
        "new",
        json!({ "id": "new", "rooms": ["r1"], "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } } ] }),
    );
    h
}

#[test]
fn links_at_the_ends_of_a_frozen_mail_are_left_to_the_kernel() {
    // The kernel refuses links and unlinks at the datum ends of a frozen mail with object.frozen
    // (after the hooks); the module's guard does not answer for it with an error of its own, so
    // the caller sees object.frozen. Only a queued mail (or one waiting for TNEF) is refused by the
    // module itself.
    let h = frozen_links_host();
    for end in crate::guard::MAIL_ENDS {
        for on in ["link", "unlink"] {
            for id in ["fr", "fs", "dr"] {
                let p = json!({ "phase": "before", "on": on, "type": MAIL, "end": end, "id": id, "other": "task1" });
                assert_eq!(check_mail(&h, &p).unwrap(), json!({}), "{on} {end} {id}");
            }
            let p = json!({ "phase": "before", "on": on, "type": MAIL, "end": end, "id": "q1", "other": "task1" });
            assert_eq!(
                err_id(&check_mail(&h, &p).unwrap_err()),
                "mail.module_only",
                "{on} {end}"
            );
        }
    }
    // the same at the attachment's own ends
    for end in ["concerns", "duplicateOf"] {
        for id in ["a-fr", "a-fs", "a-dr"] {
            let p = json!({ "phase": "before", "on": "link", "type": ATTACHMENT, "end": end, "id": id, "other": "task1" });
            assert_eq!(check_attachment(&h, &p).unwrap(), json!({}), "{end} {id}");
        }
        let p = json!({ "phase": "before", "on": "link", "type": ATTACHMENT, "end": end, "id": "a-q1", "other": "task1" });
        assert_eq!(
            err_id(&check_attachment(&h, &p).unwrap_err()),
            "mail.module_only"
        );
    }
    // deleting a frozen mail: the kernel refuses (object.frozen), the guard lets it through
    for id in ["fr", "fs"] {
        let p = json!({ "phase": "before", "on": "delete", "type": MAIL, "id": id });
        assert_eq!(check_mail(&h, &p).unwrap(), json!({}), "{id}");
    }
}

#[test]
fn a_new_attachment_at_a_frozen_mail_is_left_to_the_kernel_and_one_at_a_draft_passes() {
    // a file dropped into the folder `attachments` creates an attachment linked at `mail`: at a
    // draft it passes the guard, at a frozen mail the kernel refuses (object.frozen), at a queued
    // mail the module refuses
    let h = frozen_links_host();
    let link = |mail: &str| json!({ "phase": "before", "on": "link", "type": ATTACHMENT, "end": "mail", "id": "new", "other": mail });
    for m in ["dr", "fr", "fs"] {
        assert_eq!(check_attachment(&h, &link(m)).unwrap(), json!({}), "{m}");
    }
    assert_eq!(
        err_id(&check_attachment(&h, &link("q1")).unwrap_err()),
        "mail.module_only"
    );
}

#[test]
fn the_module_registers_no_hook_at_ends_of_other_types() {
    // links whose datum end lies at another object (a task pointing to a mail, a binder holding it
    // in its items) stay free also at a frozen mail: the module guards only the ends a mail and an
    // attachment hold themselves, and its guard ignores any other end it is called for
    let h = frozen_links_host();
    for end in [
        "relatedTasks",
        "binders",
        "documents",
        "archiveCopies",
        "sources",
    ] {
        let p = json!({ "phase": "before", "on": "link", "type": MAIL, "end": end, "id": "q1", "other": "x1" });
        assert_eq!(check_mail(&h, &p).unwrap(), json!({}), "{end}");
    }
    let module = include_str!("../../../i3cm/module.ts");
    let ends: Vec<&str> = module
        .lines()
        .filter(|l| l.contains("type: \"mail:Mail\"") && l.contains("end: \""))
        .filter_map(|l| l.split("end: \"").nth(1)?.split('"').next())
        .collect();
    for e in &ends {
        assert!(
            // `replaces` and `replacedBy` are held by the mail too: only the module links them
            crate::guard::MAIL_ENDS.contains(e)
                || *e == "campaignRef"
                || *e == "letterhead"
                || *e == "letterheadSeries"
                || *e == "letterheadEdition"
                || *e == "replaces"
                || *e == "replacedBy",
            "hook at end {e} of mail:Mail"
        );
    }
    assert!(ends.contains(&"concerns") && ends.contains(&"duplicateOf"));
    assert!(ends.contains(&"replaces") && ends.contains(&"replacedBy"));
}

#[test]
fn queries_of_module_code_follow_no_reference() {
    // the fake host refuses as the kernel does: a reference only through a named filter alone
    no_reference_path(&json!({ "where": "@withoutRoom" }));
    no_reference_path(&json!({ "where": "way.empty() and title = 'room.x'" }));
    for w in [
        "room.empty()",
        "@inMailbox and mailbox.exists()",
        "a = 1 and carrier.empty()",
    ] {
        let r = std::panic::catch_unwind(|| no_reference_path(&json!({ "where": w })));
        assert!(r.is_err(), "{w}");
    }
}

#[test]
fn prepare_stock_renames_localized_drafts_and_trash_folders() {
    let h = rooms_host();
    let mail = |id: &str, folder: &str, extra: Value| {
        let mut a = json!({ "folder": folder });
        for (k, v) in extra.as_object().unwrap() {
            a[k] = v.clone();
        }
        add_view(
            &h,
            id,
            json!({ "id": id, "rooms": ["rA"], "parts": [ { "type": MAIL, "attributes": a } ], "references": { "mailbox": ["mbA"] } }),
        );
    };
    mail("m1", "Entwürfe", json!({}));
    mail("m2", "INBOX/Papierkorb", json!({}));
    mail("m3", "INBOX.Drafts", json!({ "sendStatus": "sent" }));
    add_view(
        &h,
        "m4",
        json!({ "id": "m4", "frozen": true, "rooms": ["rA"], "parts": [ { "type": MAIL, "attributes": { "folder": "Entwürfe" } } ], "references": { "mailbox": ["mbA"] } }),
    );
    mail("m5", "Archiv", json!({}));
    // a mail imported into a room, without a mailbox
    add_view(
        &h,
        "m6",
        json!({ "id": "m6", "rooms": ["rA"], "parts": [ { "type": MAIL, "attributes": { "folder": "entwürfe" } } ], "references": {} }),
    );
    h.found.borrow_mut().push((
        "@localFolder".into(),
        json!([{ "id": "m1" }, { "id": "m2" }, { "id": "m3" }, { "id": "m4" }, { "id": "m5" }, { "id": "m6" }]),
    ));
    let out = prepare_stock(&h, &json!({ "after": "folders:" })).unwrap();
    assert_eq!(
        out,
        json!({ "phase": "folders", "done": 3, "skipped": 3, "passed": 0, "next": "mailboxRooms:" })
    );
    let ops = sys_ops(&h);
    assert_eq!(
        ops,
        vec![
            json!({ "op": "update", "id": "m1", "types": { MAIL: { "folder": "Drafts" } } }),
            json!({ "op": "update", "id": "m2", "types": { MAIL: { "folder": "Trash" } } }),
            json!({ "op": "update", "id": "m6", "types": { MAIL: { "folder": "Drafts" } } }),
        ]
    );
    for (l, _) in crate::freeze::LOCAL_FOLDERS {
        assert!(crate::freeze::known_folder(&format!(" {} ", l.to_uppercase())).is_some());
    }
    assert_eq!(crate::freeze::known_folder("Drafts"), None);
    // as the kernel answers: whole objects; a mail whose folder needs no new name is passed over
    // without being read again, and counts nowhere
    h.system_orders.borrow_mut().clear();
    h.found.borrow_mut().clear();
    let item = |id: &str, folder: &str| json!({ "id": id, "parts": [ { "type": MAIL, "attributes": { "folder": folder } } ] });
    h.found.borrow_mut().push((
        "@localFolder".into(),
        json!([
            item("m1", "Entwürfe"),
            item("m5", "Archiv"),
            item("mX", "INBOX")
        ]),
    ));
    let out = prepare_stock(&h, &json!({ "after": "folders:" })).unwrap();
    assert_eq!(out["done"], 1, "{out}");
    assert_eq!(out["skipped"], 0);
    assert_eq!(out["passed"], 2);
}

// ---------------------------------------------------------------- uncut mails (cutting drone)

#[test]
fn an_original_larger_than_module_code_reads_is_stored_uncut() {
    let host = Fake::with_uploads(&[]);
    let out = import(
        &host,
        &json!({ "mailbox": "mb1", "upload": "huge", "filename": "big.eml", "folder": "INBOX",
            "flags": ["\\Seen"], "receivedAt": "2026-12-09T10:00:00Z", "messageId": "<big@example.org>" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "mail": "id-m", "cut": "pending", "attachments": [], "embedded": [],
            "duplicateOf": null, "frozen": false, "waiting": "cut", "warnings": [] })
    );
    let ops = sys_ops(&host);
    let create = ops.iter().find(|o| o["op"] == "create").unwrap();
    let a = &create["types"][MAIL];
    assert!(a.get("waitsFor").is_none());
    assert_eq!(create["types"][CUT_RECORD]["cutRound"], 1);
    assert_eq!(a["title"], "big.eml");
    assert_eq!(a["documentDate"], "2026-12-09");
    assert_eq!(a["folder"], "INBOX");
    assert_eq!(a["receivedAt"], "2026-12-09T10:00:00Z");
    assert_eq!(a["messageId"], "<big@example.org>");
    assert!(a.get("contentHash").is_none(), "no key before the cut");
    assert!(ops.iter().any(|o| o["op"] == "content"
        && o["upload"] == "huge"
        && o["mediaType"] == "message/rfc822"));
    assert!(
        ops.iter()
            .any(|o| o["op"] == "link" && o["reference"] == LINK_MAILBOX && o["to"] == "mb1")
    );
    // no work room: the record is the work
    assert!(!ops.iter().any(|o| o["op"] == "place"));
    assert!(
        host.orders.borrow().is_empty(),
        "into a mailbox as the carrier"
    );
    // no archive task, no freeze while it waits
    assert!(!ops.iter().any(|o| o["op"] == "freeze"));
}

#[test]
fn errors_that_send_a_mail_to_the_cutting_drone() {
    for id in [
        "mail.too_large",
        "mail.unparsable",
        "mail.too_many_parts",
        "mail.depth_exceeded",
        "module.content_too_large",
    ] {
        assert!(
            crate::uncut::cut_by_drone(&error(id, "x", json!({}))),
            "{id}"
        );
    }
    for id in ["upload.not_found", "mail.no_date", "mail.bad_params"] {
        assert!(
            !crate::uncut::cut_by_drone(&error(id, "x", json!({}))),
            "{id}"
        );
    }
}

/// The sha256 of a stored original in the uncut tests.
const AB12: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

#[test]
fn an_uncut_mail_with_the_same_original_in_the_room_is_refused() {
    let host = Fake::with_uploads(&[]);
    // the stored original of the new mail, and another mail with the same content in the room
    add_view(
        &host,
        "id-m",
        json!({ "id": "id-m", "content": { "sha256": AB12, "mediaType": "message/rfc822" }, "parts": [], "references": {} }),
    );
    add_view(
        &host,
        "old",
        json!({ "id": "old", "rooms": ["r1"], "parts": [], "references": {} }),
    );
    host.found.borrow_mut().push((
        format!("_content.sha256 = '{AB12}'"),
        json!([{ "id": "id-m" }, { "id": "old" }]),
    ));
    let e = import(&host, &json!({ "mailbox": "mb1", "upload": "huge" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.duplicate");
    // in another room: stored, pointing to the original
    let host = Fake::with_uploads(&[]);
    add_view(
        &host,
        "id-m",
        json!({ "id": "id-m", "content": { "sha256": AB12, "mediaType": "message/rfc822" }, "parts": [], "references": {} }),
    );
    add_view(
        &host,
        "old",
        json!({ "id": "old", "rooms": ["elsewhere"], "parts": [], "references": {} }),
    );
    host.found.borrow_mut().push((
        format!("_content.sha256 = '{AB12}'"),
        json!([{ "id": "old" }]),
    ));
    let out = import(&host, &json!({ "mailbox": "mb1", "upload": "huge" })).unwrap();
    assert_eq!(out["duplicateOf"], "old");
    assert!(
        sys_ops(&host)
            .iter()
            .any(|o| o["op"] == "link" && o["reference"] == LINK_DUPLICATE && o["to"] == "old")
    );
}

#[test]
fn reply_and_forward_wait_for_the_cut() {
    let h = Fake::new();
    add_view(
        &h,
        "u1",
        json!({ "id": "u1", "parts": [ { "type": MAIL, "attributes": { "title": "big.eml" } },
            { "type": CUT_RECORD, "attributes": { "cutRound": 1 } } ], "references": { "mailbox": ["mb1"] } }),
    );
    assert_eq!(
        err_id(&reply(&h, &json!({ "id": "u1" })).unwrap_err()),
        "mail.not_cut"
    );
    assert_eq!(
        err_id(&forward(&h, &json!({ "id": "u1", "to": ["eve@example.com"] })).unwrap_err()),
        "mail.not_cut"
    );
    assert_eq!(crate::status("mail.not_cut"), 409);
    // the errors of the cutting drone's reports: conflicts, a caller that is not the drone, and
    // reports the module cannot take
    for id in [
        "mail.cut_failed",
        "mail.cut_out_of_order",
        "mail.cut_stale_round",
    ] {
        assert_eq!(crate::status(id), 409, "{id}");
    }
    assert_eq!(crate::status("mail.not_cutter"), 404);
    for id in [
        "mail.cut_incomplete",
        "mail.cut_too_large",
        "mail.part_mismatch",
    ] {
        assert_eq!(crate::status(id), 422, "{id}");
    }
    assert!(h.orders.borrow().is_empty());
    // also for a caller who may not read the record: the carrier reads it
    let mut h = h;
    h.hidden_parts = vec![CUT_RECORD];
    assert!(crate::import::part(&h.get("u1").unwrap(), CUT_RECORD).is_none());
    assert_eq!(
        err_id(&reply(&h, &json!({ "id": "u1" })).unwrap_err()),
        "mail.not_cut"
    );
    assert_eq!(
        err_id(
            &crate::forward::forward(&h, &json!({ "id": "u1", "to": ["a@example.org"] }))
                .unwrap_err()
        ),
        "mail.not_cut"
    );
}

const CUT_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PART_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// A host with an uncut mail `u1` of mailbox `mb1` carrying `mail:CutRecord`; the caller is the
/// cutting drone (it may write the record).
fn cut_host(extra: Value) -> Fake {
    let mut h = Fake::with_uploads(&[("t-txt", b"long text" as &[u8])]);
    h.may = true;
    let mut a = json!({ "receivedAt": "2026-12-09T10:00:00Z", "folder": "INBOX" });
    let mut c = json!({ "cutRound": 1 });
    for (k, v) in extra.as_object().unwrap() {
        if k.starts_with("cut") {
            c[k] = v.clone();
        } else {
            a[k] = v.clone();
        }
    }
    add_view(
        &h,
        "u1",
        json!({ "id": "u1", "_version": 7, "rooms": ["r1"],
            "content": { "sha256": CUT_SHA, "size": 20000000, "mediaType": "message/rfc822", "filename": "big.eml" },
            "parts": [ { "type": MAIL, "attributes": a }, { "type": DOCUMENT, "attributes": { "title": "big.eml" } },
                { "type": CUT_RECORD, "attributes": c } ],
            "references": { "mailbox": ["mb1"] } }),
    );
    h
}

fn cut_key(group: u64, round: u64) -> String {
    format!("cut:u1:{CUT_SHA}:{round}:{group}:1")
}

fn cut_report(group: u64, more: bool) -> Value {
    let mut r = json!({ "id": "u1", "sha256": CUT_SHA, "idempotencyKey": cut_key(group, 1), "group": group });
    if more {
        r["more"] = json!(true);
    }
    r
}

#[test]
fn cut_job_hands_out_the_original() {
    let h = cut_host(json!({}));
    let job = crate::cut::cut_job(&h, &json!({ "id": "u1" })).unwrap();
    assert_eq!(
        job,
        json!({ "worker": "mail-cut", "task": { "id": "u1", "groups": 0, "round": 1, "receivedAt": "2026-12-09T10:00:00Z" },
            "inputs": [ { "name": "eml", "object": "u1", "sha256": CUT_SHA } ] })
    );
    // not the drone of the room
    let mut h = cut_host(json!({}));
    h.may = false;
    assert_eq!(
        err_id(&crate::cut::cut_job(&h, &json!({ "id": "u1" })).unwrap_err()),
        "mail.not_cutter"
    );
    // failed for good
    let h = cut_host(json!({ "cutStatus": "failed" }));
    assert_eq!(
        err_id(&crate::cut::cut_job(&h, &json!({ "id": "u1" })).unwrap_err()),
        "mail.cut_failed"
    );
    // a cut mail: the record is detached
    let h = cut_host(json!({}));
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "u1")
        .unwrap()
        .1["parts"]
        .as_array_mut()
        .unwrap()
        .retain(|p| p["type"] != CUT_RECORD);
    assert_eq!(
        err_id(&crate::cut::cut_job(&h, &json!({ "id": "u1" })).unwrap_err()),
        "mail.not_waiting"
    );
}

#[test]
fn cut_mail_in_one_group_stores_header_texts_parts_and_freezes() {
    let h = cut_host(json!({}));
    let mut r = cut_report(1, false);
    r["totals"] = json!({ "parts": 1, "nested": 0, "groups": 1 });
    r["headers"] = json!({ "messageId": "<big@example.org>", "subject": "Big one", "from": "alice@example.org",
        "fromName": "Alice", "to": ["bob@example.org"], "sentAt": "2026-12-08T09:00:00Z" });
    r["texts"] = json!({ "txt": "Hello", "html": { "ticket": "t-txt" } });
    r["parts"] = json!([{ "path": "2", "ticket": "tk-p", "filename": "plan.pdf", "mediaType": "application/pdf", "size": 30000000, "sha256": PART_SHA }]);
    let out = crate::cut::cut_mail(&h, &r).unwrap();
    assert_eq!(out["done"], true, "{out}");
    assert_eq!(out["frozen"], false);
    assert!(out["contentHash"].as_str().unwrap().starts_with("mailv2:"));
    let orders = h.system_orders.borrow();
    // the group's order expects the mail unchanged since it was read
    assert_eq!(orders[0]["expectVersions"]["u1"], 7);
    let ops = sys_ops(&h);
    let first = &ops[0];
    assert_eq!(first["types"][MAIL]["subject"], "Big one");
    assert_eq!(first["types"][CUT_RECORD]["cutGroups"], 1);
    assert_eq!(first["types"][CUT_RECORD]["cutKey"], cut_key(1, 1));
    assert!(
        first["types"][MAIL].get("receivedAt").is_none(),
        "the import's receivedAt stays"
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "text" && o["textType"] == TEXT_TXT && o["content"] == "Hello")
    );
    assert!(
        ops.iter().any(|o| o["op"] == "text"
            && o["textType"] == TEXT_HTML
            && o["content"] == "long text")
    );
    assert!(ops.iter().any(|o| o["op"] == "create"
        && o["types"][ATTACHMENT]["contentHash"] == format!("sha256:{PART_SHA}")));
    assert!(
        ops.iter()
            .any(|o| o["op"] == "link" && o["reference"] == LINK_ATTACHMENT && o["to"] == "u1")
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "content" && o["upload"] == "tk-p")
    );
    // the end: key, waiting ended, out of the work room, archive task, frozen
    let end = ops
        .iter()
        .rfind(|o| o["op"] == "update" && o["id"] == "u1")
        .unwrap();
    assert!(
        end["types"][MAIL]["contentHash"]
            .as_str()
            .unwrap()
            .starts_with("mailv2:")
    );
    // the work is done: the record is detached, the mail gets its archive order and stays open
    // (the schedule freezes it)
    assert!(
        ops.iter()
            .any(|o| o["op"] == "detach" && o["id"] == "u1" && o["type"] == CUT_RECORD)
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "attach" && o["id"] == "u1" && o["type"] == "mail:ArchiveOrder")
    );
    assert!(!ops.iter().any(|o| o["op"] == "freeze"));
    assert!(!ops.iter().any(|o| o["types"].get(ARCHIVE_TASK).is_some()));
}

#[test]
fn cut_mail_checks_order_round_content_and_totals() {
    let h = cut_host(json!({}));
    let mut r = cut_report(2, false);
    assert_eq!(
        err_id(&crate::cut::cut_mail(&h, &r).unwrap_err()),
        "mail.cut_out_of_order"
    );
    r = cut_report(1, false);
    r["idempotencyKey"] = json!(format!("cut:u1:{CUT_SHA}:2:1:1"));
    assert_eq!(
        err_id(&crate::cut::cut_mail(&h, &r).unwrap_err()),
        "mail.cut_stale_round"
    );
    r = cut_report(1, false);
    r["sha256"] = json!(PART_SHA);
    assert_eq!(
        err_id(&crate::cut::cut_mail(&h, &r).unwrap_err()),
        "mail.content_changed"
    );
    // group 1 without totals or headers
    r = cut_report(1, false);
    assert_eq!(
        err_id(&crate::cut::cut_mail(&h, &r).unwrap_err()),
        "mail.bad_params"
    );
    // the last group does not match the totals
    r = cut_report(1, false);
    r["totals"] = json!({ "parts": 2, "nested": 0, "groups": 1 });
    r["headers"] = json!({ "subject": "x" });
    assert_eq!(
        err_id(&crate::cut::cut_mail(&h, &r).unwrap_err()),
        "mail.cut_incomplete"
    );
    assert!(h.system_orders.borrow().is_empty());
    // the same report again: nothing more
    let h = cut_host(json!({ "cutKey": cut_key(1, 1), "cutGroups": 1 }));
    let out = crate::cut::cut_mail(&h, &cut_report(1, true)).unwrap();
    assert_eq!(out["repeated"], true);
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn cut_mail_in_groups_keeps_totals_and_paths() {
    let h = cut_host(json!({}));
    let mut r = cut_report(1, true);
    r["totals"] = json!({ "parts": 1, "nested": 1, "groups": 2 });
    r["headers"] = json!({ "subject": "Fwd" });
    r["nested"] = json!([{ "path": "2", "ticket": "tk-n", "filename": "inner.eml", "size": 10, "sha256": PART_SHA, "headers": { "subject": "Inner" } }]);
    let out = crate::cut::cut_mail(&h, &r).unwrap();
    assert_eq!(out["done"], false, "{out}");
    let ops = sys_ops(&h);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "link" && o["reference"] == LINK_CARRIER && o["to"] == "u1")
    );
    let totals = ops
        .iter()
        .rev()
        .find_map(|o| o["types"][CUT_RECORD]["cutTotals"].as_str())
        .unwrap();
    let t: Value = serde_json::from_str(totals).unwrap();
    assert_eq!(t["paths"]["2"], "id-n0");
    assert_eq!(t["seenNested"], 1);
    assert!(!ops.iter().any(|o| o["op"] == "freeze"));
}

#[test]
fn fail_cut_restarts_and_leaves_failed_attempts_to_the_kernel() {
    // failed attempts are the kernel's to count
    for status in ["retry", "failed"] {
        let h = cut_host(json!({}));
        let e = crate::cut::fail_cut(&h, &json!({ "id": "u1", "status": status })).unwrap_err();
        assert_eq!(err_id(&e), "mail.report_to_kernel", "{status}");
        assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 409);
        assert!(h.system_orders.borrow().is_empty());
    }
    // restart: a new round
    let h = cut_host(json!({ "cutGroups": 2, "cutKey": "k" }));
    crate::cut::fail_cut(
        &h,
        &json!({ "id": "u1", "status": "restart", "errorId": "cut.parser_changed" }),
    )
    .unwrap();
    let a = &sys_ops(&h)[0]["types"][CUT_RECORD];
    assert_eq!(a["cutRound"], 2);
    assert_eq!(a["cutRestarts"], 1);
    assert!(a.get("cutTries").is_none());
    // no part was stored yet: the groups start again from 1 all the same
    assert_eq!(a["cutGroups"], Value::Null);
    assert_eq!(a["cutKey"], Value::Null);
    assert!(a.as_object().unwrap().contains_key("cutTotals"));
    // the fourth restart is refused: a failed attempt for the kernel
    let h = cut_host(json!({ "cutRestarts": 3 }));
    assert_eq!(
        err_id(&crate::cut::fail_cut(&h, &json!({ "id": "u1", "status": "restart" })).unwrap_err()),
        "mail.too_many_restarts"
    );
}

#[test]
fn retry_cut_opens_a_failed_mail() {
    let h = cut_host(json!({ "cutStatus": "failed", "cutTries": 3 }));
    let out = crate::cut::retry_cut(&h, &json!({ "id": "u1" })).unwrap();
    assert_eq!(out["round"], 2);
    let a = &sys_ops(&h)[0]["types"][CUT_RECORD];
    assert_eq!(a["cutStatus"], Value::Null);
    assert_eq!(a["cutGroups"], Value::Null);
    assert!(a.as_object().unwrap().contains_key("cutKey"));
    let h = cut_host(json!({}));
    assert_eq!(
        err_id(&crate::cut::retry_cut(&h, &json!({ "id": "u1" })).unwrap_err()),
        "mail.not_failed"
    );
}

#[test]
fn retry_cut_checks_the_right_before_it_tells_the_state() {
    // a mailbox administrator reads no mails: the mail is read as the carrier
    let mut h = cut_host(json!({ "cutStatus": "failed", "cutTries": 3 }));
    h.hidden = vec!["u1".into()];
    h.may = false;
    h.grants
        .push(("mb1".into(), "write@mail:Mailbox".into(), true));
    let out = crate::cut::retry_cut(&h, &json!({ "id": "u1" })).unwrap();
    assert_eq!(out["round"], 2);
    assert_eq!(
        sys_ops(&h)[0]["types"][CUT_RECORD]["cutStatus"],
        Value::Null
    );
    // without write on the mailbox: the rights error, whatever state the cut is in
    for extra in [json!({ "cutStatus": "failed" }), json!({})] {
        let mut h = cut_host(extra);
        h.hidden = vec!["u1".into()];
        h.may = false;
        h.grants
            .push(("mb1".into(), "write@mail:Mailbox".into(), false));
        assert_eq!(
            err_id(&crate::cut::retry_cut(&h, &json!({ "id": "u1" })).unwrap_err()),
            "mail.not_mailbox_admin"
        );
        assert!(sys_ops(&h).is_empty());
    }
    // a mail neither the carrier nor the caller finds
    let mut h = cut_host(json!({ "cutStatus": "failed" }));
    h.hidden = vec!["u1".into()];
    h.system_hidden = vec!["u1".into()];
    assert_eq!(
        err_id(&crate::cut::retry_cut(&h, &json!({ "id": "u1" })).unwrap_err()),
        "mail.not_mailbox_admin"
    );
}

#[test]
fn stock_operations_stop_within_their_time_budget() {
    // the clock moves 3 s per reading: prepareStock stops early and goes on after the last
    // mailbox it handled
    let mut h = rooms_host();
    h.tick_ms = 3000;
    h.found.borrow_mut().push((
        "@reachedOverImap".into(),
        json!({ "items": [{ "id": "mbA" }, { "id": "mbP" }, { "id": "mbA" }], "next": null }),
    ));
    let out = prepare_stock(&h, &json!({ "after": "mailboxes:" })).unwrap();
    assert_eq!(out["phase"], "mailboxes");
    assert!(
        out["next"].as_str().unwrap().starts_with("mailboxes:mb"),
        "{out}"
    );
}

#[test]
fn freeze_stock_leaves_an_uncut_mail_to_the_drone() {
    let mut h = cut_host(json!({}));
    h.mailboxes = vec![json!({ "id": "mb1" })];
    h.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!({ "items": [{ "id": "u1" }], "next": null }),
    ));
    let out = crate::freeze::freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["skippedFor"]["waiting"], 1, "{out}");
    assert_eq!(out["frozen"], 0);
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn the_local_folder_filter_names_every_folder_the_module_renames() {
    let catalog = include_str!("../../../i3cm/module.ts");
    let filter = catalog
        .lines()
        .find(|l| l.trim_start().starts_with("localFolder:"))
        .unwrap();
    for (l, _) in crate::freeze::LOCAL_FOLDERS {
        // the folder word after a prefix is capitalized as a whole name would be
        let (cap, upper) = match l.split_once(['.', '/']) {
            Some((p, w)) => {
                let sep = &l[p.len()..p.len() + 1];
                (
                    format!("INBOX{sep}{}{}", w[..1].to_uppercase(), &w[1..]),
                    format!("INBOX{sep}{}", w.to_uppercase()),
                )
            }
            None => (
                format!("{}{}", l[..1].to_uppercase(), &l[1..]),
                l.to_uppercase(),
            ),
        };
        let inbox = cap.replacen("INBOX", "Inbox", 1);
        for v in [l.to_string(), cap, upper, inbox] {
            assert!(filter.contains(&format!("'{v}'")), "{v}");
        }
    }
    // and every spelling the filter names is one the module renames
    let values = filter.split("in (").nth(1).unwrap();
    for v in values.split('\'').skip(1).step_by(2) {
        assert!(crate::freeze::known_folder(v).is_some(), "{v}");
    }
}

#[test]
fn prepare_stock_rooms_passes_over_mails_already_in_place() {
    let mut h = rooms_host();
    add_view(
        &h,
        "mbR",
        json!({ "id": "mbR", "rooms": ["rR"], "parts": [ { "type": MAILBOX, "attributes": { "name": "R", "server": "s", "account": "r" } } ], "references": { "room": ["rR"] } }),
    );
    h.mailboxes = vec![json!({ "id": "mbR" })];
    let item = |id: &str, rooms: Value| json!({ "id": id, "rooms": rooms, "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "mailbox": ["mbR"] } });
    h.found.borrow_mut().push((
        "@inMailbox".into(),
        json!([item("in1", json!(["rR"])), item("in2", json!(["rR"]))]),
    ));
    let out = prepare_stock(&h, &json!({ "after": "rooms:" })).unwrap();
    assert_eq!(out["done"], 0, "{out}");
    assert_eq!(out["skipped"], 0);
    assert_eq!(out["passed"], 2);
    assert!(h.system_orders.borrow().is_empty());
    // the query asked for the references
    assert!(
        h.queries
            .borrow()
            .iter()
            .any(|(_, f)| f["references"] == true)
    );
}

#[test]
fn passing_over_does_not_count_against_the_budget() {
    // the clock moves 3 s per reading: the budget of phase rooms (2 s) is spent before the loop,
    // yet every mail already in place is passed over in the same call
    let mut h = rooms_host();
    h.tick_ms = 3000;
    add_view(
        &h,
        "mbR",
        json!({ "id": "mbR", "rooms": ["rR"], "parts": [ { "type": MAILBOX, "attributes": { "name": "R", "server": "s", "account": "r" } } ], "references": { "room": ["rR"] } }),
    );
    let item = |id: &str| json!({ "id": id, "rooms": ["rR"], "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "mailbox": ["mbR"] } });
    h.found.borrow_mut().push((
        "@inMailbox".into(),
        json!([item("p1"), item("p2"), item("p3"), item("p4")]),
    ));
    let out = prepare_stock(&h, &json!({ "after": "rooms:" })).unwrap();
    assert_eq!(out["passed"], 4, "{out}");
    assert_eq!(out["next"], "smtp:");
}

#[test]
fn freeze_stock_counts_from_the_page_alone() {
    let mut h = rooms_host();
    // the caller manages a mailbox
    h.mailboxes = vec![json!({ "id": "mbA" })];
    h.grants
        .push(("s7".into(), "write@mail:Mail".into(), false));
    // the mailbox decides, as in a run
    h.grants
        .push(("mbX".into(), "write@mail:Mailbox".into(), false));
    let mut s7 = stock_mail("s7", json!({}), json!({ "mailbox": ["mbX"] }));
    s7["rooms"] = json!(["rX"]);
    let mut s9 = stock_mail("s9", json!({}), json!({}));
    s9["rooms"] = json!(["rQ"]);
    let page = json!([
        stock_mail("s1", json!({}), json!({})),
        stock_mail("s2", json!({ "folder": "Entwürfe" }), json!({})),
        stock_mail("s4", json!({ "sendStatus": "sent" }), json!({})),
        stock_mail("s5", json!({ "sendStatus": "queued" }), json!({})),
        s7,
        s9,
    ]);
    // the caller reads each mail of the page (once per set of rooms)
    for m in page.as_array().unwrap() {
        add_view(&h, m["id"].as_str().unwrap(), m.clone());
    }
    h.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!({ "items": page, "next": "s9" }),
    ));
    // the cursor names a mail the caller reads
    add_view(&h, "s0", stock_mail("s0", json!({}), json!({})));
    let out = freeze_stock(&h, &json!({ "count": true, "after": "s0" })).unwrap();
    // a localized drafts folder freezes like any other
    assert_eq!(out["frozen"], 4, "{out}");
    assert_eq!(out["open"], 0);
    assert_eq!(out["skipped"], 1);
    assert_eq!(
        out["skippedFor"],
        json!({ "notWritable": 1, "cannotFreeze": 0 })
    );
    assert_eq!(
        out["byRoom"],
        json!({ "rA": { "frozen": 3, "open": 0, "skipped": 0 }, "rX": { "frozen": 0, "open": 0, "skipped": 1 }, "rQ": { "frozen": 1, "open": 0, "skipped": 0 } })
    );
    assert_eq!(out["next"], "s9");
    assert_eq!(
        (out["dryRun"].clone(), out["count"].clone()),
        (json!(true), json!(true))
    );
    assert!(h.system_orders.borrow().is_empty());
    // one page of 200 (the default) from `after`; no mailbox is read as the carrier (with its
    // references a mailbox brings all its mails)
    let qs = h.queries.borrow();
    let q = &qs.iter().rfind(|(t, _)| t == "system:mail:Mail").unwrap().1;
    assert_eq!(
        (q["limit"].clone(), q["after"].clone()),
        (json!(200), json!("s0"))
    );
    assert!(!qs.iter().any(|(t, _)| t == "system:mail:Mailbox"));
    // the mails come with their references (the mailbox decides); no mailbox is queried
    assert_eq!(q["references"], true);
    drop(qs);
    // the carrier may not freeze there: skipped for that
    h.system_may = false;
    let out = freeze_stock(&h, &json!({ "count": true })).unwrap();
    assert_eq!(out["skippedFor"]["cannotFreeze"], 4, "{out}");
    // count writes nothing: not with dryRun false; a count must be true or false
    for p in [
        json!({ "count": true, "dryRun": false }),
        json!({ "count": 1 }),
    ] {
        assert_eq!(
            err_id(&freeze_stock(&h, &p).unwrap_err()),
            "mail.bad_params"
        );
    }
}

#[test]
fn freeze_stock_counts_up_to_500_and_reads_what_the_page_lacks() {
    let mut h = rooms_host();
    h.mailboxes = vec![json!({ "id": "mbA" })];
    // an item without its parts is read; a mail in a work room only is skipped
    add_view(
        &h,
        "s1",
        stock_mail("s1", json!({ "folder": "Trash" }), json!({})),
    );
    let mut s2 = stock_mail("s2", json!({}), json!({}));
    s2["rooms"] = json!([ROOM_SMTP]);
    h.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!({ "items": [{ "id": "s1" }, s2], "next": null }),
    ));
    let out = freeze_stock(&h, &json!({ "count": true, "limit": 300 })).unwrap();
    // a mail in Trash freezes like any other
    assert_eq!(out["open"], 0, "{out}");
    assert_eq!(out["skippedFor"]["notWritable"], 1);
    assert_eq!(out["frozen"], 1);
    let qs = h.queries.borrow();
    let q = &qs.iter().rfind(|(t, _)| t == "system:mail:Mail").unwrap().1;
    assert_eq!(q["limit"], 300);
    drop(qs);
    freeze_stock(&h, &json!({ "count": true, "limit": 900 })).unwrap();
    let qs = h.queries.borrow();
    let q = &qs.iter().rfind(|(t, _)| t == "system:mail:Mail").unwrap().1;
    assert_eq!(q["limit"], 500);
}

/// The kernel hides the room of a mailbox from a caller without an assignment in it: `send` and
/// `import` read the room as the carrier, once the caller may read the mailbox.
struct RoomHidden(Fake);
impl Host for RoomHidden {
    fn get(&self, id: &str) -> Result<Value, String> {
        if id == "mb1" {
            let mut v = self.0.get(id)?;
            v.as_object_mut().unwrap().remove("room");
            v["rooms"] = json!([]);
            v["references"] = json!({});
            return Ok(v);
        }
        self.0.get(id)
    }
    fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
        self.0.query(t, f)
    }
    fn order(&self, o: &Value) -> Result<Value, String> {
        self.0.order(o)
    }
    fn order_as_system(&self, o: &Value) -> Result<Value, String> {
        self.0.order_as_system(o)
    }
    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        let mut v = self.0.get_as_system(id)?;
        if id == "mb1" {
            v["references"] = json!({ "room": ["rM"] });
        }
        Ok(v)
    }
    fn may(&self, i: &str, a: &str) -> Result<bool, String> {
        self.0.may(i, a)
    }
    fn rooms(&self) -> Result<Value, String> {
        self.0.rooms()
    }
    fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
        self.0.query_as_system(t, f)
    }
    fn uploads(&self) -> bool {
        self.0.uploads()
    }
    fn upload(&self, h: &str) -> Result<Vec<u8>, String> {
        self.0.upload(h)
    }
    fn put_upload(&self, d: &[u8], m: &str, f: &str) -> Result<String, String> {
        self.0.put_upload(d, m, f)
    }
    fn put_upload_as_system(&self, d: &[u8], m: &str, f: &str) -> Result<String, String> {
        self.0.put_upload_as_system(d, m, f)
    }
    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        self.0.content(id)
    }
    fn text(&self, id: &str, t: &str) -> Result<String, String> {
        self.0.text(id, t)
    }
    fn call_as_system(&self, op: &str, p: &Value) -> Result<Value, String> {
        self.0.call_as_system(op, p)
    }
    fn offers(&self, op: &str) -> bool {
        self.0.offers(op)
    }
    fn may_as_system(&self, i: &str, a: &str) -> Result<bool, String> {
        self.0.may_as_system(i, a)
    }
    fn me(&self) -> Result<String, String> {
        self.0.me()
    }
    fn is_system(&self) -> Result<bool, String> {
        self.0.is_system()
    }
    fn system_account(&self) -> Result<String, String> {
        self.0.system_account()
    }
    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        self.0.now()
    }
}

#[test]
fn the_room_of_a_mailbox_is_read_as_the_carrier() {
    let mut f = Fake::new();
    // the import asks at the room the carrier reads
    f.grants
        .push(("rM".into(), "create@mail:Mail".into(), true));
    f.grants
        .push(("rM".into(), "create@mail:MailAttachment".into(), true));
    let h = RoomHidden(f);
    let (_, room) = crate::send::mailbox(&h, "mb1").unwrap();
    assert_eq!(room, "rM");
    import(&h, &json!({ "mailbox": "mb1", "base64": b64(PLAIN) })).unwrap();
    let all = serde_json::to_string(&*h.0.orders.borrow()).unwrap()
        + &serde_json::to_string(&*h.0.system_orders.borrow()).unwrap();
    assert!(
        all.contains("\"rM\""),
        "the mail goes to the mailbox's room: {all}"
    );
    // a caller who cannot read the mailbox still learns nothing
    let mut f = Fake::new();
    f.hidden.push("mb1".into());
    assert_eq!(
        err_id(&crate::send::mailbox(&RoomHidden(f), "mb1").unwrap_err()),
        "mail.not_a_mailbox"
    );
}

#[test]
fn create_mailbox_takes_send_rate_and_window() {
    let host = admin(Fake::new());
    create_mailbox(&host, &json!({ "name": "Out", "server": "imap.example.org:993", "account": "acc", "parent": "room-mail", "sendRate": 120, "sendWindow": 50 })).unwrap();
    let ops = host.ops();
    let mb = create(&ops, "mb");
    assert_eq!(mb["types"][MAILBOX]["sendRate"], 120);
    assert_eq!(mb["types"][MAILBOX]["sendWindow"], 50);
    for (p, code) in [
        (json!({ "sendRate": 0 }), "mail.bad_send_rate"),
        (json!({ "sendRate": 601 }), "mail.bad_send_rate"),
        (json!({ "sendRate": "30" }), "mail.bad_send_rate"),
        (json!({ "sendWindow": 1001 }), "mail.bad_send_window"),
    ] {
        let mut params = json!({ "name": "Out", "server": "imap.example.org:993", "account": "acc", "parent": "room-mail" });
        params
            .as_object_mut()
            .unwrap()
            .extend(p.as_object().unwrap().clone());
        assert_eq!(
            err_id(&create_mailbox(&admin(Fake::new()), &params).unwrap_err()),
            code
        );
    }
}

#[test]
fn an_uncut_mail_into_a_room_waits_by_the_module() {
    // into a room the caller stores the mail; the wait and the work room are the carrier's
    // (checkMail refuses waitsFor from a caller)
    let host = Fake::with_uploads(&[]);
    let out = import(&host, &json!({ "room": "r1", "upload": "huge" })).unwrap();
    assert_eq!(out["cut"], "pending");
    let caller: Vec<Value> = host
        .orders
        .borrow()
        .iter()
        .flat_map(|o| {
            o.get("ops")
                .unwrap_or(o)
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    let create = caller.iter().find(|o| o["op"] == "create").unwrap();
    assert!(create["types"].get(CUT_RECORD).is_none(), "{create}");
    let ops = sys_ops(&host);
    assert!(ops.iter().any(|o| o["op"] == "attach"
        && o["id"] == "id-m"
        && o["type"] == CUT_RECORD
        && o["values"]["cutRound"] == 1));
    // a room where the carrier may not attach the record or freeze: aborted, as a small import is
    let mut host = Fake::with_uploads(&[]);
    host.system_may = false;
    assert_eq!(
        err_id(&import(&host, &json!({ "room": "r1", "upload": "huge" })).unwrap_err()),
        "mail.cannot_freeze"
    );
}

#[test]
fn the_cut_of_a_connection_mailbox_mail_creates_in_the_private_room() {
    // a mail of a connection's mailbox lies in mail-private: its parts are made there, as the
    // import makes them, not in the mailbox's room outside the module's rooms
    let h = cut_host(json!({}));
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "u1")
        .unwrap()
        .1["rooms"] = json!(["r1", ROOM_PRIVATE]);
    let mut r = cut_report(1, false);
    r["totals"] = json!({ "parts": 1, "nested": 0, "groups": 1 });
    r["headers"] = json!({ "subject": "Big one", "from": "alice@example.org", "sentAt": "2026-12-08T09:00:00Z" });
    r["parts"] = json!([{ "path": "2", "ticket": "tk-p", "filename": "plan.pdf", "mediaType": "application/pdf", "size": 30000000, "sha256": PART_SHA }]);
    crate::cut::cut_mail(&h, &r).unwrap();
    let ops = sys_ops(&h);
    let create = ops
        .iter()
        .find(|o| o["op"] == "create" && o["types"].get(ATTACHMENT).is_some())
        .unwrap();
    assert_eq!(create["room"], ROOM_PRIVATE, "{create}");
}

#[test]
fn group_one_clears_what_the_header_does_not_give() {
    // the importer's messageId (a search aid) and values of an earlier round do not enter the key
    let h = cut_host(json!({ "messageId": "<given@importer>", "cc": ["old@example.org"] }));
    let mut r = cut_report(1, true);
    r["totals"] = json!({ "parts": 0, "nested": 0, "groups": 2 });
    r["headers"] = json!({ "subject": "Big one", "from": "alice@example.org", "sentAt": "2026-12-08T09:00:00Z" });
    crate::cut::cut_mail(&h, &r).unwrap();
    let a = &sys_ops(&h)[0]["types"][MAIL];
    assert_eq!(a["subject"], "Big one");
    assert_eq!(a["messageId"], Value::Null, "{a}");
    assert_eq!(a["cc"], Value::Null);
}

#[test]
fn what_the_importer_cannot_fix_is_taken_not_refused() {
    // no Received and no Date: taken with the time of the import, with a warning
    let host = Fake::new();
    let out = import_eml(&host, "Subject: x\r\n\r\nno date\r\n").unwrap();
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["error_id"] == "mail.no_date"),
        "{out}"
    );
    // more MIME parts than the module reads, given inline: stored uncut from an upload of its own
    let mut eml = String::from(
        "Subject: many\r\nDate: Tue, 8 Dec 2026 09:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n",
    );
    for i in 0..450 {
        eml.push_str(&format!(
            "--b\r\nContent-Type: text/plain\r\n\r\npart {i}\r\n"
        ));
    }
    eml.push_str("--b--\r\n");
    let host = Fake::with_uploads(&[]);
    let out = import_eml(&host, &eml).unwrap();
    assert_eq!(out["cut"], "pending", "{out}");
    assert!(
        sys_ops(&host)
            .iter()
            .any(|o| o["op"] == "content" && o["upload"] == "sys-1")
    );
}

#[test]
fn a_mail_being_cut_is_written_only_by_the_module() {
    // its record makes it protected: a caller changes, deletes or overwrites nothing of it
    let h = cut_host(json!({}));
    for p in [
        json!({ "phase": "before", "on": "update", "id": "u1", "op": { "op": "update", "types": { MAIL: { "subject": "x" } } } }),
        json!({ "phase": "before", "on": "delete", "id": "u1" }),
        json!({ "phase": "before", "on": "content", "id": "u1" }),
    ] {
        assert_eq!(
            err_id(&check_mail(&h, &p).unwrap_err()),
            "mail.module_only",
            "{p}"
        );
    }
    // the record itself only through the module: attach (create), update, detach (delete)
    for on in ["create", "update", "delete"] {
        assert_eq!(
            err_id(
                &crate::archive::check_module_only(
                    &h,
                    &json!({ "phase": "before", "on": on, "type": CUT_RECORD, "id": "u1" })
                )
                .unwrap_err()
            ),
            "mail.module_only",
            "{on}"
        );
    }
}

/// A person with the profile `mailboxUser` (the marker right at the module room `mail`).
fn own_mailbox_host() -> Fake {
    let mut h = Fake::with_uploads(&[]);
    h.room_grants
        .push(("room-mail".into(), "create@mail:OwnMailbox".into()));
    h
}

#[test]
fn create_own_mailbox_makes_mailbox_room_and_two_assignments() {
    let h = own_mailbox_host();
    let out = create_own_mailbox(
        &h,
        &json!({ "account": " Jane@Example.org ", "description": "From the laptop" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "mailbox": "id-mb", "room": "id-room-id-mb", "created": true, "assigned": ["mail:reader", "mail:importer"] })
    );
    assert!(
        h.orders.borrow().is_empty(),
        "nothing in the caller's identity"
    );
    let sys = h.system_orders.borrow();
    assert_eq!(sys.len(), 2, "the mailbox, then its room");
    assert_eq!(sys[0][0]["room"], ROOM_PRIVATE);
    assert_eq!(
        sys[0][0]["types"][MAILBOX],
        json!({ "name": "jane@example.org", "server": "client", "account": "jane@example.org", "access": "client", "description": "From the laptop" })
    );
    assert_eq!(
        sys[0][1],
        json!({ "op": "link", "reference": LINK_READERS, "from": "mb", "to": "acct-person" })
    );
    // the room below mail-private, and the mailbox moved into it: it lies there only
    assert_eq!(
        sys[1][0]["room"], ROOM_PRIVATE,
        "the room below mail-private"
    );
    assert_eq!(
        sys[1][1],
        json!({ "op": "link", "reference": LINK_PARENT, "from": "room-id-mb", "to": ROOM_PRIVATE })
    );
    assert_eq!(
        sys[1][2],
        json!({ "op": "move", "id": "id-mb", "room": "room-id-mb", "from": ROOM_PRIVATE })
    );
    let own = h.owner_orders.borrow();
    assert_eq!(own.len(), 2, "each assignment in an order of its own");
    // each with a local name of its own: the kernel keeps them for the whole open order
    for (i, (o, profile)) in own.iter().zip(["mail:reader", "mail:importer"]).enumerate() {
        let a = format!("assignment{i}");
        assert_eq!(
            o,
            &json!([
                { "op": "create", "ref": a, "room": "id-room-id-mb", "types": { "base:Assignment": { "profile": profile } } },
                { "op": "link", "reference": "base:Assignment.holder", "from": a, "to": "acct-person" },
            ])
        );
    }
}

#[test]
fn create_own_mailbox_only_for_a_mailbox_user_and_an_address() {
    let mut h = Fake::with_uploads(&[]);
    let e = create_own_mailbox(&h, &json!({ "account": "jane@example.org" })).unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    h.room_grants
        .push(("room-mail".into(), "create@mail:OwnMailbox".into()));
    for bad in [json!({}), json!({ "account": "jane" })] {
        let e = create_own_mailbox(&h, &bad).unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_params", "{bad}");
    }
    assert!(h.system_orders.borrow().is_empty());
    assert!(h.owner_orders.borrow().is_empty());
}

#[test]
fn create_own_mailbox_again_gives_the_callers_mailbox_and_what_is_missing() {
    let mut h = own_mailbox_host();
    // someone else's own mailbox of the same address comes first and is not taken
    h.mailboxes = vec![
        json!({ "id": "other1", "server": "client", "account": "jane@example.org" }),
        json!({ "id": "own1", "server": "client", "account": "jane@example.org" }),
    ];
    h.views.borrow_mut().push((
        "other1".into(),
        json!({ "id": "other1", "room": "r-other", "references": { "readers": ["acct-other"], "room": ["r-other"] }, "parts": [ { "type": MAILBOX, "attributes": { "name": "Jane" } } ] }),
    ));
    h.views.borrow_mut().push((
        "own1".into(),
        json!({ "id": "own1", "room": "r-own", "references": { "readers": ["acct-person"], "room": ["r-own"] }, "parts": [ { "type": MAILBOX, "attributes": { "name": "Jane" } } ] }),
    ));
    // the reader assignment was made, the importer one failed
    h.grants.push(("own1".into(), "read".into(), true));
    h.grants
        .push(("r-own".into(), "create@mail:Mail".into(), false));
    let out = create_own_mailbox(&h, &json!({ "account": "jane@example.org" })).unwrap();
    assert_eq!(
        out,
        json!({ "mailbox": "own1", "room": "r-own", "created": false, "assigned": ["mail:importer"] })
    );
    assert!(h.system_orders.borrow().is_empty());
    let own = h.owner_orders.borrow();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0][0]["room"], "r-own");
    assert_eq!(
        own[0][0]["types"]["base:Assignment"]["profile"],
        "mail:importer"
    );
}

#[test]
fn create_own_mailbox_gives_a_room_to_the_callers_mailbox_without_one() {
    let mut h = own_mailbox_host();
    h.mailboxes = vec![json!({ "id": "own1", "server": "client", "account": "jane@example.org" })];
    h.views.borrow_mut().push((
        "own1".into(),
        json!({ "id": "own1", "room": ROOM_PRIVATE, "references": { "readers": ["acct-person"] }, "parts": [ { "type": MAILBOX, "attributes": { "name": "Jane" } } ] }),
    ));
    let out = create_own_mailbox(&h, &json!({ "account": "jane@example.org" })).unwrap();
    assert_eq!(out["room"], "id-room-own1");
    assert_eq!(out["created"], false);
    let sys = h.system_orders.borrow();
    assert_eq!(sys.len(), 1, "only the room");
    assert_eq!(sys[0][0]["types"][ROOM]["name"], "Jane");
    assert_eq!(sys[0][0]["room"], ROOM_PRIVATE);
    assert_eq!(
        out["assigned"],
        json!(["mail:reader", "mail:importer"]),
        "the caller held nothing there"
    );
}

#[test]
fn send_rendered_checks_what_the_caller_expects_of_an_attachment() {
    let one = json!([rendered_item("bob@example.com")]);
    let mut h = rendering_host();
    h.may_read = Some(true);
    h.grants.push(("doc1".into(), "read".into(), true));
    add_view(
        &h,
        "doc1",
        json!({ "id": "doc1", "parts": [], "content": { "filename": "a.pdf", "mediaType": "application/pdf" } }),
    );
    h.contents.push(("doc1".into(), b"%PDF-1.4 hello".to_vec()));
    let sha = crate::hash::sha256_hex(b"%PDF-1.4 hello");
    // a different content or media type: nothing is written
    for (entry, what) in [
        (
            json!({ "document": "doc1", "sha256": "0".repeat(64) }),
            "sha256",
        ),
        (
            json!({ "document": "doc1", "mediaType": "text/plain" }),
            "mediaType",
        ),
    ] {
        let e = send_rendered(
            &h,
            &json!({ "mailbox": "mb1", "attachments": [entry], "items": one }),
        )
        .unwrap_err();
        assert_eq!(err_id(&e), "mail.attachment_changed", "{what}");
        let v: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(v["params"]["attachment"], "doc1");
        assert_eq!(v["params"]["found"]["sha256"], sha.as_str());
        assert_eq!(v["params"]["found"]["mediaType"], "application/pdf");
        assert_eq!(crate::status("mail.attachment_changed"), 409);
    }
    assert!(h.system_orders.borrow().is_empty());
    // malformed entries
    for entry in [
        json!({ "sha256": sha }),
        json!({ "document": "doc1", "sha256": "abc" }),
        json!({ "document": "doc1", "mediaType": 7 }),
        json!(7),
    ] {
        let e = send_rendered(
            &h,
            &json!({ "mailbox": "mb1", "attachments": [entry], "items": one }),
        )
        .unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_params", "{entry}");
    }
    // as expected (case of the digest and the media type does not matter), and a plain id
    let out = send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "attachments": [{ "document": "doc1", "sha256": sha.to_uppercase(), "mediaType": "Application/PDF" }], "items": one }),
    )
    .unwrap();
    assert!(out["results"][0]["id"].is_string(), "{out}");
}

#[test]
fn send_rendered_refuses_a_from_name_with_control_characters() {
    let one = json!([rendered_item("bob@example.com")]);
    let h = rendering_host();
    for name in [
        json!("Club\r\nBcc: x@example.org"),
        json!("Club\tA"),
        json!(5),
    ] {
        let e = send_rendered(
            &h,
            &json!({ "mailbox": "mb1", "fromName": name, "items": one }),
        )
        .unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_params", "{name}");
        assert!(e.contains("fromName"), "{e}");
    }
    assert!(h.system_orders.borrow().is_empty());
    let out = send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "fromName": "Club e.V.", "items": one }),
    )
    .unwrap();
    assert!(out["results"][0]["id"].is_string(), "{out}");
}

/// The rights of one profile of the catalog, as `(arts, types, room)` per right.
fn catalog_rights(profile: &str) -> Vec<(String, String, String)> {
    let src = include_str!("../../../i3cm/module.ts");
    let start = src.find("export const profiles").unwrap();
    let end = src[start..].find("export const carriers").unwrap() + start;
    let block = src[start..end]
        .split("{ name: \"")
        .skip(1)
        .find(|b| b.starts_with(&format!("{profile}\"")))
        .unwrap_or_else(|| panic!("no profile {profile}"));
    // a list ends at `]`, a room name at its closing quote
    let field = |line: &str, key: &str| {
        let s = line.find(key).unwrap() + key.len();
        let close = if key.ends_with('[') { ']' } else { '"' };
        let e = line[s..].find(close).unwrap() + s;
        line[s..e].to_string()
    };
    block
        .lines()
        .filter(|l| l.contains("sign: \"+\""))
        .map(|l| {
            (
                field(l, "art: ["),
                field(l, "types: ["),
                field(l, "room: \""),
            )
        })
        .collect()
}

/// Whether the profile holds `art` on `type_` at `room` in one of its rights.
fn holds(rights: &[(String, String, String)], art: &str, type_: &str, room: &str) -> bool {
    rights.iter().any(|(a, t, r)| {
        r == room
            && a.contains(&format!("\"{art}\""))
            && (t.contains(&format!("\"{type_}\"")) || t.contains("\"*\""))
    })
}

#[test]
fn the_carrier_reads_what_its_orders_link_and_check() {
    let keeper = catalog_rights("keeper");
    // the readers of a mailbox are accounts and groups: linking them is a lookup on them
    assert!(holds(&keeper, "read", "base:Carrier", "root"));
    // its view lists the module rooms, on which the room checks of `dms:adoptChannel` rely
    for room in ["mail", "mail-private"] {
        assert!(holds(&keeper, "read", "base:Room", room), "{room}");
    }
    // whoever calls createMailbox may create a mailbox with its channel part
    let admin = catalog_rights("mailboxAdmin");
    for t in ["mail:Mailbox", "dms:Channel"] {
        assert!(holds(&admin, "create", t, "mail"), "{t}");
    }
}

#[test]
fn own_mailboxes_below_the_private_room_are_reached_by_whom_they_should() {
    // (1) no clerk, reader or importer assigned at `mail` reaches a room below `mail-private`
    // (no_profile_of_a_person_names_the_private_room); the person gets reader and importer at the
    // own room from the carrier `owner`, which holds both profiles' rights there and grants nothing
    // elsewhere
    let owner = catalog_rights("ownerGrant");
    assert!(
        owner.iter().all(|(_, _, r)| r == "mail-private"),
        "{owner:?}"
    );
    assert!(holds(&owner, "grant", "base:Assignment", "mail-private"));
    for p in ["reader", "importer"] {
        for (arts, types, _) in catalog_rights(p) {
            for art in arts.split(", ").map(|a| a.trim_matches('"')) {
                for t in types.split(", ").map(|t| t.trim_matches('"')) {
                    assert!(
                        holds(&owner, art, t, "mail-private"),
                        "owner lacks {art} on {t} of {p}"
                    );
                }
            }
        }
    }
    // (2) the person imports with importer at the own room: the mailbox lies in that room only
    // (create_own_mailbox_makes_mailbox_room_and_two_assignments), and the module writes as keeper
    let keeper = catalog_rights("keeper");
    for t in ["mail:Mail", "mail:MailAttachment", "dms:Document"] {
        assert!(holds(&keeper, "create", t, "mail-private"), "{t}");
    }
    assert!(holds(&keeper, "place", "mail:Mailbox", "mail-private"));
    assert!(holds(&keeper, "remove", "mail:Mailbox", "mail-private"));
    // (3) drones and workers hold their rights at `mail-private` and reach the rooms below it
    let cutter = catalog_rights("cutter");
    assert!(holds(&cutter, "read", "mail:Mail", "mail-private"));
    assert!(holds(&cutter, "write", "mail:CutRecord", "mail-private"));
    assert!(holds(
        &catalog_rights("tnefReader"),
        "read",
        "mail:Mail",
        "mail-private"
    ));
    assert!(holds(
        &catalog_rights("archiver"),
        "read",
        "mail:Mail",
        "mail-private"
    ));
    assert!(holds(
        &catalog_rights("fetcher"),
        "create",
        "mail:Mail",
        "mail-private"
    ));
    // the right to call createOwnMailbox is the marker at `mail`, held by mailboxUser
    assert!(holds(
        &catalog_rights("mailboxUser"),
        "create",
        "mail:OwnMailbox",
        "mail"
    ));
}

#[test]
fn cut_mail_refuses_a_mime_path_twice() {
    let nested = |p: &str| json!({ "path": p, "ticket": "tk-n", "filename": "inner.eml", "size": 10, "sha256": PART_SHA });
    let part = |p: &str| json!({ "path": p, "ticket": "tk-p", "filename": "a.pdf", "size": 10, "sha256": PART_SHA });
    for (n, p, param) in [
        (json!([nested("2"), nested("2")]), json!([]), "nested.path"),
        (json!([]), json!([part("3"), part("3")]), "parts.path"),
        (json!([nested("2")]), json!([part("2")]), "parts.path"),
    ] {
        let h = cut_host(json!({}));
        let mut r = cut_report(1, false);
        r["totals"] = json!({ "parts": 2, "nested": 2, "groups": 1 });
        r["headers"] = json!({ "subject": "Fwd" });
        r["nested"] = n;
        r["parts"] = p;
        let e = crate::cut::cut_mail(&h, &r).unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_params", "{param}");
        assert!(e.contains(param), "{e}");
        assert!(h.system_orders.borrow().is_empty());
    }
    // a part's path that a nested mail of an earlier group holds
    let totals = json!({ "parts": 1, "nested": 1, "groups": 2, "seenParts": 0, "seenNested": 1, "paths": { "2": "n-old" } }).to_string();
    let h = cut_host(json!({ "cutGroups": 1, "cutTotals": totals, "cutKey": cut_key(1, 1) }));
    let mut r = cut_report(2, false);
    r["idempotencyKey"] = json!(cut_key(2, 1));
    r["parts"] = json!([part("2")]);
    let e = crate::cut::cut_mail(&h, &r).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    assert!(e.contains("parts.path"), "{e}");
}

#[test]
fn cut_mail_ends_texts_of_an_earlier_round_and_reads_texts_as_the_carrier() {
    // round 2: the first round wrote an HTML text this reading does not give
    let mut h = cut_host(json!({ "cutRound": 2 }));
    h.texts
        .push(("u1".into(), TEXT_HTML.into(), "<p>old</p>".into()));
    // the caller (the drone) reads no texts; the key comes from what the carrier reads
    h.texts_hidden = true;
    let mut r = cut_report(1, false);
    r["idempotencyKey"] = json!(cut_key(1, 2));
    r["totals"] = json!({ "parts": 0, "nested": 0, "groups": 1 });
    r["headers"] = json!({ "subject": "Plain" });
    r["texts"] = json!({ "txt": "Hello" });
    crate::cut::cut_mail(&h, &r).unwrap();
    let ops = sys_ops(&h);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "text" && o["textType"] == TEXT_HTML && o["content"].is_null()),
        "the old HTML text is ended"
    );
    assert!(
        !ops.iter()
            .any(|o| o["op"] == "text" && o["textType"] == TEXT_TXT && o["content"].is_null()),
        "a text given is not ended"
    );
}

#[test]
fn an_uncut_mail_is_refused_when_the_kernel_reports_no_sha256() {
    let host = Fake::with_uploads(&[]);
    add_view(
        &host,
        "id-m",
        json!({ "id": "id-m", "content": { "mediaType": "message/rfc822" }, "parts": [], "references": {} }),
    );
    let e = import(&host, &json!({ "mailbox": "mb1", "upload": "huge" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.kernel_too_old");
}

// ---------------------------------------------------------------- mailboxes as channels of dms

fn err_status(e: &str) -> u64 {
    serde_json::from_str::<Value>(e).unwrap()["status"]
        .as_u64()
        .unwrap()
}

/// Mailbox `mb1` of the fake carries `dms:Channel` in state `state` (none: no state given).
fn as_channel(h: &Fake, state: Option<&str>) {
    let mut views = h.views.borrow_mut();
    let v = &mut views.iter_mut().find(|(i, _)| i == "mb1").unwrap().1;
    let mut attrs = json!({ "name": "Accounting inbox", "kind": "mailbox", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": ["r1"] });
    if let Some(s) = state {
        attrs["state"] = json!(s);
    }
    v["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": crate::channel::CHANNEL, "attributes": attrs }));
    v["references"] = json!({ "channelRoom": ["r1"] });
}

fn adopt_calls(h: &Fake) -> Vec<Value> {
    h.calls
        .borrow()
        .iter()
        .filter(|(op, _)| op == crate::channel::ADOPT_CHANNEL)
        .map(|(_, p)| p.clone())
        .collect()
}

#[test]
fn create_mailbox_creates_the_channel_part_and_adopts_it_in_its_room() {
    let mut h = admin(Fake::new());
    h.offers = true;
    create_mailbox(
        &h,
        &json!({ "name": "Office", "server": "s", "account": "a", "parent": "p", "readers": ["g1"] }),
    )
    .unwrap();
    let ops = h.ops();
    assert_eq!(
        create(&ops, "mb")["types"][crate::channel::CHANNEL],
        json!({ "name": "Office", "kind": "mailbox", "state": "active" })
    );
    // the readers stay the mailbox's own: the channel part names none
    assert!(
        ops.iter()
            .filter(|o| o["op"] == "link")
            .all(|o| o["reference"] != "dms:Channel.channelReaders")
    );
    // after the room exists, in the same operation, as the carrier
    assert_eq!(
        adopt_calls(&h),
        vec![
            json!({ "id": "id-mb", "kind": "mailbox", "name": "Office", "room": "id-room-id-mb", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": ["id-room-id-mb"] })
        ]
    );
    assert!(h.caller_calls.borrow().is_empty());
    // a caller who may not create a mailbox in the parent room gets nothing made
    let d = Fake::new();
    let e = create_mailbox(
        &d,
        &json!({ "name": "n", "server": "s", "account": "a", "parent": "p" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    assert!(d.system_orders.borrow().is_empty() && d.orders.borrow().is_empty());
}

#[test]
fn an_own_mailbox_is_adopted_with_its_room() {
    let mut h = own_mailbox_host();
    h.offers = true;
    create_own_mailbox(&h, &json!({ "account": "jane@example.org" })).unwrap();
    assert_eq!(
        create(&sys_ops(&h), "mb")["types"][crate::channel::CHANNEL],
        json!({ "name": "jane@example.org", "kind": "mailbox", "state": "active" })
    );
    let calls = adopt_calls(&h);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["room"], "id-room-id-mb");
    assert_eq!(calls[0]["ingestRooms"], json!(["id-room-id-mb"]));
}

#[test]
fn a_connection_mailbox_is_adopted_with_its_room_and_mail_private() {
    let mut h = connection_mailbox_host();
    h.offers = true;
    create_connection_mailbox(&h, &json!({ "connection": "conn1" })).unwrap();
    assert_eq!(
        create(&sys_ops(&h), "mb")["types"][crate::channel::CHANNEL],
        json!({ "name": "pia@example.org", "kind": "mailbox", "state": "active" })
    );
    assert_eq!(
        adopt_calls(&h),
        vec![
            json!({ "id": "id-mb", "kind": "mailbox", "name": "pia@example.org", "room": "id-r", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": [ROOM_PRIVATE] })
        ]
    );
}

#[test]
fn link_mailbox_room_adopts_again_only_while_the_lists_do_not_fit() {
    let mut h = admin_host();
    h.offers = true;
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(
        adopt_calls(&h),
        vec![
            json!({ "id": "mb1", "kind": "mailbox", "name": "n", "room": "r1", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": ["r1"] })
        ]
    );
    // a repeat finds the channel with its lists: no second call
    link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(adopt_calls(&h).len(), 1);
    // lists that no longer fit the room are set again
    h.views.borrow_mut()[0].1["parts"][1]["attributes"]["ingestRooms"] = json!(["r-old"]);
    assert!(crate::channel::ensure(&h, "mb1", "r1").unwrap());
    assert_eq!(adopt_calls(&h).len(), 2);
}

#[test]
fn link_mailbox_room_reports_whether_dms_moved_the_channel_room() {
    let mut h = admin_host();
    h.offers = true;
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    h.answers
        .borrow_mut()
        .push(Ok(json!({ "id": "mb1", "rehomed": true })));
    let out = link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(out["rehomed"], true);
    // a repeat calls dms no more: nothing moved in this call
    let out = link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(out["rehomed"], false);
    assert_eq!(adopt_calls(&h).len(), 1);
    // an adoption that did not move the room
    h.views.borrow_mut()[0].1["parts"][1]["attributes"]["ingestRooms"] = json!(["r-old"]);
    h.answers
        .borrow_mut()
        .push(Ok(json!({ "id": "mb1", "rehomed": false })));
    let out = link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(out["rehomed"], false);
    assert_eq!(adopt_calls(&h).len(), 2);
}

#[test]
fn link_mailbox_room_goes_on_with_a_move_of_the_channel_and_aligns_its_documents() {
    let mut h = admin_host();
    h.offers = true;
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    // dms moves the channel's documents a page per call: `more` with `next`, documents to align
    let next1 = json!({ "id": "mb1", "kind": "mailbox", "name": "n", "room": "r1", "at": 100, "clean": false, "opaque": "x" });
    let next2 = json!({ "id": "mb1", "kind": "mailbox", "name": "n", "room": "r1", "at": 0, "clean": true });
    h.answers.borrow_mut().extend([
        Ok(json!({ "id": "mb1", "rehomed": true, "moved": 100, "skipped": [], "skippedCount": 2, "align": ["d1", "d2"], "more": true, "next": next1 })),
        Ok(json!({ "id": "mb1", "adopted": false, "moved": 5, "skippedCount": 0, "align": ["d2", "d3"], "more": true, "next": next2 })),
        Ok(json!({ "id": "mb1", "adopted": false, "moved": 0, "skippedCount": 0 })),
    ]);
    let out = link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(out["rehomed"], true);
    assert!(out.get("more").is_none(), "{out}");
    let calls = h.calls.borrow().clone();
    let adopts: Vec<&Value> = calls
        .iter()
        .filter(|(o, _)| o == crate::channel::ADOPT_CHANNEL)
        .map(|(_, p)| p)
        .collect();
    assert_eq!(adopts.len(), 3);
    // `next` passed unchanged
    assert_eq!(adopts[1], &next1);
    assert_eq!(adopts[2], &next2);
    let aligned: Vec<&Value> = calls
        .iter()
        .filter(|(o, _)| o == crate::work::ALIGN_ROOMS)
        .map(|(_, p)| p)
        .collect();
    assert_eq!(aligned, vec![&json!({ "ids": ["d1", "d2", "d3"] })]);
    // a move that needs more calls than one adoption makes: `more`, and the channel with former
    // rooms counts as not adopted, so the next call goes on
    let mut g = admin_host();
    g.offers = true;
    g.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    for _ in 0..crate::channel::MAX_ADOPT_CALLS {
        g.answers.borrow_mut().push(Ok(
            json!({ "id": "mb1", "moved": 100, "more": true, "next": { "id": "mb1", "at": 100 } }),
        ));
    }
    let out = link_mailbox_room(&g, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(out["more"], true, "{out}");
    assert_eq!(
        g.calls
            .borrow()
            .iter()
            .filter(|(o, _)| o == crate::channel::ADOPT_CHANNEL)
            .count(),
        crate::channel::MAX_ADOPT_CALLS
    );
    // the channel as dms leaves it: lists and room set; a move under way keeps `formerRooms`
    let mut v = g.get_as_system("mb1").unwrap();
    for p in v["parts"].as_array_mut().unwrap() {
        if p["type"] == crate::channel::CHANNEL {
            p["attributes"]["ingestRooms"] = json!(["r1"]);
            p["attributes"]["ingestTypes"] = json!([MAIL, ATTACHMENT]);
        }
    }
    assert!(crate::channel::adopted(&g, &v, "r1").unwrap());
    for p in v["parts"].as_array_mut().unwrap() {
        if p["type"] == crate::channel::CHANNEL {
            p["attributes"]["formerRooms"] = json!(["r-old"]);
        }
    }
    // the lists fit: everyday callers leave the move alone; only `ensure_moving` goes on with it
    assert!(crate::channel::adopted(&g, &v, "r1").unwrap());
    assert!(crate::channel::moving(&v));
}

/// A mailbox that is a channel, the caller blind to it, `dms:mayIngest` answering `ok`.
fn channel_host(ok: bool, readable: bool, state: Option<&str>) -> Fake {
    let mut h = Fake::new();
    h.offers = true;
    as_channel(&h, state);
    if !readable {
        h.hidden.push("mb1".into());
    }
    // the rights beside the mailbox do not count for a channel: mayIngest decides
    h.grants = vec![
        ("r1".into(), "create@mail:Mail".into(), !ok),
        ("r1".into(), "create@mail:MailAttachment".into(), !ok),
    ];
    h.caller_answers.borrow_mut().push(Ok(json!({ "ok": ok })));
    h
}

#[test]
fn a_blind_importer_delivers_into_a_channel_it_may_ingest() {
    let h = channel_host(true, false, Some("active"));
    let out = import_eml(&h, PLAIN).unwrap();
    assert!(out["mail"].is_string());
    // asked in the caller's identity, never as the carrier
    assert_eq!(
        *h.caller_calls.borrow(),
        vec![(
            crate::channel::MAY_INGEST.to_string(),
            json!({ "channel": "mb1" })
        )]
    );
    assert!(
        h.calls
            .borrow()
            .iter()
            .all(|(op, _)| op != crate::channel::MAY_INGEST)
    );
}

#[test]
fn a_refused_importer_learns_only_what_it_reads() {
    // blind: as for an unknown id
    let h = channel_host(false, false, Some("active"));
    let e = import_eml(&h, PLAIN).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_a_mailbox");
    assert_eq!(err_status(&e), 404);
    assert!(h.system_orders.borrow().is_empty() && h.orders.borrow().is_empty());
    // a reader of the mailbox learns that it may not import
    let h = channel_host(false, true, Some("active"));
    let e = import_eml(&h, PLAIN).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_importer");
    assert_eq!(err_status(&e), 404);
}

#[test]
fn import_refuses_a_paused_or_retired_channel_after_the_rights() {
    for (state, id, readable) in [
        ("paused", "dms.channel_paused", true),
        ("retired", "dms.channel_retired", true),
        ("paused", "dms.channel_paused", false),
        ("retired", "dms.channel_retired", false),
    ] {
        let h = channel_host(true, readable, Some(state));
        let e = import_eml(&h, PLAIN).unwrap_err();
        assert_eq!(err_id(&e), id);
        assert_eq!(err_status(&e), 409);
        assert!(h.system_orders.borrow().is_empty());
        // rights first: a refused caller never learns the state
        let h = channel_host(false, readable, Some(state));
        let e = import_eml(&h, PLAIN).unwrap_err();
        assert_eq!(
            err_id(&e),
            if readable {
                "mail.not_importer"
            } else {
                "mail.not_a_mailbox"
            }
        );
    }
    for state in [Some("active"), Some("failing"), None] {
        assert!(import_eml(&channel_host(true, true, state), PLAIN).is_ok());
    }
}

#[test]
fn a_mailbox_not_adopted_yet_asks_the_rights_at_its_room() {
    let mut h = Fake::new();
    h.offers = true;
    assert!(import_eml(&h, PLAIN).is_ok());
    assert!(
        h.caller_calls.borrow().is_empty(),
        "no mayIngest without a channel"
    );
    h.grants
        .push(("r1".into(), "create@mail:Mail".into(), false));
    assert_eq!(
        err_id(&import_eml(&h, PLAIN).unwrap_err()),
        "mail.not_importer"
    );
    // blind to a mailbox not adopted: as before, nothing is stored
    let mut b = Fake::new();
    b.hidden.push("mb1".into());
    assert_eq!(
        err_id(&import_eml(&b, PLAIN).unwrap_err()),
        "mail.not_a_mailbox"
    );
}

/// Conformance: the channel's list (`mayIngest`) and the import answer alike.
#[test]
fn import_and_may_ingest_agree() {
    for ok in [true, false] {
        for readable in [true, false] {
            let h = channel_host(ok, readable, Some("active"));
            assert_eq!(
                import_eml(&h, PLAIN).is_ok(),
                ok,
                "ok {ok}, readable {readable}"
            );
            assert_eq!(h.caller_calls.borrow().len(), 1);
            assert_eq!(h.caller_calls.borrow()[0].0, crate::channel::MAY_INGEST);
        }
    }
}

#[test]
fn a_retired_mailbox_sends_nothing_a_paused_one_does() {
    for (state, refused) in [("retired", true), ("paused", false), ("active", false)] {
        let h = sending_host();
        add_view(&h, "d1", draft_view("draft"));
        add_view(
            &h,
            "att1",
            json!({ "id": "att1", "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } } ], "content": { "filename": "offer.pdf", "mediaType": "application/pdf" } }),
        );
        as_channel(&h, Some(state));
        let r = send(&h, &json!({ "id": "d1" }));
        if refused {
            let e = r.unwrap_err();
            assert_eq!(err_id(&e), "mail.mailbox_retired");
            assert_eq!(err_status(&e), 409);
            assert!(h.system_orders.borrow().is_empty());
        } else {
            r.unwrap();
        }
        let h = rendering_host();
        as_channel(&h, Some(state));
        let r = send_rendered(
            &h,
            &json!({ "mailbox": "mb1", "items": [rendered_item("bob@example.com")] }),
        );
        assert_eq!(
            r.err().map(|e| err_id(&e)),
            refused.then(|| "mail.mailbox_retired".to_string())
        );
        let h = ordered_host();
        as_channel(&h, Some(state));
        let r = send_job(&h, &json!({ "id": "d1" }));
        assert_eq!(
            r.err().map(|e| err_id(&e)),
            refused.then(|| "mail.mailbox_retired".to_string())
        );
    }
}

#[test]
fn prepare_stock_makes_mailboxes_channels_and_skips_those_without_a_room() {
    let mut h = Fake::with_uploads(&[]);
    h.offers = true;
    h.may = true;
    add_view(
        &h,
        "mbA",
        json!({ "id": "mbA", "rooms": ["rA"], "parts": [ { "type": MAILBOX, "attributes": { "name": "A", "server": "s", "account": "a" } } ], "references": { "room": ["rA"] } }),
    );
    add_view(
        &h,
        "mbB",
        json!({ "id": "mbB", "rooms": ["room-mail"], "parts": [ { "type": MAILBOX, "attributes": { "name": "B", "server": "s", "account": "b" } } ] }),
    );
    add_room(&h, "rA");
    h.found.borrow_mut().push((
        "@withoutChannel".into(),
        json!({ "items": [ { "id": "mbA" }, { "id": "mbB" } ], "next": "mbB" }),
    ));
    let out = prepare_stock(&h, &json!({ "after": "channel:", "limit": 2 })).unwrap();
    assert_eq!(out["phase"], "channel");
    assert_eq!(out["done"], 1);
    assert_eq!(out["skipped"], 1);
    // more mailboxes on the next page
    assert_eq!(out["next"], "channel:mbB");
    assert_eq!(
        adopt_calls(&h),
        vec![
            json!({ "id": "mbA", "kind": "mailbox", "name": "A", "room": "rA", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": ["rA"] })
        ]
    );
    let q = h
        .queries
        .borrow()
        .iter()
        .find(|(t, f)| t == "system:mail:Mailbox" && f["where"] == "@withoutChannel")
        .cloned()
        .unwrap();
    assert_eq!(q.1["limit"], 2);
    // only mailboxes the caller may write
    let mut d = Fake::with_uploads(&[]);
    d.offers = true;
    add_view(&d, "mbA", h.views.borrow()[1].1.clone());
    d.found.borrow_mut().push((
        "@withoutChannel".into(),
        json!({ "items": [ { "id": "mbA" } ], "next": null }),
    ));
    let out = prepare_stock(&d, &json!({ "after": "channel:" })).unwrap();
    assert_eq!(out["skipped"], 1);
    assert_eq!(out["next"], "mailboxes:");
    assert!(adopt_calls(&d).is_empty());
    // a channel whose lists are set again is asked for first, too: one dms would refuse (no
    // longer in its room) is reported, not called
    let mut c = Fake::with_uploads(&[]);
    c.offers = true;
    c.may = true;
    add_view(
        &c,
        "mbC",
        json!({ "id": "mbC", "rooms": [ROOM_PRIVATE], "parts": [
            { "type": MAILBOX, "attributes": { "name": "C", "server": "s", "account": "c", "connection": "conn1" } },
            { "type": crate::channel::CHANNEL, "attributes": { "name": "C", "kind": "mailbox", "state": "active", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": ["rC", ROOM_PRIVATE] } } ],
            "references": { "room": ["rC"], "channelRoom": ["rC"] } }),
    );
    c.found.borrow_mut().push((
        "@withoutChannel".into(),
        json!({ "items": [ { "id": "mbC" } ], "next": null }),
    ));
    let out = prepare_stock(&c, &json!({ "after": "channel:" })).unwrap();
    assert_eq!(out["failed"], 1, "{out}");
    assert!(adopt_calls(&c).is_empty());
}

#[test]
fn setup_adopts_nothing_and_leaves_it_to_prepare_stock() {
    let mut h = Fake::with_uploads(&[]);
    h.offers = true;
    h.system = true;
    add_view(
        &h,
        "mbA",
        json!({ "id": "mbA", "rooms": ["rA"], "parts": [ { "type": MAILBOX, "attributes": { "name": "A", "server": "s", "account": "a" } } ], "references": { "room": ["rA"] } }),
    );
    add_room(&h, "rA");
    h.found.borrow_mut().push((
        "@channelToAdopt".into(),
        json!({ "items": [ { "id": "mbA" } ], "next": null }),
    ));
    // even a dms that would refuse cannot fail the hook: it is not called
    h.answers
        .borrow_mut()
        .push(Err(error("dms.bad_params", "x", json!({}))));
    let out = setup(&h, &json!({})).unwrap();
    assert!(adopt_calls(&h).is_empty());
    assert_only_the_cursor_key(&h);
    assert_eq!(out["pendingChannels"], true);
    assert_eq!(out["more"], false);
    assert!(out.get("state").is_none());
    h.found.borrow_mut()[0].1 = json!({ "items": [], "next": null });
    assert_eq!(setup(&h, &json!({})).unwrap()["pendingChannels"], false);
}

/// A room below the module room `mail`, as the carrier reads it.
fn add_room(h: &Fake, id: &str) {
    add_view(
        h,
        id,
        json!({ "id": id, "rooms": ["room-mail"], "parts": [ { "type": ROOM, "attributes": { "name": id } } ], "references": { "parent": ["room-mail"] } }),
    );
}

/// Mailboxes of an earlier version, each with its room: `mbA` does not lie in its room, `mbB`'s
/// room is another channel's, `mbC` is fine.
fn refused_stock(filter: &str) -> Fake {
    let mut h = Fake::with_uploads(&[]);
    h.offers = true;
    h.system = true;
    h.may = true;
    let mb = |id: &str, room: &str, lies: &str| json!({ "id": id, "rooms": [lies], "parts": [ { "type": MAILBOX, "attributes": { "name": id, "server": "s", "account": id } } ], "references": { "room": [room] } });
    add_view(&h, "mbA", mb("mbA", "rA", "room-mail"));
    add_view(&h, "mbB", mb("mbB", "rB", "rB"));
    add_view(&h, "mbC", mb("mbC", "rC", "rC"));
    add_room(&h, "rA");
    add_room(&h, "rC");
    add_view(
        &h,
        "rB",
        json!({ "id": "rB", "rooms": ["room-mail"], "parts": [ { "type": ROOM, "attributes": { "name": "rB" } } ], "references": { "parent": ["room-mail"], "channel": ["ch9"] } }),
    );
    add_view(
        &h,
        "ch9",
        json!({ "id": "ch9", "rooms": ["rB"], "parts": [ { "type": crate::channel::CHANNEL, "attributes": { "name": "scanner" } } ], "references": { "channelRoom": ["rB"] } }),
    );
    h.found.borrow_mut().push((
        filter.into(),
        json!({ "items": [ { "id": "mbA" }, { "id": "mbB" }, { "id": "mbC" } ], "next": "mbC" }),
    ));
    h
}

#[test]
fn prepare_stock_reports_mailboxes_dms_would_refuse_and_goes_on() {
    let h = refused_stock("@withoutChannel");
    let out = prepare_stock(&h, &json!({ "after": "channel:" })).unwrap();
    assert_eq!(out["done"], 1);
    assert_eq!(out["failed"], 2);
    assert_eq!(out["firstFailure"]["mailbox"], "mbA");
    assert_eq!(out["firstFailure"]["reason"], "not_in_room");
    assert_eq!(out["next"], "channel:mbC");
    assert_eq!(adopt_calls(&h).len(), 1);
    // the other phases answer no `failed`
    let h = Fake::with_uploads(&[]);
    let out = prepare_stock(&h, &json!({ "after": "mailboxes:" })).unwrap();
    assert!(out.get("failed").is_none());
}

// ---------------------------------------------------------------- re-check of stripped imports

#[test]
fn stripped_import_gives_the_mail_its_recheck_order() {
    let (full, stripped, pdf) = large_and_stripped();
    let host = Fake::with_uploads(&[
        ("orig", full.as_bytes()),
        ("strip", stripped.as_bytes()),
        ("big", &pdf),
    ]);
    let part = json!([{ "part": "2", "upload": "big", "size": pdf.len(), "sha256": crate::hash::sha256_hex(&pdf) }]);
    let out = import(
        &host,
        &json!({ "mailbox": "mb1", "upload": "orig", "stripped": "strip", "parts": part }),
    )
    .unwrap();
    // the mail is open and carries the order; it freezes after its re-check
    assert_eq!(out["recheck"], "id-m");
    assert_eq!(out["waiting"], "recheck");
    let ops = sys_ops(&host);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "attach" && o["id"] == "id-m" && o["type"] == "mail:RecheckOrder")
    );
    assert!(!ops.iter().any(|o| o["types"].get(RECHECK).is_some()));
    assert!(
        !ops.iter().any(|o| o["type"] == "mail:ArchiveOrder"),
        "after the re-check"
    );
    // a mail read from its complete original gets none
    let host = Fake::new();
    let out = import_eml(&host, PLAIN).unwrap();
    assert!(out.get("recheck").is_none());
    assert!(!json!(host.ops()).to_string().contains(RECHECK));
    assert!(
        !sys_ops(&host)
            .iter()
            .any(|o| o["type"] == "mail:RecheckOrder")
    );
}

#[test]
fn prepare_stock_gives_stripped_mails_their_recheck_in_pages() {
    let mut h = rooms_host();
    let frozen = |mut v: Value| {
        v["frozen"] = json!(true);
        v
    };
    add_view(&h, "s1", frozen(mail_in("s1", &["rA"], Some("mbA"), None)));
    // a connection's mail: made in mail-private, placed in the mailbox's room as well
    add_view(
        &h,
        "s2",
        frozen(mail_in("s2", &[ROOM_PRIVATE, "rP"], Some("mbP"), None)),
    );
    // an open mail gets the order instead
    add_view(&h, "s7", mail_in("s7", &["rA"], Some("mbA"), None));
    // has one already (seen only when read)
    let mut s3 = mail_in("s3", &["rA"], Some("mbA"), None);
    s3["references"]["recheck"] = json!(["rcOld"]);
    add_view(&h, "s3", s3);
    add_view(
        &h,
        "mbN",
        json!({ "id": "mbN", "rooms": ["rN"], "parts": [ { "type": MAILBOX, "attributes": {} } ], "references": { "room": ["rN"] } }),
    );
    add_view(&h, "s5", mail_in("s5", &["rN"], Some("mbN"), None));
    h.grants
        .push(("mbN".into(), "write@mail:Mailbox".into(), false));
    // a replacement made by a re-check needs none
    let mut s6 = mail_in("s6", &["rA"], Some("mbA"), None);
    s6["references"]["replaces"] = json!(["s1"]);
    add_view(&h, "s6", s6);
    h.found.borrow_mut().push((
        "@recheckStock".into(),
        json!({ "items": [{ "id": "s1" }, { "id": "s2" }, { "id": "s3" },
            { "id": "s4", "references": { "recheck": ["rc4"] } }, { "id": "s5" }, { "id": "s6" }, { "id": "s7" }], "next": "s7" }),
    ));
    let out = prepare_stock(&h, &json!({ "after": "recheck:", "limit": 7 })).unwrap();
    assert_eq!(
        out,
        json!({ "phase": "recheck", "done": 3, "skipped": 1, "passed": 3, "next": "recheck:s7" })
    );
    let q = h.queries.borrow().last().unwrap().1.clone();
    assert_eq!(q["where"], "@recheckStock");
    assert_eq!(q["references"], true);
    assert_eq!(
        last_sys(&h),
        json!([
            { "op": "create", "ref": "rc0", "room": "rA", "types": { RECHECK: { "status": "open" } } },
            { "op": "link", "reference": LINK_RECHECK_MAIL, "from": "rc0", "to": "s1" },
            { "op": "create", "ref": "rc1", "room": ROOM_PRIVATE, "types": { RECHECK: { "status": "open" } } },
            { "op": "link", "reference": LINK_RECHECK_MAIL, "from": "rc1", "to": "s2" },
            { "op": "place", "id": "rc1", "room": "rP" },
            { "op": "attach", "id": "s7", "type": "mail:RecheckOrder", "values": { "since": "2026-11-29T18:00:00Z" } },
        ])
    );
    // the page after
    h.found.borrow_mut().clear();
    h.found
        .borrow_mut()
        .push(("@recheckStock".into(), json!([])));
    let out = prepare_stock(&h, &json!({ "after": "recheck:s7" })).unwrap();
    assert_eq!(out["next"], "letterheads:");
    assert_eq!(h.queries.borrow().last().unwrap().1["after"], "s7");
}

/// A host with the re-check `rc1` of the frozen mail `o1` (mailbox `mb1`, room `r1`); the caller
/// is the cutting drone (it may write the re-check).
fn recheck_host(extra: Value) -> Fake {
    let mut h = Fake::with_uploads(&[]);
    h.may = true;
    let mut a = json!({ "status": "open" });
    for (k, v) in extra.as_object().unwrap() {
        a[k] = v.clone();
    }
    let mut refs = json!({ "mail": ["o1"] });
    if let Some(r) = extra.get("replacementRef") {
        refs["replacement"] = json!([r]);
        a.as_object_mut().unwrap().remove("replacementRef");
    }
    add_view(
        &h,
        "rc1",
        json!({ "id": "rc1", "_version": 3, "rooms": ["r1"], "parts": [ { "type": RECHECK, "attributes": a } ], "references": refs }),
    );
    add_view(
        &h,
        "o1",
        json!({ "id": "o1", "_version": 9, "frozen": true, "rooms": ["r1"],
            "content": { "sha256": CUT_SHA, "size": 20000000, "mediaType": "message/rfc822", "filename": "big.eml" },
            "parts": [ { "type": MAIL, "attributes": { "subject": "Big", "from": "anna@example.org",
                "to": ["bob@example.com", "carol@example.com"], "sentAt": "2026-12-08T10:00:00+01:00",
                "messageId": "big@example.org", "receivedAt": "2026-12-08T09:05:00Z", "folder": "INBOX", "flags": ["\\Seen"] } },
              { "type": DOCUMENT, "attributes": { "title": "Big", "contentHash": "mailv2:abc" } } ],
            "references": { "mailbox": ["mb1"], "attachments": ["a1", "a2"] } }),
    );
    h.texts = vec![
        ("o1".into(), TEXT_TXT.into(), "Hello".into()),
        ("o1".into(), TEXT_HTML.into(), "<p>Hello</p>".into()),
    ];
    h
}

#[test]
fn recheck_job_names_the_limits_the_mail_was_read_with() {
    // within the module's limits: the module's own reading
    let h = recheck_host(json!({}));
    let job = crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap();
    assert_eq!(job["task"]["limits"], "module");
    // more objects than the module reads: the cutting drone cut it
    let h = recheck_host(json!({}));
    let many: Vec<String> = (0..=MAX_OBJECTS).map(|i| format!("x{i}")).collect();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "o1")
        .unwrap()
        .1["references"]["attachments"] = json!(many);
    let job = crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap();
    assert_eq!(job["task"]["limits"], "cut");
    // more nested mails than the module reads, counted over the levels
    let h = recheck_host(json!({}));
    let top: Vec<String> = (0..10).map(|i| format!("n{i}")).collect();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "o1")
        .unwrap()
        .1["references"]["embedded"] = json!(top);
    let job = crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap();
    assert_eq!(job["task"]["limits"], "module");
    for i in 0..10 {
        let inner: Vec<String> = (0..2).map(|j| format!("n{i}-{j}")).collect();
        add_view(
            &h,
            &format!("n{i}"),
            json!({ "id": format!("n{i}"), "rooms": ["r1"], "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "embedded": inner } }),
        );
    }
    let job = crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap();
    assert_eq!(job["task"]["limits"], "cut");
}

#[test]
fn recheck_job_hands_out_the_original_and_what_was_stored() {
    let h = recheck_host(json!({}));
    let job = crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap();
    assert_eq!(
        job,
        json!({ "worker": "mail-recheck",
            "task": { "id": "rc1", "mail": "o1", "limits": "module", "stored": {
                "contentHash": "mailv2:abc", "messageId": "big@example.org", "subject": "Big",
                "from": "anna@example.org", "to": ["bob@example.com", "carol@example.com"],
                "sentAt": "2026-12-08T09:00:00Z", "attachments": 2,
                "texts": { "txt": crate::hash::sha256_hex(b"Hello"), "html": crate::hash::sha256_hex(b"<p>Hello</p>") } } },
            "inputs": [ { "name": "eml", "object": "o1", "sha256": CUT_SHA } ] })
    );
    assert!(h.system_orders.borrow().is_empty() && h.orders.borrow().is_empty());
    // without texts, they are null (not compared); a last key is not handed out (after a report
    // the re-check waits no more)
    let mut h = recheck_host(json!({ "lastKey": "k0", "tries": 1 }));
    h.texts.clear();
    let job = crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap();
    assert_eq!(
        job["task"]["stored"]["texts"],
        json!({ "txt": null, "html": null })
    );
    assert!(job["task"].get("lastKey").is_none());
    assert!(
        job["task"].get("tries").is_none(),
        "the kernel counts the tries"
    );
    // not the drone
    let mut h = recheck_host(json!({}));
    h.may = false;
    assert_eq!(
        err_id(&crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap_err()),
        "mail.not_cutter"
    );
    // failed, done, not a re-check
    let h = recheck_host(json!({ "status": "failed" }));
    assert_eq!(
        err_id(&crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap_err()),
        "mail.recheck_failed"
    );
    let h = recheck_host(json!({ "status": "matches" }));
    assert_eq!(
        err_id(&crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap_err()),
        "mail.not_waiting"
    );
    assert_eq!(
        err_id(&crate::recheck::recheck_job(&h, &json!({ "id": "o1" })).unwrap_err()),
        "mail.not_waiting"
    );
    assert_eq!(
        err_id(&crate::recheck::recheck_job(&h, &json!({})).unwrap_err()),
        "mail.bad_params"
    );
}

fn recheck_report(matches: bool) -> Value {
    json!({ "id": "rc1", "sha256": CUT_SHA, "idempotencyKey": "k1", "key": "mailv2:abc", "matches": matches })
}

/// No operation writes the frozen old mail (only links held by other objects point to it).
fn old_mail_untouched(h: &Fake) {
    for o in sys_ops(h).iter().chain(h.ops().iter()) {
        assert_ne!(o["id"], "o1", "{o}");
        assert_ne!(o["from"], "o1", "{o}");
    }
}

#[test]
fn recheck_mail_that_matches_closes_the_recheck() {
    let h = recheck_host(json!({}));
    let out = crate::recheck::recheck_mail(&h, &recheck_report(true)).unwrap();
    assert_eq!(
        out,
        json!({ "id": "rc1", "status": "matches", "replacement": null, "keyMatches": true })
    );
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0]["expectVersions"]["rc1"], 3);
    assert_eq!(
        sys_ops(&h),
        json!([{ "op": "update", "id": "rc1", "types": { RECHECK: {
            "status": "matches", "checkedAt": "2026-11-29T18:00:00Z", "lastKey": "k1", "retryAfter": null } } }])
        .as_array()
        .unwrap()
        .clone()
    );
    old_mail_untouched(&h);
    assert!(h.orders.borrow().is_empty());
}

#[test]
fn recheck_mail_is_idempotent_and_checks_original_rights_and_params() {
    // the same key again: the same answer, nothing written
    let h = recheck_host(json!({ "status": "matches", "lastKey": "k1" }));
    let out = crate::recheck::recheck_mail(&h, &recheck_report(true)).unwrap();
    assert_eq!(
        out,
        json!({ "id": "rc1", "status": "matches", "replacement": null, "repeated": true, "keyMatches": true })
    );
    let h = recheck_host(json!({ "status": "differs", "lastKey": "k1", "replacementRef": "n1" }));
    let out = crate::recheck::recheck_mail(&h, &recheck_report(false)).unwrap();
    assert_eq!(
        out,
        json!({ "id": "rc1", "status": "differs", "replacement": "n1", "repeated": true, "keyMatches": true })
    );
    assert!(h.system_orders.borrow().is_empty());
    // the same idempotencyKey with another mail key: still the repeated answer, nothing written
    let mut r = recheck_report(false);
    r["key"] = json!("mailv2:other");
    let out = crate::recheck::recheck_mail(&h, &r).unwrap();
    assert_eq!(out["repeated"], true);
    assert_eq!(out["keyMatches"], false);
    assert!(h.system_orders.borrow().is_empty());
    // another idempotencyKey on a done re-check
    let mut r = recheck_report(true);
    r["idempotencyKey"] = json!("k2");
    assert_eq!(
        err_id(&crate::recheck::recheck_mail(&h, &r).unwrap_err()),
        "mail.not_waiting"
    );
    // another original than the one handed out
    let h = recheck_host(json!({}));
    let mut r = recheck_report(false);
    r["sha256"] = json!(PART_SHA);
    assert_eq!(
        err_id(&crate::recheck::recheck_mail(&h, &r).unwrap_err()),
        "mail.content_changed"
    );
    // not the drone
    let mut h = recheck_host(json!({}));
    h.may = false;
    assert_eq!(
        err_id(&crate::recheck::recheck_mail(&h, &recheck_report(true)).unwrap_err()),
        "mail.not_cutter"
    );
    // parameters
    let h = recheck_host(json!({}));
    for k in ["idempotencyKey", "matches", "sha256"] {
        let mut r = recheck_report(true);
        r.as_object_mut().unwrap().remove(k);
        assert_eq!(
            err_id(&crate::recheck::recheck_mail(&h, &r).unwrap_err()),
            "mail.bad_params",
            "{k}"
        );
    }
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn recheck_mail_takes_the_mail_key_as_information_only() {
    // without `key`: the report counts, nothing is compared
    let h = recheck_host(json!({}));
    let mut r = recheck_report(true);
    r.as_object_mut().unwrap().remove("key");
    let out = crate::recheck::recheck_mail(&h, &r).unwrap();
    assert_eq!(out["status"], "matches");
    assert_eq!(out["keyMatches"], Value::Null);
    // another key than the stored one: `matches` is still the drone's verdict
    let h = recheck_host(json!({}));
    let mut r = recheck_report(true);
    r["key"] = json!("mailv2:other");
    let out = crate::recheck::recheck_mail(&h, &r).unwrap();
    assert_eq!(out["status"], "matches");
    assert_eq!(out["keyMatches"], false);
    // the key is not kept: the idempotency key is
    assert_eq!(sys_ops(&h)[0]["types"][RECHECK]["lastKey"], "k1");
    assert!(!json!(sys_ops(&h)).to_string().contains("mailv2:other"));
}

#[test]
fn recheck_stored_leaves_out_what_no_reading_gives() {
    // no recipients: null, not compared; the parts unpacked from a TNEF attachment do not count
    let h = recheck_host(json!({}));
    {
        let mut v = h.views.borrow_mut();
        let o1 = &mut v.iter_mut().find(|(i, _)| i == "o1").unwrap().1;
        o1["parts"][0]["attributes"]
            .as_object_mut()
            .unwrap()
            .remove("to");
    }
    add_view(
        &h,
        "a2",
        json!({ "id": "a2", "parts": [ { "type": ATTACHMENT, "attributes": { "title": "x.pdf" } } ], "references": { "mail": ["o1"], "fromTnef": ["a1"] } }),
    );
    let job = crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap();
    assert_eq!(job["task"]["stored"]["to"], Value::Null);
    assert_eq!(job["task"]["stored"]["attachments"], 1);
}

#[test]
fn recheck_stored_is_what_mail_read_gives_for_the_original() {
    // what the module stores of a mail (attributes, texts, attachments), read back as `recheckJob`
    // hands it out, equals `mail_read::stored::Stored` of the same original
    let raw = "From: Anna <anna@example.org>\r\nTo: bob@example.com, carol@example.com\r\nSubject: Big\r\nDate: Tue, 8 Dec 2026 10:00:00 +0100\r\nMessage-ID: <big@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: multipart/alternative; boundary=\"c\"\r\n\r\n--c\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello\r\n--c\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hello</p>\r\n--c--\r\n--b\r\nContent-Type: application/pdf; name=\"a.pdf\"\r\nContent-Disposition: attachment; filename=\"a.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--b--\r\n";
    let m = parse(raw.as_bytes(), None).unwrap().mail;
    let h = recheck_host(json!({}));
    {
        let mut v = h.views.borrow_mut();
        let o1 = &mut v.iter_mut().find(|(i, _)| i == "o1").unwrap().1;
        o1["parts"] = json!([ { "type": MAIL, "attributes": crate::import::mail_attributes(&m, &Map::new()) } ]);
        let atts: Vec<String> = (1..=m.attachments.len()).map(|i| format!("a{i}")).collect();
        o1["references"]["attachments"] = json!(atts);
    }
    let mut h = h;
    h.texts = vec![
        ("o1".into(), TEXT_TXT.into(), m.txt.clone().unwrap()),
        ("o1".into(), TEXT_HTML.into(), m.html.clone().unwrap()),
    ];
    let job = crate::recheck::recheck_job(&h, &json!({ "id": "rc1" })).unwrap();
    assert_eq!(
        job["task"]["stored"],
        crate::stored::Stored::of_mail(&m).to_json()
    );
    assert!(job["task"]["stored"]["contentHash"].is_string());
}

#[test]
fn recheck_mail_that_differs_stores_the_original_again_as_an_uncut_replacement() {
    let h = recheck_host(json!({}));
    let out = crate::recheck::recheck_mail(&h, &recheck_report(false)).unwrap();
    assert_eq!(
        out,
        json!({ "id": "rc1", "status": "differs", "replacement": "id-m", "keyMatches": true })
    );
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 1, "one order, as the carrier");
    assert_eq!(orders[0]["expectVersions"]["rc1"], 3);
    let ops = sys_ops(&h);
    // a new uncut mail as `import` stores one: the same original, in the mail's room and mailbox
    let m = create(&ops, "m");
    assert_eq!(m["room"], "r1");
    assert_eq!(
        m["types"][CUT_RECORD],
        json!({ "cutRound": 1, "cutReceivedGiven": true })
    );
    assert_eq!(
        m["types"][MAIL],
        json!({ "title": "big.eml", "documentDate": "2026-12-08", "folder": "INBOX", "flags": ["\\Seen"],
            "receivedAt": "2026-12-08T09:05:00Z", "messageId": "big@example.org" })
    );
    assert!(ops.iter().any(|o| o["op"] == "content"
        && o["id"] == "m"
        && o["upload"] == "ticket-o1"
        && o["mediaType"] == "message/rfc822"));
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_MAILBOX
        && o["from"] == "m"
        && o["to"] == "mb1"));
    // the new mail holds the link to the old one, the re-check the one to the new mail
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_REPLACES
        && o["from"] == "m"
        && o["to"] == "o1"));
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_RECHECK_REPLACEMENT
        && o["from"] == "rc1"
        && o["to"] == "m"));
    let upd = ops
        .iter()
        .find(|o| o["op"] == "update" && o["id"] == "rc1")
        .unwrap();
    assert_eq!(upd["types"][RECHECK]["status"], "differs");
    assert_eq!(upd["types"][RECHECK]["checkedAt"], "2026-11-29T18:00:00Z");
    assert_eq!(upd["types"][RECHECK]["lastKey"], "k1");
    old_mail_untouched(&h);
    // a connection's mail: the new one is made in mail-private and placed in the mailbox's room
    let h = recheck_host(json!({}));
    add_view(
        &h,
        "mbP",
        json!({ "id": "mbP", "rooms": ["rP"], "parts": [ { "type": MAILBOX, "attributes": { "connection": "c1" } } ], "references": { "room": ["rP"] } }),
    );
    {
        let mut views = h.views.borrow_mut();
        let o = &mut views.iter_mut().find(|(i, _)| i == "o1").unwrap().1;
        o["rooms"] = json!([ROOM_PRIVATE, "rP"]);
        o["references"]["mailbox"] = json!(["mbP"]);
    }
    crate::recheck::recheck_mail(&h, &recheck_report(false)).unwrap();
    let ops = sys_ops(&h);
    assert_eq!(create(&ops, "m")["room"], ROOM_PRIVATE);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "place" && o["id"] == "m" && o["room"] == "rP")
    );
    old_mail_untouched(&h);
}

#[test]
fn stage_two_of_the_duplicate_check_skips_replaced_mails() {
    let one_group = || {
        let mut r = cut_report(1, false);
        r["totals"] = json!({ "parts": 0, "nested": 0, "groups": 1 });
        r["headers"] = json!({ "subject": "Big" });
        r
    };
    // a mail with the same key in the room: the cut mail points to it
    let h = cut_host(json!({}));
    h.found.borrow_mut().push((
        "contentHash = '".into(),
        json!([{ "id": "old1", "room": "r1", "rooms": ["r1"] }]),
    ));
    let out = crate::cut::cut_mail(&h, &one_group()).unwrap();
    assert_eq!(out["duplicateOf"], "old1");
    // the same mail, replaced by the one being cut: no duplicate
    let h = cut_host(json!({}));
    h.found.borrow_mut().push((
        "contentHash = '".into(),
        json!([{ "id": "old1", "room": "r1", "rooms": ["r1"] }]),
    ));
    add_view(
        &h,
        "old1",
        json!({ "id": "old1", "rooms": ["r1"], "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ],
            "references": { "replacedBy": ["u1"] } }),
    );
    let out = crate::cut::cut_mail(&h, &one_group()).unwrap();
    assert_eq!(out["duplicateOf"], Value::Null, "{out}");
    let ops = sys_ops(&h);
    assert!(!ops.iter().any(|o| o["reference"] == LINK_DUPLICATE));
    let end = ops
        .iter()
        .rfind(|o| o["op"] == "update" && o["id"] == "u1")
        .unwrap();
    assert!(
        end["types"][MAIL]["contentHash"]
            .as_str()
            .unwrap()
            .starts_with("mailv2:")
    );
}

#[test]
fn only_the_module_links_which_mail_a_mail_replaces() {
    let mut h = Fake::new();
    for end in ["replaces", "replacedBy"] {
        for on in ["link", "unlink"] {
            let p = json!({ "phase": "before", "on": on, "end": end, "id": "m1", "other": "o1" });
            assert_eq!(
                err_id(&check_mail(&h, &p).unwrap_err()),
                "mail.module_only",
                "{on} {end}"
            );
        }
    }
    h.system = true;
    for end in ["replaces", "replacedBy"] {
        assert!(
            check_mail(
                &h,
                &json!({ "phase": "before", "on": "link", "end": end, "id": "m1" })
            )
            .is_ok()
        );
    }
}

#[test]
fn the_carrier_moves_only_objects_that_carry_a_mailbox() {
    let h = Fake::with_uploads(&[]);
    // a channel of dms alone (a scan source): no mail:Mailbox part
    add_view(
        &h,
        "ch1",
        json!({ "id": "ch1", "rooms": ["rS"], "parts": [ { "type": "dms:Channel", "attributes": { "name": "Scanner", "kind": "scan" } } ] }),
    );
    let e = crate::mailbox::only_mailbox(&h, "ch1").unwrap_err();
    assert_eq!(err_id(&e), "mail.not_a_mailbox");
    assert!(h.system_orders.borrow().is_empty(), "no order at all");
    // linkMailboxRoom refuses it too, before any order
    assert!(link_mailbox_room(&h, &json!({ "mailbox": "ch1" })).is_err());
    assert!(h.system_orders.borrow().is_empty());
    // an unknown object neither
    let e = crate::mailbox::only_mailbox(&h, "nope").unwrap_err();
    assert_eq!(err_id(&e), "mail.not_a_mailbox");
}

#[test]
fn an_uncut_import_without_received_at_stores_the_import_time() {
    // `receivedAt` is required: without one from the importer the time of the import stands in,
    // and the record says it was not given
    let host = Fake::with_uploads(&[]);
    import(&host, &json!({ "mailbox": "mb1", "upload": "huge" })).unwrap();
    let ops = sys_ops(&host);
    let create = ops.iter().find(|o| o["op"] == "create").unwrap();
    assert_eq!(create["types"][MAIL]["receivedAt"], "2026-11-29T18:00:00Z");
    assert_eq!(create["types"][MAIL]["documentDate"], "2026-11-29");
    assert_eq!(create["types"][CUT_RECORD]["cutReceivedGiven"], false);
    // given by the importer
    let host = Fake::with_uploads(&[]);
    import(
        &host,
        &json!({ "mailbox": "mb1", "upload": "huge", "receivedAt": "2026-12-09T10:00:00Z" }),
    )
    .unwrap();
    let ops = sys_ops(&host);
    let create = ops.iter().find(|o| o["op"] == "create").unwrap();
    assert_eq!(create["types"][MAIL]["receivedAt"], "2026-12-09T10:00:00Z");
    assert_eq!(create["types"][CUT_RECORD]["cutReceivedGiven"], true);
    // into a room: the record the carrier attaches says the same
    let host = Fake::with_uploads(&[]);
    import(&host, &json!({ "room": "r1", "upload": "huge" })).unwrap();
    let caller: Vec<Value> = host
        .orders
        .borrow()
        .iter()
        .flat_map(|o| {
            o.get("ops")
                .unwrap_or(o)
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    let create = caller.iter().find(|o| o["op"] == "create").unwrap();
    assert_eq!(create["types"][MAIL]["receivedAt"], "2026-11-29T18:00:00Z");
    assert!(sys_ops(&host).iter().any(|o| o["op"] == "attach"
        && o["type"] == CUT_RECORD
        && o["values"]["cutReceivedGiven"] == false));
}

#[test]
fn cut_job_hands_out_received_at_only_when_the_importer_gave_it() {
    let job = |h: &Fake| crate::cut::cut_job(h, &json!({ "id": "u1" })).unwrap()["task"].clone();
    // the import time stands in: the drone reads the date itself
    let t = job(&cut_host(json!({ "cutReceivedGiven": false })));
    assert!(t.get("receivedAt").is_none(), "{t}");
    let t = job(&cut_host(json!({ "cutReceivedGiven": true })));
    assert_eq!(t["receivedAt"], "2026-12-09T10:00:00Z");
    // a record of an earlier version (receivedAt stored only when given)
    let t = job(&cut_host(json!({})));
    assert_eq!(t["receivedAt"], "2026-12-09T10:00:00Z");
}

#[test]
fn the_cut_replaces_an_import_time_by_the_date_read() {
    let report = |headers: Value| {
        let mut r = cut_report(1, false);
        r["totals"] = json!({ "parts": 0, "nested": 0, "groups": 1 });
        r["headers"] = headers;
        r
    };
    let received = |h: &Fake| sys_ops(h)[0]["types"][MAIL].get("receivedAt").cloned();
    // not given: the reported receivedAt, else the date sent
    let h = cut_host(json!({ "cutReceivedGiven": false }));
    crate::cut::cut_mail(
        &h,
        &report(json!({ "receivedAt": "2026-12-08T09:05:00Z", "sentAt": "2026-12-08T09:00:00Z" })),
    )
    .unwrap();
    assert_eq!(received(&h), Some(json!("2026-12-08T09:05:00Z")));
    let h = cut_host(json!({ "cutReceivedGiven": false }));
    crate::cut::cut_mail(&h, &report(json!({ "sentAt": "2026-12-08T09:00:00Z" }))).unwrap();
    assert_eq!(received(&h), Some(json!("2026-12-08T09:00:00Z")));
    // neither: the time of the import stays, with the warning the module's own reading gives
    let no_date = |out: &Value| {
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["error_id"] == "mail.no_date")
    };
    let h = cut_host(json!({ "cutReceivedGiven": false }));
    let out = crate::cut::cut_mail(&h, &report(json!({}))).unwrap();
    assert_eq!(received(&h), Some(json!("2026-12-09T10:00:00Z")));
    assert!(no_date(&out), "{out}");
    let h = cut_host(json!({ "cutReceivedGiven": false }));
    let out =
        crate::cut::cut_mail(&h, &report(json!({ "sentAt": "2026-12-08T09:00:00Z" }))).unwrap();
    assert!(!no_date(&out), "{out}");
    // a receivedAt the importer gave is no missing date
    let h = cut_host(json!({ "cutReceivedGiven": true }));
    let out = crate::cut::cut_mail(&h, &report(json!({}))).unwrap();
    assert!(!no_date(&out), "{out}");
    // given, or a record without the field: the stored one stays
    for c in [json!({ "cutReceivedGiven": true }), json!({})] {
        let h = cut_host(c);
        crate::cut::cut_mail(
            &h,
            &report(
                json!({ "receivedAt": "2026-12-08T09:05:00Z", "sentAt": "2026-12-08T09:00:00Z" }),
            ),
        )
        .unwrap();
        assert_eq!(received(&h), None, "the importer's receivedAt stays");
    }
}

#[test]
fn send_job_tells_a_hidden_mailbox_from_a_mail_without_one() {
    // the kernel hides a reference whose target the caller cannot read
    struct Hiding(Fake);
    impl Host for Hiding {
        fn get(&self, id: &str) -> Result<Value, String> {
            let mut v = self.0.get(id)?;
            if id == "d1"
                && let Some(r) = v.get_mut("references").and_then(Value::as_object_mut)
            {
                r.remove("mailbox");
            }
            Ok(v)
        }
        fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.0.query(t, f)
        }
        fn order(&self, o: &Value) -> Result<Value, String> {
            self.0.order(o)
        }
        fn order_as_system(&self, o: &Value) -> Result<Value, String> {
            self.0.order_as_system(o)
        }
        fn get_as_system(&self, id: &str) -> Result<Value, String> {
            self.0.get_as_system(id)
        }
        fn text(&self, id: &str, t: &str) -> Result<String, String> {
            self.0.text(id, t)
        }
        fn content(&self, id: &str) -> Result<Vec<u8>, String> {
            self.0.content(id)
        }
        fn now(&self) -> chrono::DateTime<Utc> {
            self.0.now()
        }
        fn may(&self, id: &str, art: &str) -> Result<bool, String> {
            self.0.may(id, art)
        }
    }
    // the drone reads the mail and its mailbox as the carrier: a hidden mailbox does not matter
    let hid = Hiding(ordered_host());
    assert_eq!(
        send_job(&hid, &json!({ "id": "d1" })).unwrap()["mailbox"]["id"],
        "mb1"
    );
    // the mail truly has no mailbox, nor its order a lane
    let h = ordered_host();
    {
        let mut views = h.views.borrow_mut();
        let v = &mut views.iter_mut().find(|(i, _)| i == "d1").unwrap().1;
        v["references"] = json!({});
        v["parts"][1]["attributes"]["lane"] = Value::Null;
    }
    assert_eq!(
        err_id(&send_job(&Hiding(h), &json!({ "id": "d1" })).unwrap_err()),
        "mail.no_sender"
    );
}

// ---- the carriers an operation's code can reach ----

fn scan_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Rust source without comments. String and char literals keep their text only with
/// `keep_strings` (their braces blanked); otherwise they become empty, so that braces and names
/// in them are not counted.
fn scan_code(s: &str, keep_strings: bool) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let literal = |text: &str, out: &mut String| {
        if keep_strings {
            out.push_str(&text.replace(['{', '}'], " "));
        } else {
            out.push_str("\"\"");
        }
    };
    while i < b.len() {
        let c = b[i];
        if b[i..].starts_with(b"//") {
            i = s[i..].find('\n').map_or(b.len(), |j| i + j);
            continue;
        }
        if b[i..].starts_with(b"/*") {
            let mut depth = 0;
            while i < b.len() {
                if b[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if b[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            continue;
        }
        // raw strings `r"…"`, `r#"…"#`, `br"…"`
        let starts_word = i == 0
            || !scan_ident(b[i - 1])
            || (b[i - 1] == b'b' && (i == 1 || !scan_ident(b[i - 2])));
        if c == b'r' && starts_word {
            let mut j = i + 1;
            while j < b.len() && b[j] == b'#' {
                j += 1;
            }
            if j < b.len() && b[j] == b'"' {
                let close = format!("\"{}", "#".repeat(j - i - 1));
                let end = s[j + 1..].find(&close).unwrap() + j + 1 + close.len();
                literal(&s[i..end], &mut out);
                i = end;
                continue;
            }
        }
        if c == b'"' {
            let mut j = i + 1;
            while b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            literal(&s[i..=j], &mut out);
            i = j + 1;
            continue;
        }
        if c == b'\'' {
            if b.get(i + 1) == Some(&b'\\') {
                let mut j = i + 3;
                while b[j] != b'\'' {
                    j += 1;
                }
                out.push_str("' '");
                i = j + 1;
                continue;
            }
            // a char literal of one char; otherwise a lifetime or a label
            if let Some(ch) = s[i + 1..].chars().next() {
                let k = i + 1 + ch.len_utf8();
                if b.get(k) == Some(&b'\'') {
                    out.push_str("' '");
                    i = k + 1;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// The index of the brace closing the one at `open`.
fn scan_closing(code: &str, open: usize) -> usize {
    let mut depth = 0;
    for (i, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return open + i;
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces");
}

/// Every function with a body in `code`, as `(name, body)`; a nested function also lies in the
/// body of the one around it.
fn scan_functions(code: &str) -> Vec<(String, String)> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = code[from..].find("fn ").map(|i| i + from) {
        from = at + 3;
        if at > 0 && scan_ident(b[at - 1]) {
            continue;
        }
        let name: String = code[from..]
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        // the body opens at the first `{` outside parentheses and brackets (`[u8; 4]`)
        let mut depth = 0i32;
        let Some(open) = code[from..]
            .char_indices()
            .find(|&(_, c)| {
                match c {
                    '(' | '[' => depth += 1,
                    ')' | ']' => depth -= 1,
                    _ => {}
                }
                depth == 0 && (c == '{' || c == ';')
            })
            .map(|(i, _)| i + from)
        else {
            break;
        };
        if b[open] == b';' {
            continue;
        }
        let close = scan_closing(code, open);
        out.push((name, code[open..=close].to_string()));
    }
    out
}

/// The names `body` calls: a name followed by `(` or `::<` (functions, methods, macros alike).
fn scan_calls(body: &str) -> std::collections::BTreeSet<&str> {
    let b = body.as_bytes();
    let mut out = std::collections::BTreeSet::new();
    let mut i = 0;
    while i < b.len() {
        if scan_ident(b[i]) && (i == 0 || !scan_ident(b[i - 1])) {
            let start = i;
            while i < b.len() && scan_ident(b[i]) {
                i += 1;
            }
            let rest = body[i..].trim_start();
            if rest.starts_with('(') || rest.starts_with("::<") {
                out.insert(&body[start..i]);
            }
            continue;
        }
        i += 1;
    }
    out
}

/// The module's own source files, by module name (`every_operation_declares_the_carriers_its_code_can_reach`
/// checks the list is complete).
const MODULE_SOURCES: &[(&str, &str)] = &[
    ("lib", include_str!("lib.rs")),
    ("archive", include_str!("archive.rs")),
    ("campaign", include_str!("campaign.rs")),
    ("channel", include_str!("channel.rs")),
    ("cut", include_str!("cut.rs")),
    ("deposit", include_str!("deposit.rs")),
    ("forward", include_str!("forward.rs")),
    ("freeze", include_str!("freeze.rs")),
    ("guard", include_str!("guard.rs")),
    ("import", include_str!("import.rs")),
    ("inbox", include_str!("inbox.rs")),
    ("letterhead", include_str!("letterhead.rs")),
    ("mailbox", include_str!("mailbox.rs")),
    ("order", include_str!("order.rs")),
    ("original", include_str!("original.rs")),
    ("recheck", include_str!("recheck.rs")),
    ("release", include_str!("release.rs")),
    ("dsn", include_str!("dsn.rs")),
    ("cursor", include_str!("cursor.rs")),
    ("rendered", include_str!("rendered.rs")),
    ("reply", include_str!("reply.rs")),
    ("scope", include_str!("scope.rs")),
    ("send", include_str!("send.rs")),
    ("source", include_str!("source.rs")),
    ("tnef", include_str!("tnef.rs")),
    ("tx", include_str!("tx.rs")),
    ("uncut", include_str!("uncut.rs")),
    ("window", include_str!("window.rs")),
    ("work", include_str!("work.rs")),
];

/// The kernel lets module code impersonate a carrier only in an operation declared with
/// `impersonates` for that carrier (`module.impersonate_denied` otherwise): `reply` and `forward`
/// once read the mailbox as `system` while declared without it, and failed on every call. The
/// fake host here does not impersonate, so no behaviour test can see this. The check is static
/// and errs on the safe side: the host methods that impersonate, and which carrier, come from the
/// component's `Host` implementation; each operation's function comes from the component's
/// dispatch; from there every call by name into the module's own functions is followed (a name
/// defined twice follows both), on every path, error paths included; whatever carrier is reached
/// must be in the operation's `impersonates` in `module.ts`.
#[test]
fn every_operation_declares_the_carriers_its_code_can_reach() {
    use std::collections::{BTreeMap, BTreeSet};
    let component = scan_code(include_str!("../../component/src/lib.rs"), true);
    // the host methods that impersonate, by carrier
    let at = component
        .find("impl mail_logic::Host for Kernel")
        .expect("the component implements Host");
    let open = at + component[at..].find('{').unwrap();
    let close = scan_closing(&component, open);
    let mut sinks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, body) in scan_functions(&component[open + 1..close]) {
        for piece in body.split("impersonate(\"mail:").skip(1) {
            let carrier = &piece[..piece.find('"').unwrap()];
            sinks
                .entry(name.clone())
                .or_default()
                .insert(carrier.to_string());
        }
    }
    for m in ["get_as_system", "order_as_system", "is_system"] {
        assert_eq!(sinks.get(m).map(|c| c.len()), Some(1), "{m}: {sinks:?}");
    }
    // the operations and the function each runs
    let from = component.find("match op.as_str()").unwrap();
    let dispatch = &component[from..];
    let mut entries: BTreeMap<String, String> = BTreeMap::new();
    let arms: Vec<&str> = dispatch.split("=>").collect();
    for (i, before) in arms.iter().enumerate().take(arms.len() - 1) {
        let before = before.trim_end();
        let Some(head) = before.strip_suffix('"') else {
            continue;
        };
        let op = &head[head.rfind('"').unwrap() + 1..];
        let after = arms[i + 1];
        let path_at = after.find("mail_logic::").expect(op) + "mail_logic::".len();
        let path: String = after[path_at..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
            .collect();
        entries.insert(
            op.to_string(),
            path.rsplit("::").next().unwrap().to_string(),
        );
    }
    // the module's own functions (not the default bodies of the trait `Host`)
    let sources = MODULE_SOURCES;
    let lib = sources.iter().find(|(m, _)| *m == "lib").unwrap().1;
    for line in lib.lines() {
        if let Some(m) = line
            .strip_prefix("pub mod ")
            .and_then(|l| l.strip_suffix(';'))
        {
            assert!(
                sources.iter().any(|(n, _)| *n == m),
                "add {m}.rs to the sources of this check"
            );
        }
    }
    let mut index: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (module, src) in sources {
        let mut code = scan_code(src, false);
        if *module == "lib" {
            let at = code.find("pub trait Host").unwrap();
            let open = at + code[at..].find('{').unwrap();
            let close = scan_closing(&code, open);
            code.replace_range(at..=close, "");
        }
        for (name, body) in scan_functions(&code) {
            index.entry(name).or_default().push(body);
        }
    }
    // the carriers an operation reaches, each with one place that reaches it
    let reach = |entry: &str| -> BTreeMap<String, String> {
        let mut seen = BTreeSet::new();
        let mut todo = vec![entry.to_string()];
        let mut found = BTreeMap::new();
        while let Some(f) = todo.pop() {
            if !seen.insert(f.clone()) {
                continue;
            }
            for body in index.get(&f).into_iter().flatten() {
                for c in scan_calls(body) {
                    for carrier in sinks.get(c).into_iter().flatten() {
                        found
                            .entry(carrier.clone())
                            .or_insert_with(|| format!("{f} calls {c}"));
                    }
                    if index.contains_key(c) {
                        todo.push(c.to_string());
                    }
                }
            }
        }
        found
    };
    // the declarations in module.ts
    let ts = include_str!("../../../i3cm/module.ts");
    let start = ts.find("export const operations").unwrap();
    let end = ts[start..].find("\n];").unwrap() + start;
    let mut declared: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for piece in ts[start..end].split("{ name: \"").skip(1) {
        let name = &piece[..piece.find('"').unwrap()];
        let decl = &piece[..piece.find('}').unwrap()];
        let carriers: BTreeSet<String> = decl
            .find("impersonates: [")
            .map(|i| {
                let list = &decl[i + "impersonates: [".len()..];
                list[..list.find(']').unwrap()]
                    .split(',')
                    .map(|x| x.trim().trim_matches('"').to_string())
                    .filter(|x| !x.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        declared.insert(name.to_string(), carriers);
    }
    assert!(entries.len() >= 40, "{entries:?}");
    let mut wrong = Vec::new();
    for (op, entry) in &entries {
        assert!(index.contains_key(entry), "{op}: no function {entry}");
        let Some(have) = declared.get(op) else {
            wrong.push(format!("{op}: not declared in module.ts"));
            continue;
        };
        for (carrier, place) in reach(entry.as_str()) {
            if !have.contains(&carrier) {
                wrong.push(format!(
                    "{op}: reaches carrier {carrier} ({place}) but declares impersonates {have:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The campaign of `c1` from `mb1` as the carrier finds it.
fn campaign_found(h: &Fake, paused: bool, cancelled: bool) {
    h.found.borrow_mut().retain(|(k, _)| k != "slot = 'c1|mb1'");
    h.found.borrow_mut().push((
        "slot = 'c1|mb1'".into(),
        json!([ { "id": "camp1", "_version": 7, "attributes": { "mailing": "c1", "queueMailbox": "mb1", "slot": "c1|mb1", "paused": paused, "cancelled": cancelled } } ]),
    ));
}

fn keyed_item(key: &str, to: &str) -> Value {
    let mut i = rendered_item(to);
    i["key"] = json!(key);
    i
}

#[test]
fn send_rendered_creates_the_campaign_and_links_its_mails() {
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    let items = json!([
        keyed_item("row-1", "a@example.com"),
        keyed_item("row-2", "b@example.com")
    ]);
    send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "campaign": "c1", "items": items }),
    )
    .unwrap();
    let ops = sys_ops(&h);
    let made: Vec<&Value> = ops
        .iter()
        .filter(|o| o["op"] == "create" && o["types"].get(CAMPAIGN).is_some())
        .collect();
    assert_eq!(made.len(), 1, "one campaign for the call");
    assert_eq!(made[0]["room"], "r1");
    assert_eq!(
        made[0]["types"][CAMPAIGN],
        json!({ "mailing": "c1", "queueMailbox": "mb1", "slot": "c1|mb1" })
    );
    for m in ["m0", "m1"] {
        assert!(
            ops.iter().any(|o| o["op"] == "link"
                && o["reference"] == LINK_CAMPAIGN
                && o["from"] == m
                && o["to"] == made[0]["ref"]),
            "{m}"
        );
        // the mailing's id stays a plain value beside the link
        assert_eq!(create(&ops, m)["types"][MAIL]["campaign"], "c1");
    }
    // the campaign is looked for as the carrier, by its slot
    assert!(
        h.queries
            .borrow()
            .iter()
            .any(|(t, f)| t == "system:mail:Campaign" && f["where"] == "slot = 'c1|mb1'")
    );

    // a campaign there already: linked by id, its version expected, nothing created
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, false);
    send_rendered(&h, &json!({ "mailbox": "mb1", "campaign": "c1", "items": [keyed_item("row-1", "a@example.com")] })).unwrap();
    let ops = sys_ops(&h);
    assert!(
        !ops.iter()
            .any(|o| o["op"] == "create" && o["types"].get(CAMPAIGN).is_some())
    );
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_CAMPAIGN
        && o["from"] == "m0"
        && o["to"] == "camp1"));
    let last = h.system_orders.borrow().last().unwrap().clone();
    assert_eq!(last["expectVersions"], json!({ "mb1": 1, "camp1": 7 }));
    assert_eq!(
        attach_of(&ops, "m0", crate::order::SEND_ORDER).unwrap()["values"]["bulk"],
        true,
        "a mail of a campaign waits behind single mails"
    );

    // paused: the mails are placed; `readyToSend` leaves them out while it is paused
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, true, false);
    send_rendered(&h, &json!({ "mailbox": "mb1", "campaign": "c1", "items": [keyed_item("row-1", "a@example.com")] })).unwrap();
    let ops = sys_ops(&h);
    let m = &create(&ops, "m0")["types"][MAIL];
    assert_eq!(m["sendStatus"], "draft");
    assert!(attach_of(&ops, "m0", crate::order::SEND_ORDER).is_some());

    // cancelled: nothing is queued
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, true);
    let e = send_rendered(&h, &json!({ "mailbox": "mb1", "campaign": "c1", "items": [keyed_item("row-1", "a@example.com")] })).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_cancelled");
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["status"], 409);
    assert!(h.system_orders.borrow().is_empty());

    // without a campaign no campaign object
    let h = rendering_host();
    send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "items": [rendered_item("a@example.com")] }),
    )
    .unwrap();
    let ops = sys_ops(&h);
    assert!(
        !ops.iter()
            .any(|o| o["op"] == "link" && o["reference"] == LINK_CAMPAIGN)
    );
    assert!(!ops.iter().any(|o| o["types"].get(CAMPAIGN).is_some()));
}

#[test]
fn pause_and_resume_change_only_the_campaign() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    // the right to create mails at the mailbox first, as for cancelCampaign
    let mut g = sending_host();
    g.deny();
    mailing_of(&g, "approved", "acct-person");
    assert_eq!(
        err_id(&pause_campaign(&g, &params).unwrap_err()),
        "mail.not_sender"
    );
    // neither the dispatcher nor a sender of the mailbox
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-other");
    let e = pause_campaign(&d, &params).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_campaign_dispatcher");
    assert_eq!(
        err_id(&resume_campaign(&d, &params).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
    assert!(d.system_orders.borrow().is_empty());
    for bad in [
        json!({ "mailbox": "mb1" }),
        json!({ "mailbox": "mb1", "campaign": "c'1" }),
        json!({ "campaign": "c1" }),
    ] {
        assert_eq!(
            err_id(&pause_campaign(&d, &bad).unwrap_err()),
            "mail.bad_params",
            "{bad}"
        );
    }

    // the dispatcher, without the right to send: no campaign yet, it is created paused
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-person");
    let out = pause_campaign(&d, &params).unwrap();
    assert_eq!(out["paused"], true);
    assert_eq!(out["changed"], true);
    assert_eq!(out["campaign"], "id-campaign");
    let ops = sys_ops(&d);
    assert_eq!(ops.len(), 1, "only the campaign: {ops:?}");
    assert_eq!(ops[0]["types"][CAMPAIGN]["paused"], true);
    assert_eq!(ops[0]["room"], "r1");
    // resuming without a campaign changes nothing
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-person");
    let out = resume_campaign(&d, &params).unwrap();
    assert_eq!(out["changed"], false);
    assert!(d.system_orders.borrow().is_empty());

    // a sender of the mailbox, not the dispatcher: the campaign there is updated, its version
    // expected; no mail is written
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-other");
    campaign_found(&h, false, false);
    let out = pause_campaign(&h, &params).unwrap();
    assert_eq!(
        out,
        json!({ "campaign": "camp1", "mailing": "c1", "mailbox": "mb1", "paused": true, "cancelled": false, "changed": true })
    );
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0]["expectVersions"], json!({ "camp1": 7 }));
    assert_eq!(
        orders[0]["ops"],
        json!([ { "op": "update", "id": "camp1", "types": { CAMPAIGN: { "paused": true } } } ])
    );
    // paused already: nothing written
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, true, false);
    assert_eq!(pause_campaign(&h, &params).unwrap()["changed"], false);
    assert!(h.system_orders.borrow().is_empty());

    // resume: the pause ends first, then waiting mails take the free places
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, true, false);
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(8)));
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([ { "id": "n1", "attributes": { "queuedAt": "2026-11-29T08:40:00Z" } } ]),
    ));
    let out = resume_campaign(&h, &params).unwrap();
    assert_eq!(out["paused"], false);
    assert_eq!(out["promoted"], 1);
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 2, "the campaign, then the window");
    assert_eq!(orders[0]["ops"][0]["types"][CAMPAIGN]["paused"], false);
    assert_eq!(window_update(&h, "n1").unwrap()["inWindow"], true);
}

#[test]
fn the_window_skips_the_waiting_mails_of_a_paused_campaign() {
    let h = queued_host(true);
    mailing_of(&h, "approved", "acct-other");
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([
        { "id": "p1", "attributes": { "queuedAt": "2026-11-29T08:00:00Z", "campaign": "c1" } },
        { "id": "n1", "attributes": { "queuedAt": "2026-11-29T08:40:00Z" } } ]),
    ));
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(8)));
    // approved mailing, but its campaign from this mailbox is paused
    campaign_found(&h, true, false);
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert!(window_update(&h, "p1").is_none(), "held back by the pause");
    assert_eq!(window_update(&h, "n1").unwrap()["inWindow"], true);
    // not paused: it moves in
    let h = queued_host(true);
    mailing_of(&h, "approved", "acct-other");
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([ { "id": "p1", "attributes": { "queuedAt": "2026-11-29T08:00:00Z", "campaign": "c1" } } ]),
    ));
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(8)));
    campaign_found(&h, false, false);
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    assert_eq!(window_update(&h, "p1").unwrap()["inWindow"], true);
    // the drone is not offered the mails of a paused campaign either
    let module = include_str!("../../../i3cm/module.ts");
    let ready = module
        .lines()
        .find(|l| l.trim_start().starts_with("readyToSend:"))
        .unwrap();
    assert!(ready.contains("not(campaignRef.paused = true)"), "{ready}");
    assert!(
        ready.contains("not(campaignRef.cancelled = true)"),
        "{ready}"
    );
}

#[test]
fn a_cancelled_campaign_stays_cancelled_and_senders_may_go_on() {
    // cancelled by its dispatcher: a sender of the mailbox goes on cancelling, also while the
    // mailing itself is still approved
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-other");
    campaign_found(&h, false, true);
    assert_eq!(
        cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap(),
        json!({ "cancelled": 0, "failing": 0, "started": 0, "unclear": 0, "more": false })
    );
    assert!(
        h.system_orders.borrow().is_empty(),
        "cancelled already: nothing to write"
    );
    // a drafter does not
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-other");
    campaign_found(&d, false, true);
    assert_eq!(
        err_id(&cancel_campaign(&d, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err()),
        "mail.not_sender"
    );
    // a failed mail of a cancelled campaign is not queued again
    let mut s = sending_host();
    s.grants.push(("p1".into(), "write@mail:Mail".into(), true));
    s.grants
        .push(("p1".into(), "write@dms:Document".into(), true));
    add_view(
        &s,
        "p1",
        json!({ "id": "p1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "failed", "prerendered": true, "campaign": "c1", "messageId": "i3cm.7@example.org" } } ],
        "content": { "filename": "mail.eml", "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
    );
    mailing_of(&s, "approved", "acct-person");
    campaign_found(&s, false, true);
    assert_eq!(
        err_id(&send(&s, &json!({ "id": "p1" })).unwrap_err()),
        "mail.campaign_cancelled"
    );
    // of a paused one it is placed; `readyToSend` leaves it out while it is paused
    campaign_found(&s, true, false);
    let out = send(&s, &json!({ "id": "p1" })).unwrap();
    assert_eq!(out["state"], "waiting");
    assert!(attach_of(&sys_ops(&s), "p1", crate::order::SEND_ORDER).is_some());
}

#[test]
fn delete_campaign_only_without_open_mails() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-other");
    assert_eq!(
        err_id(&delete_campaign(&d, &params).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
    // no campaign: nothing to delete
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    assert_eq!(delete_campaign(&h, &params).unwrap()["deleted"], false);
    assert!(h.system_orders.borrow().is_empty());
    // open mails (sent ones not yet frozen among them) hold it
    let open = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false";
    campaign_found(&h, false, true);
    h.found.borrow_mut().push((
        open.into(),
        json!({ "items": [ { "id": "s1" }, { "id": "x1" } ], "next": "x1" }),
    ));
    let e = delete_campaign(&h, &params).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_in_use");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["status"], 409);
    assert_eq!(v["params"]["open"], 2);
    assert_eq!(v["params"]["more"], true);
    assert_eq!(v["params"]["campaign"], "camp1");
    assert!(h.system_orders.borrow().is_empty());
    // none open: deleted, serialised with sendRendered through the mailbox's version
    h.found.borrow_mut().retain(|(k, _)| k != open);
    h.found.borrow_mut().push((open.into(), json!([])));
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["deleted"], true);
    assert_eq!(out["campaign"], "camp1");
    let last = h.system_orders.borrow().last().unwrap().clone();
    assert_eq!(last["ops"][0], json!({ "op": "delete", "id": "camp1" }));
    assert_eq!(last["ops"][1]["types"][MAILBOX]["queueSeq"], 1);
    assert_eq!(last["expectVersions"], json!({ "mb1": 1, "camp1": 7 }));
    // a sender of the mailbox may as well
    let s = sending_host();
    mailing_of(&s, "approved", "acct-other");
    campaign_found(&s, false, false);
    s.found.borrow_mut().push((open.into(), json!([])));
    assert_eq!(delete_campaign(&s, &params).unwrap()["deleted"], true);
}

#[test]
fn a_mail_leaves_its_campaign_when_it_freezes_and_only_the_module_links_it() {
    let h = queued_host(true);
    {
        let mut v = h.views.borrow_mut();
        let d = &mut v.iter_mut().find(|(i, _)| i == "d1").unwrap().1;
        d["parts"][0]["attributes"]["contentHash"] = json!("mailv2:ab");
        d["parts"][0]["attributes"]["campaign"] = json!("c1");
        d["references"]["campaignRef"] = json!(["camp1"]);
        d["content"] = json!({ "sha256": "ab".repeat(32), "mediaType": "message/rfc822" });
    }
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    // reported sent, the mail keeps its campaign while it waits for bounces
    assert!(!sys_ops(&h).iter().any(|o| o["op"] == "unlink"));
    // the schedule that freezes it ends the link first
    let mut z = Fake::new();
    z.system = true;
    add_view(
        &z,
        "s1",
        json!({ "id": "s1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "campaign": "c1" } }, { "type": crate::order::SEND_LOG, "attributes": { "outcome": "sent" } } ],
            "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }, "references": { "campaignRef": ["camp1"] } }),
    );
    z.found
        .borrow_mut()
        .push(("@readyToFreeze".into(), json!([{ "id": "s1" }])));
    let out = freeze_ready(&z, &json!({})).unwrap();
    assert_eq!(out["frozen"], 1);
    let ops = sys_ops(&z);
    let unlink = ops
        .iter()
        .position(|o| {
            o["op"] == "unlink" && o["end"] == "campaignRef" && o["reference"] == LINK_CAMPAIGN
        })
        .expect("the link ends");
    let freeze = ops.iter().position(|o| o["op"] == "freeze").unwrap();
    assert!(unlink < freeze, "before the freeze");
    // a failed one keeps it
    let f = queued_host(true);
    f.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["references"]["campaignRef"] = json!(["camp1"]);
    sent(&f, &json!({ "id": "d1", "status": "failed" })).unwrap();
    assert!(!sys_ops(&f).iter().any(|o| o["op"] == "unlink"));
    // the guard: only the module links a mail to a campaign or unlinks it, from any mail
    let g = queued_host(true);
    let p = |on: &str, id: &str| json!({ "phase": "before", "on": on, "type": MAIL, "end": "campaignRef", "id": id, "other": "camp1" });
    add_view(&g, "dr", plain_draft());
    assert_eq!(
        err_id(&check_mail(&g, &p("link", "dr")).unwrap_err()),
        "mail.module_only"
    );
    assert_eq!(
        err_id(&check_mail(&g, &p("unlink", "d1")).unwrap_err()),
        "mail.module_only"
    );
    assert_eq!(
        err_id(&check_mail(&g, &p("unlink", "dr")).unwrap_err()),
        "mail.module_only",
        "not even from a mail that is not queued"
    );
    // campaigns are written only by the module
    for on in ["create", "update", "delete"] {
        let q = json!({ "phase": "before", "on": on, "type": CAMPAIGN, "id": "camp1" });
        assert_eq!(
            err_id(&check_module_only(&g, &q).unwrap_err()),
            "mail.module_only",
            "{on}"
        );
    }
    let module = include_str!("../../../i3cm/module.ts");
    for on in ["create", "update", "delete"] {
        assert!(module.contains(&format!("{{ type: \"mail:Campaign\", on: \"{on}\", phase: \"before\", op: \"checkModuleOnly\" }}")), "{on}");
    }
}

#[test]
fn delete_campaign_reads_the_mailbox_before_the_count_and_names_the_sent_ones() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    let open = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false";
    // the mailbox cannot be read as the carrier: the call fails before it counts
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, true);
    h.found
        .borrow_mut()
        .push((open.into(), json!([ { "id": "s1" } ])));
    h.system_hidden.push("mb1".into());
    let e = delete_campaign(&h, &params).unwrap_err();
    assert_eq!(err_id(&e), "object.not_found");
    assert!(
        !h.queries
            .borrow()
            .iter()
            .any(|(_, f)| f["where"].as_str().is_some_and(|w| w.contains("_frozen"))),
        "the version is read before the open mails are counted"
    );
    // sent and other open mails; `until` is not known yet
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, true);
    h.found.borrow_mut().push((
        open.into(),
        json!([ { "id": "s1", "attributes": { "sendStatus": "sent" } }, { "id": "s2", "attributes": { "sendStatus": "sent" } }, { "id": "f1", "attributes": { "sendStatus": "failed" } } ]),
    ));
    let v: Value = serde_json::from_str(&delete_campaign(&h, &params).unwrap_err()).unwrap();
    assert_eq!(v["error_id"], "mail.campaign_in_use");
    assert_eq!(v["params"]["open"], 3);
    assert_eq!(v["params"]["sent"], 2);
    assert_eq!(v["params"]["failed"], 1);
    assert!(
        v["params"].as_object().unwrap().contains_key("until") && v["params"]["until"].is_null()
    );
}

/// A full window of `n` mails of the campaign `c1`.
fn window_of_campaign(n: usize) -> Value {
    json!((0..n).map(|i| json!({ "id": format!("w{i}"), "attributes": { "sendStatus": "queued", "inWindow": true, "campaign": "c1" } })).collect::<Vec<_>>())
}

#[test]
fn mails_of_a_paused_campaign_take_no_place_in_the_window() {
    // the window is full of mails of a paused campaign: a single mail still enters
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    h.found
        .borrow_mut()
        .push((IN_WINDOW.into(), window_of_campaign(10)));
    campaign_found(&h, true, false);
    assert!(crate::window::enter(&h, "d1", "mb1", None).unwrap());
    // not paused: they take their places, and it waits
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    h.found
        .borrow_mut()
        .push((IN_WINDOW.into(), window_of_campaign(10)));
    campaign_found(&h, false, false);
    assert!(!crate::window::enter(&h, "d1", "mb1", None).unwrap());
    // paused: the window is read again without the campaign's mails
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    h.found
        .borrow_mut()
        .push((IN_WINDOW.into(), window_of_campaign(10)));
    campaign_found(&h, true, false);
    crate::window::enter(&h, "d1", "mb1", None).unwrap();
    let q = h.queries.borrow();
    let pages: Vec<&str> = q
        .iter()
        .filter_map(|(_, f)| f["where"].as_str())
        .filter(|w| w.contains(IN_WINDOW) && !w.contains("retryAfter"))
        .collect();
    assert!(pages[0].ends_with(IN_WINDOW), "{pages:?}");
    assert!(
        pages
            .iter()
            .any(|w| w.ends_with("and (campaign.empty() or (campaign != 'c1'))")),
        "{pages:?}"
    );
    assert!(
        q.iter()
            .filter(|(_, f)| f["where"].as_str().is_some_and(|w| w.contains(IN_WINDOW)))
            .all(|(_, f)| f["limit"].as_u64() <= Some(11)),
        "a page of the window and the mail leaving"
    );
}

/// `n` mails in the window of campaign `c` (empty: of none), with ids `<c>-<i>`.
fn window_in(c: &str, n: usize) -> Value {
    json!(
        (0..n)
            .map(|i| {
                let mut a = json!({ "sendStatus": "queued", "inWindow": true });
                if !c.is_empty() {
                    a["campaign"] = json!(c);
                }
                json!({ "id": format!("{c}-{i}"), "attributes": a })
            })
            .collect::<Vec<_>>()
    )
}

/// The campaign of mailing `c` from `mb1`, paused.
fn paused_campaign(h: &Fake, c: &str) {
    h.found.borrow_mut().push((
        format!("slot = '{c}|mb1'"),
        json!([ { "id": format!("camp-{c}"), "_version": 1, "attributes": { "mailing": c, "queueMailbox": "mb1", "slot": format!("{c}|mb1"), "paused": true } } ]),
    ));
}

#[test]
fn paused_campaigns_stacking_in_the_window_are_counted_out_one_after_the_other() {
    // each page of the window shows only the mails of the next paused campaign; the plain mails
    // come last
    let host = |rest: Value| {
        let h = sending_host();
        add_view(&h, "d1", plain_draft());
        for c in ["p1", "p2", "p3"] {
            paused_campaign(&h, c);
        }
        let mut f = h.found.borrow_mut();
        // most specific first: the fake answers with the first key in the query
        f.push(("campaign != 'p3'".into(), rest));
        f.push(("campaign != 'p2'".into(), window_in("p3", 10)));
        f.push(("campaign != 'p1'".into(), window_in("p2", 10)));
        f.push((IN_WINDOW.into(), window_in("p1", 10)));
        drop(f);
        h
    };
    // two plain mails besides thirty paused ones: places are free
    let h = host(window_in("", 2));
    assert!(crate::window::enter(&h, "d1", "mb1", None).unwrap());
    assert!(
        h.queries
            .borrow()
            .iter()
            .any(|(_, f)| f["where"].as_str().is_some_and(|w| {
                w.ends_with(
            "and (campaign.empty() or (campaign != 'p1' and campaign != 'p2' and campaign != 'p3'))"
        )
            }))
    );
    // ten plain mails besides them: the window is full
    let h = host(window_in("", 10));
    assert!(!crate::window::enter(&h, "d1", "mb1", None).unwrap());
}

#[test]
fn more_than_ten_paused_campaigns_in_the_window_do_not_stall_single_mails() {
    // eleven paused campaigns with one mail each in a window of ten: ten are looked up and left
    // out, the eleventh counts (no reads left), and places are still free
    let h = sending_host();
    add_view(&h, "d1", plain_draft());
    let names: Vec<String> = (1..=11).map(|i| format!("k{i:02}")).collect();
    for c in &names {
        paused_campaign(&h, c);
    }
    let one = |c: &str| window_in(c, 1)[0].clone();
    h.found
        .borrow_mut()
        .push(("campaign != 'k10'".into(), json!([one("k11")])));
    h.found.borrow_mut().push((
        IN_WINDOW.into(),
        json!(names[..10].iter().map(|c| one(c)).collect::<Vec<_>>()),
    ));
    assert!(crate::window::enter(&h, "d1", "mb1", None).unwrap());
    // ten campaigns looked up, no more
    let lookups = h
        .queries
        .borrow()
        .iter()
        .filter(|(t, f)| {
            t == "system:mail:Campaign" && f["where"].as_str().is_some_and(|w| w.contains("|mb1'"))
        })
        .count();
    assert!(lookups >= 10, "{lookups}");
    assert!(
        !h.queries
            .borrow()
            .iter()
            .any(|(_, f)| f["where"] == "slot = 'k11|mb1'"),
        "the eleventh is not looked up when counting"
    );
}

#[test]
fn send_job_hands_out_no_mail_of_a_paused_or_cancelled_campaign() {
    for (paused, cancelled, id) in [
        (true, false, "mail.campaign_paused"),
        (false, true, "mail.campaign_cancelled"),
    ] {
        let h = ordered_host();
        h.views
            .borrow_mut()
            .iter_mut()
            .find(|(i, _)| i == "d1")
            .unwrap()
            .1["parts"][0]["attributes"]["campaign"] = json!("c1");
        campaign_found(&h, paused, cancelled);
        let e = send_job(&h, &json!({ "id": "d1" })).unwrap_err();
        assert_eq!(err_id(&e), id);
        let v: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(v["status"], 409);
        if paused {
            // the kernel counts attempts: the drone releases its lock and reports nothing
            assert!(v["params"].get("retryAfter").is_none());
            assert!(v["hint"].as_str().unwrap().contains("report nothing"));
        }
        // running: handed out
        campaign_found(&h, false, false);
        assert!(send_job(&h, &json!({ "id": "d1" })).unwrap()["eml"].is_string());
    }
}

#[test]
fn a_sender_pauses_no_campaign_of_a_mailing_without_mails_here() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-other");
    let out = pause_campaign(&h, &params).unwrap();
    assert_eq!(out["changed"], false);
    assert_eq!(out["campaign"], Value::Null);
    assert!(h.system_orders.borrow().is_empty());
    // with a mail of the mailing queued from the mailbox it is created
    h.found.borrow_mut().push((
        "campaign = 'c1' and queueMailbox = 'mb1'".into(),
        json!([ { "id": "q1" } ]),
    ));
    let out = pause_campaign(&h, &params).unwrap();
    assert_eq!(out["changed"], true);
    assert_eq!(sys_ops(&h)[0]["types"][CAMPAIGN]["paused"], true);
}

#[test]
fn a_campaign_created_at_the_same_moment_is_busy_and_a_changed_one_fails_the_call() {
    // the kernel's unique index refuses the second campaign of a slot when it is written
    let not_unique = error(
        "value.not_unique",
        "value must be unique",
        json!({ "constraint": "t_mail_campaign_slot_u" }),
    );
    // pauseCampaign by the dispatcher, creating
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    h.fail_system_order = Some(not_unique.clone());
    let e = pause_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_busy");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["status"], 409);
    assert_eq!(v["params"]["retry"], true);
    // sendRendered creating the campaign
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    h.fail_system_order = Some(not_unique.clone());
    let e = send_rendered(&h, &json!({ "mailbox": "mb1", "campaign": "c1", "items": [keyed_item("row-1", "a@example.com")] })).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_busy");
    // cancelCampaign creating it with nothing queued
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    h.fail_system_order = Some(not_unique.clone());
    let e = cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_busy");
    // without a constraint named, and from a kernel that checks at the end of the order, the same
    for other in [
        error("value.not_unique", "value must be unique", json!({})),
        error(
            "integrity.not_unique",
            "not unique",
            json!({ "attribute": "slot" }),
        ),
    ] {
        let mut h = rendering_host();
        mailing_of(&h, "approved", "acct-person");
        h.fail_system_order = Some(other);
        let e = pause_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err();
        assert_eq!(err_id(&e), "mail.campaign_busy");
    }
    // another unique index is not the campaign's: passed on as it is
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    h.fail_system_order = Some(error(
        "integrity.not_unique",
        "not unique",
        json!({ "attribute": "connection" }),
    ));
    let e = pause_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err();
    assert_eq!(err_id(&e), "integrity.not_unique");
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    h.fail_system_order = Some(error(
        "value.not_unique",
        "value must be unique",
        json!({ "constraint": "t_mail_mailbox_connection_u" }),
    ));
    let e = pause_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err();
    assert_eq!(err_id(&e), "value.not_unique");
    // a campaign there already, changed meanwhile: the kernel's refusal of the expected version
    // fails the call as it is
    let changed = error("version.changed", "changed", json!({ "id": "camp1" }));
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, false);
    h.fail_system_order = Some(changed.clone());
    let e = send_rendered(&h, &json!({ "mailbox": "mb1", "campaign": "c1", "items": [keyed_item("row-1", "a@example.com")] })).unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, false);
    h.found.borrow_mut().push((
        format!("{CAMPAIGN_QUEUED} and (inWindow.empty() or inWindow = true)"),
        json!([ { "id": "q1", "_version": 3 } ]),
    ));
    h.fail_system_order = Some(changed);
    let e = cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    // the order that failed expected the campaign's version
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, false);
    h.found.borrow_mut().push((
        format!("{CAMPAIGN_QUEUED} and (inWindow.empty() or inWindow = true)"),
        json!([ { "id": "q1", "_version": 3 } ]),
    ));
    cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap();
    assert_eq!(
        h.system_orders.borrow().last().unwrap()["expectVersions"]["camp1"],
        7
    );
}

#[test]
fn after_a_cancel_delete_campaign_releases_the_cancelled_mails_and_they_can_be_deleted() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, false);
    // cancel: one mail in the window, one waiting
    h.found.borrow_mut().push((
        format!("{CAMPAIGN_QUEUED} and (inWindow.empty() or inWindow = true)"),
        json!([ { "id": "q1", "_version": 3 } ]),
    ));
    h.found.borrow_mut().push((
        format!("{CAMPAIGN_QUEUED} and inWindow = false"),
        json!([ { "id": "q2", "_version": 4 } ]),
    ));
    assert_eq!(cancel_campaign(&h, &params).unwrap()["cancelled"], 2);
    // the store after the cancel
    let cancelled = |id: &str, in_window: bool| {
        json!({ "id": id, "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "cancelled", "inWindow": in_window, "campaign": "c1", "queueMailbox": "mb1", "prerendered": true } } ],
            "references": { "mailbox": ["mb1"], "campaignRef": ["camp1"] } })
    };
    add_view(&h, "q1", cancelled("q1", true));
    add_view(&h, "q2", cancelled("q2", false));
    campaign_found(&h, false, true);
    // discard: the mail outside the window goes; the one cancelled in the window stays protected
    let del = |id: &str| json!({ "phase": "before", "on": "delete", "type": MAIL, "id": id });
    assert!(check_mail(&h, &del("q2")).is_ok());
    assert_eq!(
        err_id(&check_mail(&h, &del("q1")).unwrap_err()),
        "mail.module_only"
    );
    // deleteCampaign: more cancelled mails of the window than one call releases
    let release = "sendStatus = 'cancelled' and (inWindow.empty() or inWindow = true)";
    h.found.borrow_mut().insert(
        0,
        (
            release.into(),
            json!({ "items": [ { "id": "q1", "_version": 5 } ], "next": "q1" }),
        ),
    );
    h.system_orders.borrow_mut().clear();
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(
        out,
        json!({ "deleted": false, "campaign": "camp1", "mailing": "c1", "mailbox": "mb1", "released": 1, "more": true })
    );
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 1, "only the release: {orders:?}");
    assert_eq!(
        orders[0]["ops"],
        json!([ { "op": "update", "id": "q1", "types": { MAIL: { "inWindow": false } } } ])
    );
    assert_eq!(orders[0]["expectVersions"], json!({ "q1": 5 }));
    // the drone still holds one: the kernel refuses the write, the call fails and is repeated
    h.fail_system_order = Some(error(
        "lock.held",
        "locked",
        json!({ "holder": "acct-drone" }),
    ));
    assert_eq!(
        err_id(&delete_campaign(&h, &params).unwrap_err()),
        "lock.held"
    );
    h.fail_system_order = None;
    h.next_operation();
    // the last ones: released, and the campaign deleted in the same call (cancelled mails are not
    // open)
    h.found.borrow_mut()[0].1 = json!([ { "id": "q1", "_version": 5 } ]);
    h.system_orders.borrow_mut().clear();
    h.queries.borrow_mut().clear();
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["deleted"], true);
    assert_eq!(out["released"], 1);
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 2, "{orders:?}");
    assert_eq!(orders[0]["ops"][0]["types"][MAIL]["inWindow"], false);
    assert_eq!(
        orders[1]["ops"][0],
        json!({ "op": "delete", "id": "camp1" })
    );
    assert!(
        h.queries.borrow().iter().any(|(_, f)| f["where"]
            == "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false and (sendStatus.empty() or sendStatus != 'cancelled') and not(outcome = 'withdrawn')"),
        "the open mails are counted without the cancelled ones"
    );
    // released, the mail can be deleted by whoever may delete mails there
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "q1")
        .unwrap()
        .1["parts"][0]["attributes"]["inWindow"] = json!(false);
    assert!(check_mail(&h, &del("q1")).is_ok());
    // the campaign's open mails still hold it after the release
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, true);
    h.found.borrow_mut().push((
        "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false".into(),
        json!([ { "id": "s1", "attributes": { "sendStatus": "sent" } } ]),
    ));
    assert_eq!(
        err_id(&delete_campaign(&h, &params).unwrap_err()),
        "mail.campaign_in_use"
    );
}

#[test]
fn a_retry_for_a_paused_campaign_counts_no_attempt_and_asks_for_no_place() {
    let paused_mail = |h: &Fake| {
        h.views
            .borrow_mut()
            .iter_mut()
            .find(|(i, _)| i == "d1")
            .unwrap()
            .1["parts"][0]["attributes"]["campaign"] = json!("c1");
    };
    let report = json!({ "id": "d1", "status": "retry", "error": "mail.campaign_paused" });
    // paused: no attempt, one minute, no error stored; it waits outside and a waiting mail takes
    // the place it left
    let h = queued_host(true);
    paused_mail(&h);
    campaign_found(&h, true, false);
    h.found.borrow_mut().push((IN_WINDOW.into(), window_of(9)));
    h.found.borrow_mut().push((
        WAITING.into(),
        json!([ { "id": "n1", "attributes": { "queuedAt": "2026-11-29T08:40:00Z" } } ]),
    ));
    let out = sent(&h, &report).unwrap();
    assert_eq!(out["sendAttempts"], 1, "no try");
    let m = window_update(&h, "d1").unwrap();
    assert_eq!(m["inWindow"], false);
    assert_eq!(m["sendAttempts"], 1);
    assert!(m.get("sendError").is_none());
    let wait = chrono::DateTime::parse_from_rfc3339(m["retryAfter"].as_str().unwrap()).unwrap()
        - chrono::DateTime::parse_from_rfc3339(m["queuedAt"].as_str().unwrap()).unwrap();
    assert!(
        wait <= chrono::Duration::minutes(1) && wait > chrono::Duration::zero(),
        "{wait}"
    );
    assert_eq!(window_update(&h, "n1").unwrap()["inWindow"], true);
    // the job drone's report: `errorId`, `description` and `error` as "<id>: <text>"
    let drone = json!({ "id": "d1", "status": "retry", "errorId": "mail.campaign_paused",
        "description": "the campaign of the mail is paused",
        "error": "mail.campaign_paused: the campaign of the mail is paused",
        "hint": "release the lock and report the mail" });
    let only_error = json!({ "id": "d1", "status": "retry",
        "error": "mail.campaign_paused: the campaign of the mail is paused" });
    let only_id = json!({ "id": "d1", "status": "retry", "errorId": "mail.campaign_paused" });
    for r in [&drone, &only_error, &only_id] {
        let h = queued_host(true);
        paused_mail(&h);
        campaign_found(&h, true, false);
        assert_eq!(sent(&h, r).unwrap()["sendAttempts"], 1, "{r}");
        let m = window_update(&h, "d1").unwrap();
        assert!(m.get("sendError").is_none(), "{r}");
        assert_eq!(m["inWindow"], false);
    }
    // another refusal is an ordinary retry
    let h = queued_host(true);
    paused_mail(&h);
    campaign_found(&h, true, false);
    let out = sent(&h, &json!({ "id": "d1", "status": "retry", "errorId": "send.transient", "error": "send.transient: 451" })).unwrap();
    assert_eq!(out["sendAttempts"], 2);
    // the same error id while the campaign runs again: an ordinary retry
    let h = queued_host(true);
    paused_mail(&h);
    campaign_found(&h, false, false);
    assert_eq!(sent(&h, &report).unwrap()["sendAttempts"], 2);
    // a mail of a cancelled campaign retried for another reason: counted, and it waits outside
    let h = queued_host(true);
    paused_mail(&h);
    campaign_found(&h, false, true);
    let out = sent(
        &h,
        &json!({ "id": "d1", "status": "retry", "error": "451 try later" }),
    )
    .unwrap();
    assert_eq!(out["sendAttempts"], 2);
    assert_eq!(window_update(&h, "d1").unwrap()["inWindow"], false);
}

#[test]
fn the_dispatcher_pauses_a_new_campaign_only_at_the_mailbox_of_its_mailing() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-person");
    d.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "c1")
        .unwrap()
        .1["references"]["mailbox"] = json!(["mb2"]);
    assert_eq!(
        err_id(&pause_campaign(&d, &params).unwrap_err()),
        "mail.campaign_not_released"
    );
    assert!(d.system_orders.borrow().is_empty());
    // with mails of the mailing queued here it is created all the same
    d.found.borrow_mut().push((
        "campaign = 'c1' and queueMailbox = 'mb1'".into(),
        json!([ { "id": "q1" } ]),
    ));
    assert_eq!(pause_campaign(&d, &params).unwrap()["changed"], true);
}

#[test]
fn the_sending_drone_reads_the_campaigns_its_filter_follows() {
    let way = include_str!("../../../ways/mail-smtp/i3cm/module.ts");
    // and its settings are documented for the operator
    let operator = include_str!("../../../docs/operator/README.md");
    assert!(operator.contains(
        r#"`{"retryIds": ["mail.campaign_paused"], "closedIds": ["mail.campaign_cancelled"]}`"#
    ));
    for room in ["mail", "mail-private"] {
        assert!(
            way.contains(&format!(
                "{{ sign: \"+\", art: [\"read\"], types: [\"mail:Campaign\"], room: \"{room}\" }}"
            )),
            "{room}"
        );
    }
}

// ---- sending as an order on the mail (`mail:SendOrder`, `mail:SendLog`) ----

/// Sets an attribute of a part of `d1`: 0 the mail, 1 its order, 2 its send log.
fn set_d1(h: &Fake, part: usize, key: &str, v: Value) {
    let mut views = h.views.borrow_mut();
    let d = &mut views.iter_mut().find(|(i, _)| i == "d1").unwrap().1;
    d["parts"][part]["attributes"][key] = v;
}

/// Takes a part off `d1` (its order: 1).
fn drop_part(h: &Fake, part: usize) {
    let mut views = h.views.borrow_mut();
    let d = &mut views.iter_mut().find(|(i, _)| i == "d1").unwrap().1;
    d["parts"].as_array_mut().unwrap().remove(part);
}

fn op_of<'a>(ops: &'a [Value], op: &str, t: &str) -> Option<&'a Value> {
    ops.iter()
        .find(|o| o["op"] == op && (o["type"] == t || o["types"].get(t).is_some()))
}

#[test]
fn begin_attempt_notes_the_attempt_handed_out() {
    let h = ordered_host();
    let out = begin_attempt(&h, &json!({ "id": "d1", "attempt": 1 })).unwrap();
    assert_eq!(out["attempt"], 1);
    let ops = sys_ops(&h);
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"][crate::order::SEND_ORDER],
        json!({ "started": { "attempt": 1, "at": "2026-11-29T18:00:00Z" }, "startedAt": "2026-11-29T18:00:00Z" })
    );
    assert!(h.orders.borrow().is_empty(), "as the carrier");
    // another number than the next attempt is stale
    let h = ordered_host();
    let e = begin_attempt(&h, &json!({ "id": "d1", "attempt": 2 })).unwrap_err();
    assert_eq!(err_id(&e), "mail.stale_attempt");
    assert_eq!(err_status(&e), 409);
    assert!(h.system_orders.borrow().is_empty());
    // the same call again answers as the first time; a begun attempt blocks another
    let h = ordered_host();
    set_d1(
        &h,
        1,
        "started",
        json!({ "attempt": 1, "at": "2026-11-29T17:59:00Z" }),
    );
    assert_eq!(
        begin_attempt(&h, &json!({ "id": "d1", "attempt": 1 })).unwrap()["repeated"],
        true
    );
    set_d1(&h, 2, "lastAttempt", json!(1));
    assert_eq!(
        err_id(&begin_attempt(&h, &json!({ "id": "d1", "attempt": 2 })).unwrap_err()),
        "mail.stale_attempt"
    );
    assert!(h.system_orders.borrow().is_empty());
    // no number, no order, no right
    let h = ordered_host();
    assert_eq!(
        err_id(&begin_attempt(&h, &json!({ "id": "d1", "attempt": 0 })).unwrap_err()),
        "mail.bad_params"
    );
    drop_part(&h, 1);
    assert_eq!(
        err_id(&begin_attempt(&h, &json!({ "id": "d1", "attempt": 1 })).unwrap_err()),
        "mail.not_waiting"
    );
    let mut h = ordered_host();
    h.deny();
    assert_eq!(
        err_id(&begin_attempt(&h, &json!({ "id": "d1", "attempt": 1 })).unwrap_err()),
        "mail.not_dispatcher"
    );
}

#[test]
fn record_attempt_sent_ends_the_order_and_settles_the_mail() {
    let h = ordered_host();
    let out = record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent", "serverAnswer": "250 2.0.0 Ok: queued as ABC",
        "sentCopy": "ok", "rejected": ["eve@example.com", "mallory@example.com"], "at": "2026-11-29T18:05:00Z" })).unwrap();
    assert_eq!(out["state"], "sent");
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["outcome"], "sent");
    assert_eq!(log["lastAttempt"], 1);
    assert_eq!(
        log["rejected"],
        json!(["eve@example.com", "mallory@example.com"]),
        "the refused recipients of the last attempt"
    );
    assert_eq!(
        log["entries"],
        json!([ { "attempt": 1, "at": "2026-11-29T18:00:00Z", "result": "sent", "serverAnswer": "250 2.0.0 Ok: queued as ABC",
            "sentCopy": "ok", "rejected": "eve@example.com, mallory@example.com" } ])
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "detach" && o["type"] == crate::order::SEND_ORDER)
    );
    assert!(
        !ops.iter().any(|o| o["op"] == "freeze"),
        "frozen later, by the schedule"
    );
    // the wait for bounces: 30 days without bounceWait at the mailbox
    assert_eq!(log["bounceUntil"], "2026-12-29T18:00:00Z");
    let m = &ops
        .iter()
        .find(|o| o["op"] == "update" && o["types"].get(MAIL).is_some())
        .unwrap()["types"][MAIL];
    assert_eq!(m["sentAt"], "2026-11-29T18:05:00Z");
    assert!(m["sendStatus"].is_null(), "a sent mail is no draft");
    // the same report again: answered as the first time, nothing written
    let h = ordered_host();
    drop_part(&h, 1);
    set_d1(&h, 1, "lastAttempt", json!(1));
    set_d1(&h, 1, "outcome", json!("sent"));
    set_d1(
        &h,
        1,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T18:00:00Z", "result": "sent" } ]),
    );
    let out = record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent" })).unwrap();
    assert_eq!(out["repeated"], true);
    assert_eq!(out["state"], "sent");
    // another result for that attempt, or a number not handed out, is stale
    assert_eq!(
        err_id(
            &record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "retry" }))
                .unwrap_err()
        ),
        "mail.stale_attempt"
    );
    let h = ordered_host();
    assert_eq!(
        err_id(
            &record_attempt(&h, &json!({ "id": "d1", "attempt": 3, "result": "sent" }))
                .unwrap_err()
        ),
        "mail.stale_attempt"
    );
    assert_eq!(
        err_id(
            &record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "done" }))
                .unwrap_err()
        ),
        "mail.bad_params"
    );
    assert!(h.system_orders.borrow().is_empty());
    // the version read is expected: two drones holding the same mail cannot both record
    let h = ordered_host();
    set_d1_version(&h, 7);
    record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent" })).unwrap();
    assert_eq!(
        h.system_orders.borrow()[0]["expectVersions"],
        json!({ "d1": 7 })
    );
}

fn set_d1_version(h: &Fake, v: i64) {
    let mut views = h.views.borrow_mut();
    views.iter_mut().find(|(i, _)| i == "d1").unwrap().1["_version"] = json!(v);
}

#[test]
fn record_attempt_retry_and_failed_leave_the_counting_to_the_kernel() {
    for (result, fin) in [("retry", false), ("failed", false)] {
        let h = ordered_host();
        set_d1(
            &h,
            1,
            "started",
            json!({ "attempt": 1, "at": "2026-11-29T17:59:00Z" }),
        );
        let mut p = json!({ "id": "d1", "attempt": 1, "result": result, "serverAnswer": "451 4.7.1 try later", "errorId": "smtp.temporary" });
        if fin {
            p["final"] = json!(true);
        }
        let out = record_attempt(&h, &p).unwrap();
        assert_eq!(out["state"], "waiting", "{result}");
        let ops = sys_ops(&h);
        assert_eq!(ops.len(), 2, "{ops:?}");
        let log = &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"]
            [crate::order::SEND_LOG];
        assert!(
            log.get("outcome").is_none(),
            "no outcome: the order goes on"
        );
        assert_eq!(log["entries"][0]["result"], result);
        assert_eq!(log["entries"][0]["errorId"], "smtp.temporary");
        assert_eq!(log["lastAttempt"], 1);
        assert_eq!(
            op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"]
                [crate::order::SEND_ORDER],
            json!({ "started": null, "startedAt": null })
        );
        assert!(!ops.iter().any(|o| o["op"] == "detach"));
    }
    // a final failure ends the order in the same call (pending the kernel team's confirmation)
    const { assert!(crate::order::FINAL_FAILURE_ENDS_ORDER) };
    let h = ordered_host();
    let out = record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "failed", "final": true, "serverAnswer": "550 5.1.1 no such user" })).unwrap();
    assert_eq!(out["state"], "failed");
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["outcome"], "failed");
    assert_eq!(log["entries"][0]["serverAnswer"], "550 5.1.1 no such user");
    assert!(
        ops.iter()
            .any(|o| o["op"] == "detach" && o["type"] == crate::order::SEND_ORDER)
    );
    assert!(!ops.iter().any(|o| o["op"] == "freeze"), "it stays open");
    // the next order of the mail goes on counting
    let h = ordered_host();
    set_d1(&h, 2, "lastAttempt", json!(5));
    set_d1(
        &h,
        2,
        "entries",
        json!([ { "attempt": 5, "at": "2026-11-29T17:00:00Z", "result": "failed" } ]),
    );
    assert_eq!(send_job(&h, &json!({ "id": "d1" })).unwrap()["attempt"], 6);
    record_attempt(&h, &json!({ "id": "d1", "attempt": 6, "result": "retry" })).unwrap();
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["entries"].as_array().unwrap().len(), 2, "kept");
}

#[test]
fn an_unclear_attempt_is_sent_again_or_waits_for_a_person() {
    let h = ordered_host();
    set_d1(
        &h,
        1,
        "started",
        json!({ "attempt": 1, "at": "2026-11-29T17:00:00Z" }),
    );
    let out = record_attempt(
        &h,
        &json!({ "id": "d1", "attempt": 1, "result": "unclear", "message": "no journal" }),
    )
    .unwrap();
    assert_eq!(out["state"], "unclear");
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["outcome"], "unclear");
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"][crate::order::SEND_ORDER],
        json!({ "started": null, "startedAt": null, "unclearAt": "2026-11-29T18:00:00Z" })
    );
    assert!(!ops.iter().any(|o| o["op"] == "detach"), "the order stays");
    // asked to: sent again at once under the next number
    let h = ordered_host();
    set_d1(&h, 1, "resendIfUnclear", json!(true));
    let out = record_attempt(
        &h,
        &json!({ "id": "d1", "attempt": 1, "result": "unclear" }),
    )
    .unwrap();
    assert_eq!(out["resend"], true);
    assert_eq!(out["attempt"], 2);
    assert_eq!(out["state"], "waiting");
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["entries"][0]["result"], "resent");
    assert!(log.get("outcome").is_none());
    // the same report again
    let h = ordered_host();
    set_d1(&h, 2, "lastAttempt", json!(1));
    set_d1(
        &h,
        2,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T18:00:00Z", "result": "resent" } ]),
    );
    assert_eq!(
        record_attempt(
            &h,
            &json!({ "id": "d1", "attempt": 1, "result": "unclear" })
        )
        .unwrap()["repeated"],
        true
    );
    // an unclear order hands out nothing
    let h = ordered_host();
    set_d1(&h, 1, "unclearAt", json!("2026-11-29T17:00:00Z"));
    assert_eq!(
        err_id(&send_job(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_waiting"
    );
}

#[test]
fn resolve_unclear_resends_counts_as_sent_or_withdraws() {
    let unclear = || {
        let h = ordered_host();
        set_d1(&h, 1, "unclearAt", json!("2026-11-29T17:00:00Z"));
        set_d1(&h, 2, "outcome", json!("unclear"));
        h
    };
    let h = unclear();
    assert_eq!(
        resolve_unclear(&h, &json!({ "id": "d1", "as": "resend" })).unwrap()["state"],
        "waiting"
    );
    let ops = sys_ops(&h);
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"][crate::order::SEND_ORDER],
        json!({ "unclearAt": null })
    );
    assert!(
        op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG]["outcome"]
            .is_null()
    );
    let h = unclear();
    assert_eq!(
        resolve_unclear(&h, &json!({ "id": "d1", "as": "sent" })).unwrap()["state"],
        "sent"
    );
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["outcome"], "sent");
    assert_eq!(log["confirmedBy"], "acct-person");
    assert!(ops.iter().any(|o| o["op"] == "detach"));
    assert!(log["bounceUntil"].is_string());
    assert!(!ops.iter().any(|o| o["op"] == "freeze"));
    let h = unclear();
    resolve_unclear(&h, &json!({ "id": "d1", "as": "withdraw" })).unwrap();
    let ops = sys_ops(&h);
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG]["outcome"],
        "withdrawn"
    );
    assert!(ops.iter().any(|o| o["op"] == "detach"));
    // a mail of a cancelled campaign is not sent again: sent or withdraw
    let h = unclear();
    set_d1(&h, 0, "campaign", json!("c1"));
    set_d1(&h, 0, "queueMailbox", json!("mb1"));
    h.found.borrow_mut().insert(
        0,
        (
            "slot = 'c1|mb1'".into(),
            json!([ { "id": "camp1", "attributes": { "mailing": "c1", "cancelled": true } } ]),
        ),
    );
    let e = resolve_unclear(&h, &json!({ "id": "d1", "as": "resend" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_cancelled");
    assert!(e.contains("withdraw"));
    assert!(h.system_orders.borrow().is_empty());
    resolve_unclear(&h, &json!({ "id": "d1", "as": "withdraw" })).unwrap();
    // only an unclear order, only with a known decision, only for a sender
    let h = ordered_host();
    assert_eq!(
        err_id(&resolve_unclear(&h, &json!({ "id": "d1", "as": "resend" })).unwrap_err()),
        "mail.not_unclear"
    );
    assert_eq!(
        err_id(&resolve_unclear(&h, &json!({ "id": "d1", "as": "maybe" })).unwrap_err()),
        "mail.bad_params"
    );
    let mut h = unclear();
    h.may = false;
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    assert_eq!(
        err_id(&resolve_unclear(&h, &json!({ "id": "d1", "as": "sent" })).unwrap_err()),
        "mail.not_sender"
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn withdraw_sending_takes_the_order_back() {
    let h = ordered_host();
    let out = withdraw_sending(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(out["state"], "withdrawn");
    let ops = sys_ops(&h);
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG]["outcome"],
        "withdrawn"
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "detach" && o["type"] == crate::order::SEND_ORDER)
    );
    assert!(h.orders.borrow().is_empty(), "as the carrier");
    // cancelSend does the same
    let h = ordered_host();
    assert_eq!(
        cancel_send(&h, &json!({ "id": "d1" })).unwrap()["state"],
        "withdrawn"
    );
    // not while the drone began an attempt, nor while the kernel's failure hangs
    let h = ordered_host();
    set_d1(
        &h,
        1,
        "started",
        json!({ "attempt": 1, "at": "2026-11-29T17:59:00Z" }),
    );
    let e = withdraw_sending(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.send_started");
    assert_eq!(err_status(&e), 409);
    // nor while its last attempt was unclear: a person decides
    let h = ordered_host();
    set_d1(&h, 1, "unclearAt", json!("2026-11-29T17:59:00Z"));
    let e = withdraw_sending(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.send_unclear");
    assert_eq!(err_status(&e), 409);
    assert!(e.contains("resolveUnclear"));
    let h = ordered_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": crate::order::SEND_FAILURE, "attributes": { "attempts": 5, "final": true } }));
    assert_eq!(
        err_id(&withdraw_sending(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.failure_open"
    );
    assert!(h.system_orders.borrow().is_empty());
    // a drafter who may not send from the mailbox
    let mut h = ordered_host();
    h.may = false;
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    assert_eq!(
        err_id(&withdraw_sending(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.not_sender"
    );
}

#[test]
fn an_order_attached_directly_is_filled_in_as_send_does() {
    let h = sending_host();
    let mut v = draft_view("draft");
    v["parts"].as_array_mut().unwrap().push(
        json!({ "type": crate::order::SEND_ORDER, "attributes": { "resendIfUnclear": true } }),
    );
    add_view(&h, "d1", v);
    attachment_view(&h);
    let hook = json!({ "phase": "after", "on": "create", "type": crate::order::SEND_ORDER, "id": "d1", "op": { "op": "attach", "id": "d1", "types": { crate::order::SEND_ORDER: { "resendIfUnclear": true } } } });
    place_send_order(&h, &hook).unwrap();
    let ops = sys_ops(&h);
    let o = &op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"]
        [crate::order::SEND_ORDER];
    assert_eq!(o["since"], "2026-11-29T18:00:00Z");
    assert_eq!(o["lane"], "mb1");
    assert_eq!(o["resendIfUnclear"], true, "the sender's wish kept");
    assert!(attach_of(&ops, "d1", crate::order::SEND_LOG).is_some());
    assert!(
        ops.iter().any(|o| o["op"] == "content" && o["id"] == "d1"),
        "the message is built"
    );
    // an order the module placed, or the module's own write: nothing
    let h = ordered_host();
    place_send_order(&h, &hook).unwrap();
    assert!(h.system_orders.borrow().is_empty());
    let mut s = sending_host();
    s.system = true;
    place_send_order(&s, &hook).unwrap();
    assert!(s.system_orders.borrow().is_empty());
    // the checks of send hold: a sent mail takes none (the hook fails the order)
    let h = sending_host();
    let mut v = draft_view("sent");
    v["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": crate::order::SEND_ORDER, "attributes": {} }));
    add_view(&h, "d1", v);
    assert!(place_send_order(&h, &hook).is_err());
}

/// The mailing module's carrier holds `create@mail:CampaignWrite` at the mailbox's room and
/// `write@mail:Mail`, but neither `write@dms:Document` nor the marker of sending: it attaches the
/// order to a prepared mail of its own campaign, and the module fills it in.
#[test]
fn the_mailing_modules_carrier_places_the_order_of_a_campaign_mail() {
    let hook = json!({ "phase": "after", "on": "create", "type": crate::order::SEND_ORDER, "id": "p1", "op": { "op": "attach", "id": "p1", "types": { crate::order::SEND_ORDER: {} } } });
    let carrier = |campaign_write: bool, mail: Value| {
        let mut h = Fake::new();
        h.me = "acct-massmail".into();
        h.grants.push(("p1".into(), "write@mail:Mail".into(), true));
        h.grants.push(("d1".into(), "write@mail:Mail".into(), true));
        // no right to create mails, no marker of sending, no write on the document part
        h.grants
            .push(("r1".into(), "create@mail:Mail".into(), false));
        h.grants.push((
            "r1".into(),
            crate::guard::CAMPAIGN_WRITE.into(),
            campaign_write,
        ));
        let id = mail["id"].as_str().unwrap().to_string();
        add_view(&h, &id, mail);
        add_view(
            &h,
            "c1",
            json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": { "dispatcher": "acct-massmail" } } ], "references": { "mailbox": ["mb1"] } }),
        );
        h
    };
    let campaign_mail = |campaign: &str| {
        json!({ "id": "p1", "room": "r1", "parts": [
            { "type": MAIL, "attributes": { "sendStatus": "draft", "prerendered": true, "campaign": campaign, "campaignKey": "row-1", "messageId": "n-1@example.org", "contentHash": "mailv2:abc", "archive": false, "sentCopy": false } },
            { "type": crate::order::SEND_ORDER, "attributes": {} } ],
        "content": { "filename": "mail.eml", "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } })
    };
    // with the marker: the order is filled in, the stored message queued unchanged
    let h = carrier(true, campaign_mail("c1"));
    place_send_order(&h, &hook).unwrap();
    let ops = sys_ops(&h);
    let o = &op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"]
        [crate::order::SEND_ORDER];
    assert_eq!(o["since"], "2026-11-29T18:00:00Z");
    assert_eq!(o["lane"], "mb1");
    assert_eq!(o["bulk"], true, "a mail of a campaign");
    assert!(attach_of(&ops, "p1", crate::order::SEND_LOG).is_some());
    assert!(
        !ops.iter().any(|o| o["op"] == "content"),
        "nothing rebuilt: {ops:?}"
    );
    // a mail with a message and `queueMailbox` but without the mark is no finished mail: the
    // mailing module's marker opens nothing for it
    let mut m = campaign_mail("c1");
    let a = m["parts"][0]["attributes"].as_object_mut().unwrap();
    a.remove("prerendered");
    a.insert("queueMailbox".into(), json!("mb1"));
    let h = carrier(true, m);
    assert_eq!(
        err_id(&place_send_order(&h, &hook).unwrap_err()),
        "mail.not_a_mail"
    );
    assert!(h.system_orders.borrow().is_empty());
    // without the marker the rights of a sender are asked, and it has none
    let h = carrier(false, campaign_mail("c1"));
    assert_eq!(
        err_id(&place_send_order(&h, &hook).unwrap_err()),
        "mail.not_a_mail"
    );
    assert!(h.system_orders.borrow().is_empty());
    // the marker opens nothing for a campaign the caller cannot read as a mailing
    let h = carrier(true, campaign_mail("cx"));
    assert_eq!(
        err_id(&place_send_order(&h, &hook).unwrap_err()),
        "mail.not_a_mail"
    );
    assert!(h.system_orders.borrow().is_empty());
    // nor for a campaign of another dispatcher: the campaign is checked again
    let h = carrier(true, campaign_mail("c1"));
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "c1")
        .unwrap()
        .1["parts"][0]["attributes"]["dispatcher"] = json!("acct-other");
    assert_eq!(
        err_id(&place_send_order(&h, &hook).unwrap_err()),
        "mail.campaign_not_released"
    );
    assert!(h.system_orders.borrow().is_empty());
    // nor for a mail of no campaign: a draft of the mailbox stays with its senders
    let mut d = draft_view("draft");
    d["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": crate::order::SEND_ORDER, "attributes": {} }));
    let h = carrier(true, d);
    let draft_hook = json!({ "phase": "after", "on": "create", "type": crate::order::SEND_ORDER, "id": "d1", "op": { "op": "attach", "id": "d1", "types": { crate::order::SEND_ORDER: {} } } });
    assert_eq!(
        err_id(&place_send_order(&h, &draft_hook).unwrap_err()),
        "mail.not_a_mail"
    );
    // a mail of the campaign that is not prepared (not prerendered) is no exception either
    let mut m = campaign_mail("c1");
    m["parts"][0]["attributes"]["prerendered"] = json!(false);
    let h = carrier(true, m);
    assert_eq!(
        err_id(&place_send_order(&h, &hook).unwrap_err()),
        "mail.not_a_mail"
    );
    assert!(h.system_orders.borrow().is_empty());
}

/// For a mailbox of a mailbox connection the carrier's marker counts in `mail-private` as well, as
/// the campaign check takes it: a carrier holding `create@mail:CampaignWrite` there only places the
/// order of a prepared mail of its campaign.
#[test]
fn the_mailing_modules_carrier_places_a_campaign_mail_of_a_connection_mailbox() {
    let hook = json!({ "phase": "after", "on": "create", "type": crate::order::SEND_ORDER, "id": "p1", "op": { "op": "attach", "id": "p1", "types": { crate::order::SEND_ORDER: {} } } });
    let carrier = |private_marker: bool| {
        let mut h = Fake::new();
        h.me = "acct-massmail".into();
        h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "parts": [ { "type": MAILBOX, "attributes": { "name": "pia@example.org", "server": "postzugang", "account": "pia@example.org", "access": "davmail", "connection": "conn1", "smtpServer": "smtp.example.org" } } ] });
        h.grants.push(("p1".into(), "write@mail:Mail".into(), true));
        h.grants
            .push(("r1".into(), "create@mail:Mail".into(), false));
        h.grants
            .push(("r1".into(), crate::guard::CAMPAIGN_WRITE.into(), false));
        if private_marker {
            h.room_grants
                .push((ROOM_PRIVATE.into(), crate::guard::CAMPAIGN_WRITE.into()));
        }
        add_view(
            &h,
            "p1",
            json!({ "id": "p1", "room": "r1", "parts": [
                { "type": MAIL, "attributes": { "sendStatus": "draft", "prerendered": true, "campaign": "c1", "campaignKey": "row-1", "messageId": "n-1@example.org", "contentHash": "mailv2:abc", "archive": false, "sentCopy": false } },
                { "type": crate::order::SEND_ORDER, "attributes": {} } ],
            "content": { "filename": "mail.eml", "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
        );
        add_view(
            &h,
            "c1",
            json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": { "dispatcher": "acct-massmail" } } ], "references": { "mailbox": ["mb1"] } }),
        );
        h
    };
    let h = carrier(true);
    place_send_order(&h, &hook).unwrap();
    let ops = sys_ops(&h);
    let o = &op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"]
        [crate::order::SEND_ORDER];
    assert_eq!(o["lane"], "mb1");
    assert_eq!(o["bulk"], true);
    // without the marker anywhere the rights of a sender are asked, and it has none
    let h = carrier(false);
    assert_eq!(
        err_id(&place_send_order(&h, &hook).unwrap_err()),
        "mail.not_a_mail"
    );
    assert!(h.system_orders.borrow().is_empty());
}

/// A carrier that is not the mailing's dispatcher learns that first, before the state of the
/// mailbox (here one without an SMTP server).
#[test]
fn a_carrier_of_another_dispatcher_hears_of_the_campaign_before_the_mailbox() {
    let hook = json!({ "phase": "after", "on": "create", "type": crate::order::SEND_ORDER, "id": "p1", "op": { "op": "attach", "id": "p1", "types": { crate::order::SEND_ORDER: {} } } });
    let mut h = Fake::new();
    h.me = "acct-massmail".into();
    // a mailbox without an SMTP server
    h.views.borrow_mut()[0].1 = json!({ "id": "mb1", "room": "r1", "parts": [ { "type": MAILBOX, "attributes": { "name": "Accounting inbox", "server": "imap.example.org", "account": "acc" } } ] });
    h.grants.push(("p1".into(), "write@mail:Mail".into(), true));
    h.grants
        .push(("r1".into(), "create@mail:Mail".into(), false));
    h.grants
        .push(("r1".into(), crate::guard::CAMPAIGN_WRITE.into(), true));
    add_view(
        &h,
        "p1",
        json!({ "id": "p1", "room": "r1", "parts": [
            { "type": MAIL, "attributes": { "sendStatus": "draft", "prerendered": true, "campaign": "c1", "campaignKey": "row-1", "messageId": "n-1@example.org", "contentHash": "mailv2:abc", "archive": false, "sentCopy": false } },
            { "type": crate::order::SEND_ORDER, "attributes": {} } ],
        "content": { "filename": "mail.eml", "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
    );
    add_view(
        &h,
        "c1",
        json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": { "dispatcher": "acct-other" } } ], "references": { "mailbox": ["mb1"] } }),
    );
    assert_eq!(
        err_id(&place_send_order(&h, &hook).unwrap_err()),
        "mail.campaign_not_released"
    );
    // its own campaign: now the mailbox speaks
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "c1")
        .unwrap()
        .1["parts"][0]["attributes"]["dispatcher"] = json!("acct-massmail");
    assert_eq!(
        err_id(&place_send_order(&h, &hook).unwrap_err()),
        "mail.no_smtp"
    );
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn an_order_detached_by_others_leaves_its_outcome() {
    let hook = json!({ "phase": "after", "on": "delete", "type": crate::order::SEND_ORDER, "id": "d1", "op": { "op": "detach", "id": "d1", "type": crate::order::SEND_ORDER } });
    // a detach without an outcome is the kernel discarding the order's failure: failed, whatever
    // the last attempt was
    for last in [
        json!([ { "attempt": 5, "at": "2026-11-29T17:00:00Z", "result": "retry" } ]),
        json!([]),
    ] {
        let h = ordered_host();
        drop_part(&h, 1);
        set_d1(&h, 1, "entries", last.clone());
        on_send_order_detached(&h, &hook).unwrap();
        let ops = sys_ops(&h);
        assert_eq!(
            op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG]
                ["outcome"],
            "failed",
            "{last}"
        );
    }
    // the module's own ways wrote it already: nothing; an order still there, or another phase:
    // nothing
    for o in ["withdrawn", "sent", "failed"] {
        let h = ordered_host();
        drop_part(&h, 1);
        set_d1(&h, 1, "outcome", json!(o));
        on_send_order_detached(&h, &hook).unwrap();
        assert!(h.system_orders.borrow().is_empty(), "{o}");
    }
    let h2 = ordered_host();
    on_send_order_detached(&h2, &hook).unwrap();
    let mut before = hook.clone();
    before["phase"] = json!("before");
    on_send_order_detached(&h2, &before).unwrap();
    assert!(h2.system_orders.borrow().is_empty());
}

#[test]
fn check_sending_refuses_an_inconsistent_end_of_the_order() {
    let tx = |attached: bool| {
        let k = if attached { "attached" } else { "detached" };
        json!({ "phase": "transaction", "changed": [ { "id": "d1", "kinds": [if attached { "attach" } else { "detach" }], k: [crate::order::SEND_ORDER] } ] })
    };
    // a placed draft passes
    let h = ordered_host();
    check_sending(&h, &tx(true)).unwrap();
    // a sent mail takes no order
    set_d1(&h, 2, "outcome", json!("sent"));
    assert_eq!(
        err_id(&check_sending(&h, &tx(true)).unwrap_err()),
        "mail.already_sent"
    );
    // nor one queued for the drafts folder
    let h = ordered_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["references"]["deposit"] = json!(["dep1"]);
    add_view(
        &h,
        "dep1",
        json!({ "id": "dep1", "parts": [ { "type": DEPOSIT, "attributes": { "depositStatus": "queued" } } ] }),
    );
    assert_eq!(
        err_id(&check_sending(&h, &tx(true)).unwrap_err()),
        "mail.deposit_queued"
    );
    // a detached order leaves an outcome
    let h = ordered_host();
    drop_part(&h, 1);
    assert_eq!(
        err_id(&check_sending(&h, &tx(false)).unwrap_err()),
        "mail.send_log_missing"
    );
    set_d1(&h, 1, "outcome", json!("withdrawn"));
    check_sending(&h, &tx(false)).unwrap();
    // other types and deleted mails are not looked at
    let other = json!({ "phase": "transaction", "changed": [ { "id": "d1", "kinds": ["attach"], "attached": ["mail:Deposit"] }, { "id": "x", "deleted": true, "detached": [crate::order::SEND_ORDER] } ] });
    let h = ordered_host();
    set_d1(&h, 2, "outcome", json!("sent"));
    check_sending(&h, &other).unwrap();
}

#[test]
fn only_the_module_writes_orders_and_send_logs() {
    let h = sending_host();
    let p = |on: &str, t: &str, op: Value| json!({ "phase": "before", "on": on, "type": t, "id": "d1", "op": op });
    let so = crate::order::SEND_ORDER;
    // a sender attaches an order with resendIfUnclear at most
    check_module_only(
        &h,
        &p(
            "create",
            so,
            json!({ "op": "attach", "id": "d1", "types": { so: { "resendIfUnclear": true } } }),
        ),
    )
    .unwrap();
    check_module_only(
        &h,
        &p(
            "create",
            so,
            json!({ "op": "attach", "id": "d1", "types": { so: {} } }),
        ),
    )
    .unwrap();
    // nobody but the module detaches it: withdrawSending; an administrator neither, also with an
    // attempt begun
    let mut o = ordered_host();
    o.may = true;
    set_d1(
        &o,
        1,
        "started",
        json!({ "attempt": 1, "at": "2026-11-29T17:30:00Z" }),
    );
    let detach = p(
        "delete",
        so,
        json!({ "op": "detach", "id": "d1", "type": so }),
    );
    let e = check_module_only(&o, &detach).unwrap_err();
    assert_eq!(err_id(&e), "mail.module_only");
    assert!(e.contains("withdrawSending"), "{e}");
    o.me = "acct-admin".into();
    assert!(check_module_only(&o, &detach).is_err());
    // the kernel in its own identity (discarding a failure) passes, whatever the log says
    for log in [
        json!([]),
        json!([ { "attempt": 1, "at": "2026-11-29T17:30:00Z", "result": "sent" } ]),
    ] {
        let mut k = ordered_host();
        k.me = crate::order::KERNEL_ACCOUNT.into();
        set_d1(&k, 2, "entries", log.clone());
        check_module_only(&k, &detach).unwrap();
    }
    for bad in [
        p(
            "create",
            so,
            json!({ "op": "attach", "id": "d1", "types": { so: { "since": "2020-01-01T00:00:00Z" } } }),
        ),
        p(
            "create",
            so,
            json!({ "op": "create", "types": { MAIL: {}, so: {} } }),
        ),
        p(
            "update",
            so,
            json!({ "op": "update", "id": "d1", "types": { so: { "unclearAt": null } } }),
        ),
        p(
            "create",
            crate::order::SEND_LOG,
            json!({ "op": "attach", "id": "d1", "types": { crate::order::SEND_LOG: { "outcome": "sent" } } }),
        ),
        p(
            "update",
            crate::order::SEND_LOG,
            json!({ "op": "update", "id": "d1", "types": { crate::order::SEND_LOG: { "outcome": "sent" } } }),
        ),
        p(
            "delete",
            crate::order::SEND_LOG,
            json!({ "op": "detach", "id": "d1", "type": crate::order::SEND_LOG }),
        ),
    ] {
        assert_eq!(
            err_id(&check_module_only(&h, &bad).unwrap_err()),
            "mail.module_only",
            "{bad}"
        );
    }
    let mut s = sending_host();
    s.system = true;
    check_module_only(
        &s,
        &p(
            "update",
            so,
            json!({ "op": "update", "id": "d1", "types": { so: { "unclearAt": null } } }),
        ),
    )
    .unwrap();
    // a placed or sent mail is fixed for others
    let o = ordered_host();
    let edit = json!({ "phase": "before", "on": "update", "id": "d1", "op": { "op": "update", "types": { MAIL: { "subject": "x" } } } });
    assert!(check_mail(&o, &edit).is_err());
}

#[test]
fn upgrade_stock_turns_the_queue_of_earlier_versions_into_orders() {
    let mut h = sending_host();
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    h.grants
        .push(("mb1".into(), "write@mail:Mailbox".into(), true));
    let mail = |id: &str, a: Value| json!({ "id": id, "_version": 3, "parts": [ { "type": MAIL, "attributes": a } ], "references": { "mailbox": ["mb1"] } });
    add_view(
        &h,
        "q1",
        mail(
            "q1",
            json!({ "sendStatus": "queued", "queuedAt": "2026-11-28T10:00:00Z", "sendAttempts": 2, "inWindow": true, "retryAfter": "2026-11-29T19:00:00Z" }),
        ),
    );
    add_view(
        &h,
        "f1",
        mail(
            "f1",
            json!({ "sendStatus": "failed", "sendError": "550 no such user", "sendAttempts": 5 }),
        ),
    );
    add_view(
        &h,
        "f2",
        mail(
            "f2",
            json!({ "sendStatus": "failed", "sendError": "cancelSend" }),
        ),
    );
    add_view(
        &h,
        "c1",
        mail("c1", json!({ "sendStatus": "cancelled", "campaign": "k" })),
    );
    let mut placed = mail("p1", json!({ "sendStatus": "queued" }));
    place(&mut placed);
    placed["parts"][0]["attributes"]["sendStatus"] = json!("queued");
    add_view(&h, "p1", placed);
    h.found.borrow_mut().push((
        "sendStatus in ('queued', 'failed', 'cancelled')".into(),
        json!({ "items": [ { "id": "q1" }, { "id": "f1" }, { "id": "f2" }, { "id": "c1" }, { "id": "p1" } ], "next": "p1" }),
    ));
    let out = upgrade_stock(&h, &json!({ "limit": 5 })).unwrap();
    assert_eq!(
        out,
        json!({ "done": 4, "passed": 1, "next": "p1", "inbox": { "archiveTasks": 0, "tnef": 0, "imported": 0, "cutFailures": 0, "failed": 0, "firstFailure": null, "failedCuts": 0, "referenced": 0, "more": false, "next": null }, "flags": { "done": 0, "passed": 0, "next": null } })
    );
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 4, "one transaction per mail");
    for (o, id) in orders.iter().zip(["q1", "f1", "f2", "c1"]) {
        assert_eq!(o["expectVersions"], json!({ id: 3 }));
        assert!(o["ops"].as_array().unwrap().iter().all(|op| op["id"] == id));
    }
    let ops: Vec<Value> = orders
        .iter()
        .flat_map(|o| o["ops"].as_array().unwrap().clone())
        .collect();
    let mail_of = |id: &str| {
        ops.iter()
            .find(|o| o["op"] == "update" && o["id"] == id && o["types"].get(MAIL).is_some())
            .unwrap()["types"][MAIL]
            .clone()
    };
    assert_eq!(
        mail_of("q1"),
        json!({ "sendStatus": "draft", "queuedAt": null, "sendAttempts": null, "inWindow": null, "retryAfter": null })
    );
    let o = attach_of(&ops, "q1", crate::order::SEND_ORDER).unwrap();
    assert_eq!(o["values"]["since"], "2026-11-28T10:00:00Z");
    assert_eq!(o["values"]["lane"], "mb1");
    let log_of = |id: &str| attach_of(&ops, id, crate::order::SEND_LOG).unwrap()["values"].clone();
    assert!(log_of("q1").get("outcome").is_none());
    assert_eq!(log_of("f1")["outcome"], "failed");
    assert_eq!(log_of("f2")["outcome"], "withdrawn");
    assert_eq!(log_of("c1")["outcome"], "withdrawn");
    assert!(
        !ops.iter().any(|o| o["id"] == "p1"),
        "has its order already"
    );
    assert!(
        h.queries
            .borrow()
            .iter()
            .any(|(t, f)| t == "system:mail:Mail"
                && f["limit"] == 5
                && f["where"].as_str().unwrap().starts_with("_frozen = false"))
    );
    // only who manages mailboxes; a limit from 1 to 100
    let h = sending_host();
    assert_eq!(
        err_id(&upgrade_stock(&h, &json!({})).unwrap_err()),
        "mail.not_mailbox_admin"
    );
    let mut h = sending_host();
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    h.grants
        .push(("mb1".into(), "write@mail:Mailbox".into(), true));
    assert_eq!(
        err_id(&upgrade_stock(&h, &json!({ "limit": 101 })).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn cancel_campaign_takes_back_the_orders_of_its_mails_first() {
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, false);
    {
        let mut f = h.found.borrow_mut();
        f.insert(0, ("startedAt.exists()".into(), json!([ { "id": "o3" } ])));
        f.insert(0, ("failedAt.exists()".into(), json!([ { "id": "o2" } ])));
        f.insert(0, ("unclearAt.exists()".into(), json!([ { "id": "o5" } ])));
        f.insert(
            0,
            (
                "resentAt.exists()".into(),
                json!([ { "id": "o4", "_version": 7 } ]),
            ),
        );
        f.insert(
            0,
            (
                "resentAt.empty()".into(),
                json!([ { "id": "o1", "_version": 2 } ]),
            ),
        );
    }
    let out = cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap();
    assert_eq!(
        out,
        json!({ "cancelled": 1, "failing": 1, "started": 1, "unclear": 2, "more": true })
    );
    // an order sent again after an unclear attempt is not taken back: it waits for a person
    {
        let order = h.system_orders.borrow().last().unwrap().clone();
        let ops = order["ops"].as_array().unwrap();
        assert!(ops.iter().any(|o| o["op"] == "update"
            && o["id"] == "o4"
            && o["types"][crate::order::SEND_ORDER]["unclearAt"].is_string()));
        assert!(!ops.iter().any(|o| o["op"] == "detach" && o["id"] == "o4"));
        assert!(
            !ops.iter().any(|o| o["id"] == "o5"),
            "an unclear order stays"
        );
        assert_eq!(order["expectVersions"]["o4"], 7);
    }
    let order = h.system_orders.borrow().last().unwrap().clone();
    assert_eq!(order["expectVersions"]["o1"], 2);
    let ops = order["ops"].as_array().unwrap();
    assert!(ops.iter().any(|o| o["op"] == "update"
        && o["id"] == "o1"
        && o["types"][crate::order::SEND_LOG]["outcome"] == "withdrawn"));
    assert!(ops.iter().any(|o| o["op"] == "detach" && o["id"] == "o1"));
    assert!(
        !ops.iter().any(|o| o["id"] == "o2" || o["id"] == "o3"),
        "a failing order and a begun attempt stay"
    );
    assert!(
        ops.iter().any(|o| o["types"]
            .get(CAMPAIGN)
            .is_some_and(|c| c["cancelled"] == true)),
        "the campaign is cancelled with them: {ops:?}"
    );
    // found on mail:SendOrder, without failing orders and begun attempts, so that these never
    // stop the call
    assert!(h.queries.borrow().iter().any(|(t, f)| t == "system:mail:SendOrder"
        && f["where"]
            == "campaign = 'c1' and queueMailbox = 'mb1' and failedAt.empty() and startedAt.empty() and unclearAt.empty() and resentAt.empty()"));
    // nothing left to take back: the final answer still names what stays
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, true);
    h.found
        .borrow_mut()
        .insert(0, ("failedAt.exists()".into(), json!([ { "id": "o2" } ])));
    let out = cancel_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap();
    assert_eq!(out["failing"], 1);
    assert_eq!(out["more"], false);
}

/// The attributes a type file declares, by class: its name, the types it requires (`@requires`
/// with one type) and its attribute names.
fn declared_types(ts: &str) -> Vec<(String, Vec<String>, Vec<String>)> {
    let mut out = vec![];
    let mut decorators = String::new();
    let mut lines = ts.lines();
    while let Some(line) = lines.next() {
        let l = line.trim();
        if l.starts_with('@') {
            decorators.push_str(l);
            decorators.push(' ');
        }
        let Some(rest) = l.strip_prefix("export class ") else {
            if !l.starts_with('@') {
                decorators.clear();
            }
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let requires: Vec<String> = decorators
            .split("@requires(")
            .skip(1)
            .filter_map(|r| r.split(')').next())
            .filter(|r| !r.contains(','))
            .map(str::to_string)
            .collect();
        decorators.clear();
        let mut attrs = vec![];
        // a class on one line (`{ note?: string; }`) or up to its closing brace
        let mut body = rest
            .split_once('{')
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        if !body.contains('}') {
            for b in lines.by_ref() {
                if b.starts_with('}') {
                    break;
                }
                body.push('\n');
                body.push_str(b);
            }
        }
        // the top level of the body: without comments and without the fields of a `Struct<{ … }>`
        let mut top = String::new();
        let (mut depth, mut rest) = (0, body.as_str());
        while let Some(c) = rest.chars().next() {
            if let Some(r) = rest.strip_prefix("/*") {
                rest = r.split_once("*/").map_or("", |(_, r)| r);
                continue;
            }
            if let Some(r) = rest.strip_prefix("//") {
                rest = r.split_once('\n').map_or("", |(_, r)| r);
                top.push('\n');
                continue;
            }
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ if depth == 0 => top.push(c),
                _ => {}
            }
            rest = &rest[c.len_utf8()..];
        }
        for stmt in top.split([';', '\n']) {
            let mut t = stmt.trim();
            while let Some(r) = t.strip_prefix('@') {
                // a decorator before the attribute, with or without arguments
                let end = r.find([' ', '(']).unwrap_or(r.len());
                t = &r[end..];
                if let Some(r) = t.strip_prefix('(') {
                    t = r.split_once(')').map_or("", |(_, a)| a);
                }
                t = t.trim_start();
            }
            let n: String = t
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !n.is_empty() && t[n.len()..].trim_start_matches('?').starts_with(':') {
                attrs.push(n);
            }
        }
        out.push((name, requires, attrs));
    }
    out
}

/// The attribute names a filter expression compares or tests (`name = …`, `name.empty()`, …),
/// without string literals, named filters, `%me` and paths after a dot.
fn filter_names(expr: &str) -> Vec<String> {
    let mut plain = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in expr.chars() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '\'' {
                quoted = false;
            }
            plain.push(' ');
            continue;
        }
        if c == '\'' {
            quoted = true;
            plain.push(' ');
        } else {
            plain.push(c);
        }
    }
    let b: Vec<char> = plain.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == '_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            let prev = if s == 0 { ' ' } else { b[s - 1] };
            let rest: String = b[i..].iter().collect();
            let r = rest.trim_start();
            let used = r.starts_with('.')
                || r.starts_with("!=")
                || r.starts_with('=')
                || r.starts_with('<')
                || r.starts_with('>')
                || r.starts_with("in ");
            let word: String = b[s..i].iter().collect();
            if used
                && !matches!(prev, '.' | '@' | '%' | ':')
                && !word.starts_with('_')
                && !["and", "or", "not", "today"].contains(&word.as_str())
            {
                out.push(word);
            }
        } else {
            i += 1;
        }
    }
    out
}

/// The kernel refuses a catalog whose filter names an attribute that several attachable types of
/// the filter's type declare (`path.ambiguous`, at install); the type check of the catalog does not
/// see it. Every filter of `module.ts` names only attributes that at most one attachable type of
/// its type declares, and no query of the module's code names an attribute that several attachable
/// types of a mail declare.
#[test]
fn no_filter_names_an_attribute_that_several_attachable_types_declare() {
    let types = declared_types(include_str!("../../../i3cm/types/mail.ts"));
    // the parser reads the classes it must see
    let find = |n: &str| types.iter().find(|(t, _, _)| t == n).unwrap();
    assert_eq!(find("SendOrder").1, vec!["Mail".to_string()]);
    assert!(find("SendOrder").2.contains(&"lane".to_string()));
    assert!(find("ArchiveOrder").2.contains(&"since".to_string()));
    assert!(find("Mailbox").2.contains(&"sendWindow".to_string()));
    assert!(find("SendLog").2.contains(&"outcome".to_string()));
    assert!(
        !find("SendLog").2.contains(&"attempt".to_string()),
        "a field of a struct is no attribute"
    );
    let ambiguous = |ty: &str, name: &str| -> Vec<String> {
        types
            .iter()
            .filter(|(_, req, attrs)| {
                req.iter().any(|r| r == ty) && attrs.iter().any(|a| a == name)
            })
            .map(|(t, _, _)| t.clone())
            .collect()
    };
    // the check itself: the filter the kernel refused once
    assert!(filter_names("outcome = 'failed' and since.empty()").contains(&"since".to_string()));
    assert_eq!(ambiguous("Mail", "since").len(), 3);
    assert_eq!(
        filter_names("a = 'x.since = 1' and @mail:b and campaignRef.paused = true and %me = c"),
        vec!["a".to_string(), "campaignRef".to_string()]
    );
    let module = include_str!("../../../i3cm/module.ts");
    let mut filters = 0;
    for line in module.lines() {
        let Some((_, rest)) = line.split_once("{ type: \"mail:") else {
            continue;
        };
        let Some((ty, rest)) = rest.split_once('"') else {
            continue;
        };
        let Some((_, rest)) = rest.split_once("where: \"") else {
            continue;
        };
        let expr = rest.split('"').next().unwrap();
        filters += 1;
        for n in filter_names(expr) {
            let on = ambiguous(ty, &n);
            assert!(
                on.len() < 2,
                "the filter `{}` on mail:{ty} names `{n}`, which {on:?} declare: name an attribute of one of them",
                line.trim()
            );
        }
    }
    assert!(filters > 20, "the filters were found ({filters})");
    // the module's queries: no test or comparison of a name that several attachable types of a
    // mail declare (a query on a mail or a part of it may carry them all)
    let mut names: Vec<&String> = types.iter().flat_map(|(_, _, a)| a).collect();
    names.sort();
    names.dedup();
    let names: Vec<&String> = names
        .into_iter()
        .filter(|n| ambiguous("Mail", n).len() > 1)
        .collect();
    assert!(names.iter().any(|n| *n == "since"));
    for (m, src) in MODULE_SOURCES {
        let code = scan_code(src, true);
        for n in &names {
            for form in [
                ".empty()",
                ".exists()",
                " = '",
                " != '",
                " < '",
                " > '",
                " <= '",
                " >= '",
            ] {
                let needle = format!("{n}{form}");
                for (at, _) in code.match_indices(&needle) {
                    // part of a longer name, or a path into another object
                    let before = code[..at].chars().next_back().unwrap_or(' ');
                    assert!(
                        before.is_ascii_alphanumeric() || before == '_' || before == '.',
                        "{m}.rs: a query names `{n}`, which {:?} declare: {}",
                        ambiguous("Mail", n),
                        &code[at.saturating_sub(40)..(at + 40).min(code.len())]
                    );
                }
            }
        }
    }
}

#[test]
fn the_module_declares_the_order_types_filters_and_hooks() {
    let m = include_str!("../../../i3cm/module.ts");
    let t = include_str!("../../../i3cm/types/mail.ts");
    assert!(m.contains(
        "minKernel: \"0.13.0-beta.1\", kernelFeatures: [\"module-transactions\", \"failures\"]"
    ));
    assert!(t.contains("@ns(\"mail\") @requires(Mail) @noFreeze @retries(5) @failureContext(\"send\")\nexport class SendOrder"));
    assert!(t.contains("export class SendLog"));
    for f in [
        "needsSend: { type: \"mail:SendOrder\", where: \"failedAt.empty() and unclearAt.empty()\" }",
        "readyToSend: { type: \"mail:SendOrder\", where: \"@needsSend and not(campaignRef.paused = true) and not(campaignRef.cancelled = true)\", first: { n: 10, per: \"lane\", order: [\"bulk\", \"since\"] } }",
        "sendUnclear: { type: \"mail:SendOrder\", where: \"unclearAt.exists()\" }",
        "sendFailing: { type: \"mail:SendOrder\", where: \"failedAt.exists()\" }",
        "sendFailed: { type: \"mail:Mail\", where: \"outcome = 'failed' and lane.empty()\" }",
        "sent: { type: \"mail:Mail\", where: \"outcome = 'sent' or sendStatus = 'sent'\" }",
        "{ type: \"mail:SendOrder\", on: \"create\", phase: \"after\", op: \"placeSendOrder\" }",
        "{ type: \"mail:SendOrder\", on: \"delete\", phase: \"after\", op: \"onSendOrderDetached\" }",
        "{ type: \"mail:Mail\", phase: \"transaction\", on: [\"attach\", \"detach\"], op: \"checkSending\" }",
    ] {
        assert!(m.contains(f), "{f}");
    }
    assert_eq!(crate::order::SEND_WINDOW, 10, "the n of readyToSend");
    // the carrier reads the kernel's failure (else it never sees one hang), and so do readers
    assert!(m.contains(
        "{ sign: \"+\", art: [\"read\"], types: [\"mail:SendOrderFailure\"], room: \"mail\" },"
    ));
    assert!(m.contains("{ sign: \"+\", art: [\"read\"], types: [\"mail:SendOrderFailure\"], room: \"mail-private\" },"));
    assert!(m.contains(
        "\"mail:SendOrder\", \"mail:SendLog\", \"mail:SendOrderFailure\", \"mail:Imported\""
    ));
    // the carrier freezes a finished mail with its log, marker and the part types of other modules
    // (the orders are detached by then)
    assert_eq!(
        m.matches("art: [\"freeze\"], types: [\"*\"], room: \"mail")
            .count(),
        2
    );
    assert!(m.contains(
        "{ sign: \"+\", art: [\"create\"], types: [\"mail:SendOrder\"], room: \"mail\" }"
    ));
    assert!(m.contains("{ on: \"upgrade\", op: \"upgradeSending\" }"));
    assert!(m.contains("{ name: \"convertStock\", impersonates: [\"system\"] }"));
    assert!(m.contains("export const schedules: ScheduleDef[] = [ { op: \"convertStock\", rrule: \"FREQ=MINUTELY;INTERVAL=10\" }, { op: \"freezeReady\", rrule: \"FREQ=MINUTELY;INTERVAL=10\" } ];"));
    assert!(t.contains("begun?: Struct<{ attempt: Int; at: DateTime }>;"));
    for op in [
        "beginAttempt",
        "recordAttempt",
        "resolveUnclear",
        "withdrawSending",
        "upgradeStock",
    ] {
        assert!(
            m.contains(&format!("{{ name: \"{op}\", impersonates: [\"system\"] }}")),
            "{op}"
        );
    }
}

#[test]
fn a_failure_the_carrier_cannot_see_is_no_failure_and_one_it_sees_holds_the_order() {
    // the carrier's view decides: without the failure part the order is taken back
    let h = ordered_host();
    withdraw_sending(&h, &json!({ "id": "d1" })).unwrap();
    // with it (the carrier reads mail:SendOrderFailure) it stays, and the state says so
    let h = ordered_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": crate::order::SEND_FAILURE, "attributes": { "attempts": 5 } }));
    assert_eq!(
        err_id(&withdraw_sending(&h, &json!({ "id": "d1" })).unwrap_err()),
        "mail.failure_open"
    );
    assert_eq!(
        crate::order::sending_state(&h.get_as_system("d1").unwrap()).as_deref(),
        Some("failing")
    );
    // a late report sent while it hangs: recorded, the order stays, nothing frozen
    let out = record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent" })).unwrap();
    assert_eq!(out["state"], "sent");
    assert_eq!(out["warnings"][0]["error_id"], "mail.failure_open");
    let ops = sys_ops(&h);
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG]["outcome"],
        "sent"
    );
    assert!(
        !ops.iter()
            .any(|o| o["op"] == "detach" || o["op"] == "freeze"),
        "{ops:?}"
    );
}

#[test]
fn a_report_repeated_after_the_order_ended_is_answered() {
    // the order ended with the report sent: the drone's right at the mail went with it, its right
    // in the work room counts
    let mut h = ordered_host();
    h.deny();
    h.grants
        .push((ROOM_SMTP.into(), crate::order::REPORT_MARKER.into(), true));
    drop_part(&h, 1);
    set_d1(&h, 1, "lastAttempt", json!(1));
    set_d1(&h, 1, "outcome", json!("sent"));
    set_d1(
        &h,
        1,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T18:00:00Z", "result": "sent" } ]),
    );
    let out = record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent" })).unwrap();
    assert_eq!(out["repeated"], true);
    // failed for good: the same
    set_d1(&h, 1, "outcome", json!("failed"));
    set_d1(
        &h,
        1,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T18:00:00Z", "result": "failed" } ]),
    );
    assert_eq!(
        record_attempt(
            &h,
            &json!({ "id": "d1", "attempt": 1, "result": "failed", "final": true })
        )
        .unwrap()["repeated"],
        true
    );
    // a new attempt on it: nothing waits
    assert_eq!(
        err_id(
            &record_attempt(&h, &json!({ "id": "d1", "attempt": 2, "result": "sent" }))
                .unwrap_err()
        ),
        "mail.not_waiting"
    );
    assert!(h.system_orders.borrow().is_empty());
    // an order that still hangs needs the right at the mail
    let mut h = ordered_host();
    h.deny();
    h.grants
        .push((ROOM_SMTP.into(), crate::order::REPORT_MARKER.into(), true));
    assert_eq!(
        err_id(
            &record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent" }))
                .unwrap_err()
        ),
        "mail.not_dispatcher"
    );
    // write on orders at the work room is not the drone's marker
    let mut h = ordered_host();
    h.deny();
    h.grants
        .push((ROOM_SMTP.into(), crate::order::MAY_LOCK.into(), true));
    drop_part(&h, 1);
    assert_eq!(
        err_id(
            &record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent" }))
                .unwrap_err()
        ),
        "mail.not_dispatcher"
    );
    // without the right in the work room either: not the sending drone
    let mut h = ordered_host();
    h.deny();
    drop_part(&h, 1);
    assert_eq!(
        err_id(
            &record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent" }))
                .unwrap_err()
        ),
        "mail.not_dispatcher"
    );
}

#[test]
fn a_repeated_unclear_report_sends_again_as_the_first_time() {
    let h = ordered_host();
    set_d1(&h, 1, "resendIfUnclear", json!(true));
    set_d1(&h, 2, "lastAttempt", json!(1));
    set_d1(
        &h,
        2,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T18:00:00Z", "result": "resent" } ]),
    );
    let out = record_attempt(
        &h,
        &json!({ "id": "d1", "attempt": 1, "result": "unclear" }),
    )
    .unwrap();
    assert_eq!(out["repeated"], true);
    assert_eq!(out["resend"], true);
    assert_eq!(out["attempt"], 2);
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn the_smtp_work_room_keeps_a_mail_another_of_its_filters_holds() {
    let h = rooms_host();
    let hook = |on: &str, filter: &str| json!({ "on": on, "filter": filter, "id": "q1" });
    // a mail of an earlier queue that got an order: leaving reportable, it stays for sendWork
    let mut v = mail_in("q1", &["rA", ROOM_SMTP], Some("mbA"), Some("draft"));
    v["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": crate::order::SEND_ORDER, "attributes": { "lane": "mbA" } }));
    add_view(&h, "q1", v);
    place_work(&h, &hook("leave", "@mail:reportable")).unwrap();
    assert!(h.system_orders.borrow().is_empty());
    // the order ended: out
    h.views.borrow_mut().last_mut().unwrap().1["parts"]
        .as_array_mut()
        .unwrap()
        .pop();
    place_work(&h, &hook("leave", "@mail:sendWork")).unwrap();
    assert_eq!(
        last_sys(&h),
        json!([{ "op": "remove", "id": "q1", "room": ROOM_SMTP }])
    );
    // a mail queued by an earlier version in the window, leaving sendWork: stays for reportable
    let h = rooms_host();
    add_view(
        &h,
        "q1",
        mail_in("q1", &["rA", ROOM_SMTP], Some("mbA"), Some("queued")),
    );
    place_work(&h, &hook("leave", "@mail:sendWork")).unwrap();
    assert!(h.system_orders.borrow().is_empty());
    place_work(&h, &hook("enter", "@mail:sendWork")).unwrap();
    assert!(h.system_orders.borrow().is_empty(), "lies there already");
}

#[test]
fn the_upgrade_hook_only_reads_and_the_schedule_converts() {
    let mut h = sending_host();
    let mail = |id: &str, a: Value| json!({ "id": id, "parts": [ { "type": MAIL, "attributes": a } ], "references": { "mailbox": ["mb1"] } });
    add_view(
        &h,
        "w1",
        mail(
            "w1",
            json!({ "sendStatus": "queued", "inWindow": false, "queuedAt": "2026-11-28T10:00:00Z" }),
        ),
    );
    add_view(&h, "f1", mail("f1", json!({ "sendStatus": "failed" })));
    h.found.borrow_mut().push((
        "inWindow = false".into(),
        json!({ "items": [ { "id": "w1" }, { "id": "f1" } ], "next": "f1" }),
    ));
    h.found.borrow_mut().push((
        "sendStatus in ('queued', 'failed', 'cancelled')".into(),
        json!([ { "id": "q9" } ]),
    ));
    // the lifecycle hook writes nothing and never asks to be called again
    let out = upgrade_sending(&h, &json!({})).unwrap();
    assert_eq!(out, json!({ "pendingStock": true, "pendingUnheld": true }));
    assert!(out.get("more").is_none());
    // the flags phase alone keeps the stock pending
    let f = sending_host();
    assert_eq!(
        upgrade_sending(&f, &json!({})).unwrap(),
        json!({ "pendingStock": false, "pendingUnheld": false })
    );
    f.found.borrow_mut().push((
        "prerendered = true and (archive.empty() or sentCopy.empty())".into(),
        json!([ { "id": "p1" } ]),
    ));
    assert_eq!(
        upgrade_sending(&f, &json!({})).unwrap(),
        json!({ "pendingStock": true, "pendingUnheld": false })
    );
    assert!(h.system_orders.borrow().is_empty() && h.orders.borrow().is_empty());
    // the schedule, as the carrier: one page of the mails no drone can hold
    let e = convert_stock(&h, &json!({ "scheduled": true })).unwrap_err();
    assert_eq!(err_id(&e), "mail.module_only", "nobody else");
    assert!(h.system_orders.borrow().is_empty());
    h.system = true;
    let out = convert_stock(&h, &json!({ "scheduled": true })).unwrap();
    assert_eq!(
        out,
        json!({ "done": 2, "passed": 0, "inbox": { "archiveTasks": 0, "tnef": 0, "imported": 0, "cutFailures": 0, "failed": 0, "firstFailure": null, "failedCuts": 0, "referenced": 0, "more": false, "next": null } })
    );
    let ops = sys_ops(&h);
    assert!(attach_of(&ops, "w1", crate::order::SEND_ORDER).is_some());
    assert_eq!(
        attach_of(&ops, "f1", crate::order::SEND_LOG).unwrap()["values"]["outcome"],
        "failed"
    );
    assert!(h.queries.borrow().iter().any(|(_, f)| f["where"]
        == "_frozen = false and (sendStatus = 'failed' or (sendStatus in ('queued', 'cancelled') and inWindow = false))"
        && f["limit"] == 50
        && f.get("after").is_none()));
    // nothing left: only reads
    let mut e = sending_host();
    e.system = true;
    e.found
        .borrow_mut()
        .push(("inWindow = false".into(), json!([])));
    assert_eq!(
        convert_stock(&e, &json!({})).unwrap(),
        json!({ "done": 0, "passed": 0, "inbox": { "archiveTasks": 0, "tnef": 0, "imported": 0, "cutFailures": 0, "failed": 0, "firstFailure": null, "failedCuts": 0, "referenced": 0, "more": false, "next": null } })
    );
    assert!(e.system_orders.borrow().is_empty());
}

#[test]
fn an_order_reported_sent_is_never_sent_again() {
    // a late sent was recorded while the failure hung; the failure was then resolved otherwise
    // than by a discard and the order offered again
    let h = ordered_host();
    set_d1(&h, 2, "outcome", json!("sent"));
    set_d1(&h, 2, "lastAttempt", json!(5));
    set_d1(
        &h,
        2,
        "entries",
        json!([ { "attempt": 5, "at": "2026-11-29T17:00:00Z", "result": "sent" } ]),
    );
    assert_eq!(
        err_id(&begin_attempt(&h, &json!({ "id": "d1", "attempt": 6 })).unwrap_err()),
        "mail.not_waiting"
    );
    assert!(h.system_orders.borrow().is_empty());
    let out = send_job(&h, &json!({ "id": "d1" })).unwrap();
    assert_eq!(out["state"], "sent");
    assert_eq!(out["send"], false);
    assert!(out.get("eml").is_none(), "nothing to send");
    let ops = sys_ops(&h);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "detach" && o["type"] == crate::order::SEND_ORDER),
        "{ops:?}"
    );
    assert!(!ops.iter().any(|o| o["op"] == "freeze"), "{ops:?}");
}

#[test]
fn a_discard_settles_a_mail_reported_sent_and_names_an_unreported_attempt() {
    let hook = json!({ "phase": "after", "on": "delete", "type": crate::order::SEND_ORDER, "id": "d1", "op": { "op": "detach", "id": "d1", "type": crate::order::SEND_ORDER } });
    // reported sent while the failure hung: the kernel's detach settles it (its archive order)
    let mut h = ordered_host();
    h.me = crate::order::KERNEL_ACCOUNT.into();
    drop_part(&h, 1);
    set_d1(&h, 1, "outcome", json!("sent"));
    set_view(
        &h,
        "d1",
        &["content"],
        json!({ "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }),
    );
    on_send_order_detached(&h, &hook).unwrap();
    assert!(sys_ops(&h).iter().any(|o| o["type"] == "mail:ArchiveOrder"));
    assert!(!sys_ops(&h).iter().any(|o| o["op"] == "freeze"));
    // the module's own detach settled it in its order already: nothing
    let h = ordered_host();
    drop_part(&h, 1);
    set_d1(&h, 1, "outcome", json!("sent"));
    on_send_order_detached(&h, &hook).unwrap();
    assert!(h.system_orders.borrow().is_empty());
    // an attempt begun and never reported: failed, with an unclear entry
    let mut h = ordered_host();
    h.me = crate::order::KERNEL_ACCOUNT.into();
    drop_part(&h, 1);
    set_d1(&h, 1, "lastAttempt", json!(2));
    set_d1(
        &h,
        1,
        "begun",
        json!({ "attempt": 3, "at": "2026-11-29T17:00:00Z" }),
    );
    on_send_order_detached(&h, &hook).unwrap();
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["outcome"], "failed");
    assert_eq!(log["entries"][0]["attempt"], 3);
    assert_eq!(log["entries"][0]["result"], "unclear");
    assert_eq!(log["lastAttempt"], 3);
    // begun and reported: no entry
    let h = ordered_host();
    drop_part(&h, 1);
    set_d1(&h, 1, "lastAttempt", json!(3));
    set_d1(
        &h,
        1,
        "begun",
        json!({ "attempt": 3, "at": "2026-11-29T17:00:00Z" }),
    );
    on_send_order_detached(&h, &hook).unwrap();
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert!(log.get("entries").is_none(), "{log}");
}

#[test]
fn begin_attempt_notes_the_attempt_in_the_send_log_too() {
    let h = ordered_host();
    begin_attempt(&h, &json!({ "id": "d1", "attempt": 1 })).unwrap();
    let ops = sys_ops(&h);
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG],
        json!({ "begun": { "attempt": 1, "at": "2026-11-29T18:00:00Z" } })
    );
}

// ---------------------------------------------------------------- freezing last

/// A received mail `r1m` (imported, open) and a sent mail `s1m` (send log closed), both open.
fn open_mails_host() -> Fake {
    let h = Fake::new();
    add_view(
        &h,
        "r1m",
        json!({ "id": "r1m", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "subject": "Hi", "folder": "INBOX" } }, { "type": DOCUMENT, "attributes": { "title": "Hi" } }, { "type": "mail:Imported", "attributes": { "importedVia": "import" } } ],
            "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"], "attachments": ["a1"] } }),
    );
    add_view(
        &h,
        "a1",
        json!({ "id": "a1", "room": "r1", "parts": [ { "type": ATTACHMENT, "attributes": {} }, { "type": DOCUMENT, "attributes": { "title": "a.pdf" } } ], "references": { "mail": ["r1m"] } }),
    );
    add_view(
        &h,
        "s1m",
        json!({ "id": "s1m", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "subject": "Out", "recipients": ["bob@example.com", "eve@example.com"] } }, { "type": crate::order::SEND_LOG, "attributes": { "outcome": "sent", "bounceUntil": "2026-12-29T18:00:00Z" } } ],
            "content": { "sha256": "cd".repeat(32), "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
    );
    h
}

#[test]
fn a_received_or_sent_mail_is_the_modules_until_it_freezes_but_folder_and_flags() {
    let h = open_mails_host();
    let upd = |id: &str, t: &str, a: Value| json!({ "phase": "before", "id": id, "op": { "op": "update", "types": { t: a } } });
    for id in ["r1m", "s1m"] {
        for a in [
            json!({ "subject": "Changed" }),
            json!({ "from": "x@example.org" }),
            json!({ "archive": false }),
            json!({ "sentCopy": "ok" }),
        ] {
            assert_eq!(
                err_id(&check_mail(&h, &upd(id, MAIL, a.clone())).unwrap_err()),
                "mail.module_only",
                "{id} {a}"
            );
        }
        // where it lies on the server stays free
        check_mail(
            &h,
            &upd(
                id,
                MAIL,
                json!({ "folder": "Archive", "flags": ["\\Seen"] }),
            ),
        )
        .unwrap();
        for p in [
            json!({ "phase": "before", "on": "delete", "id": id }),
            json!({ "phase": "before", "on": "content", "id": id }),
            json!({ "phase": "before", "on": "text", "textType": "txt", "id": id }),
        ] {
            assert_eq!(
                err_id(&check_mail(&h, &p).unwrap_err()),
                "mail.module_only",
                "{p}"
            );
        }
    }
    // the document part's own attributes too; the key dms derives stays free
    assert_eq!(
        err_id(&check_mail(&h, &upd("r1m", DOCUMENT, json!({ "title": "x" }))).unwrap_err()),
        "mail.module_only"
    );
    check_mail(
        &h,
        &upd("r1m", DOCUMENT, json!({ "contentHash": "sha256:00" })),
    )
    .unwrap();
    // attachable types of other modules stay free
    check_mail(&h, &upd("r1m", "crm:Note", json!({ "text": "x" }))).unwrap();
    // its attachments are the module's
    let att = |on: &str| json!({ "phase": "before", "on": on, "id": "a1", "op": { "op": "update", "id": "a1", "types": { DOCUMENT: { "title": "x" } } } });
    for on in ["update", "delete", "content"] {
        assert_eq!(
            err_id(&check_attachment(&h, &att(on)).unwrap_err()),
            "mail.module_only",
            "{on}"
        );
    }
    // the module itself writes it
    let mut s = open_mails_host();
    s.system = true;
    check_mail(&s, &upd("r1m", MAIL, json!({ "subject": "x" }))).unwrap();
    // frozen: the kernel protects it, the hook does not ask
    let f = open_mails_host();
    set_view(&f, "r1m", &["frozen"], json!(true));
    check_mail(
        &f,
        &json!({ "phase": "before", "on": "delete", "id": "r1m" }),
    )
    .unwrap();
    // a draft is free
    let d = Fake::new();
    add_view(&d, "dr", plain_draft());
    check_mail(&d, &upd("dr", MAIL, json!({ "subject": "x" }))).unwrap();
}

#[test]
fn a_mail_of_a_campaign_is_the_mailing_modules_from_compose_on() {
    let mut h = Fake::new();
    add_view(
        &h,
        "c1m",
        json!({ "id": "c1m", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "subject": "News", "campaign": "camp-1", "sendStatus": "draft" } } ],
            "references": { "mailbox": ["mb1"], "attachments": ["ca1"] } }),
    );
    add_view(
        &h,
        "ca1",
        json!({ "id": "ca1", "room": "r1", "parts": [ { "type": ATTACHMENT, "attributes": {} } ], "references": { "mail": ["c1m"] } }),
    );
    h.grants
        .push(("c1m".into(), "create@mail:CampaignWrite".into(), false));
    let upd = |a: Value| json!({ "phase": "before", "id": "c1m", "op": { "op": "update", "types": { MAIL: a } } });
    for a in [
        json!({ "subject": "Other" }),
        json!({ "to": ["x@example.org"] }),
        json!({ "archive": true }),
        json!({ "sentCopy": "none" }),
    ] {
        assert_eq!(
            err_id(&check_mail(&h, &upd(a.clone())).unwrap_err()),
            "mail.module_only",
            "{a}"
        );
    }
    for p in [
        json!({ "phase": "before", "on": "content", "id": "c1m" }),
        json!({ "phase": "before", "on": "text", "textType": "html", "id": "c1m" }),
        json!({ "phase": "before", "on": "unlink", "end": "mailbox", "id": "c1m" }),
    ] {
        assert_eq!(
            err_id(&check_mail(&h, &p).unwrap_err()),
            "mail.module_only",
            "{p}"
        );
    }
    let att = json!({ "phase": "before", "on": "update", "id": "ca1", "op": { "op": "update", "id": "ca1", "types": { DOCUMENT: { "title": "x" } } } });
    assert_eq!(
        err_id(&check_attachment(&h, &att).unwrap_err()),
        "mail.module_only"
    );
    // deleting an unsent mail of a campaign stays allowed, with its attachments
    check_mail(
        &h,
        &json!({ "phase": "before", "on": "delete", "id": "c1m" }),
    )
    .unwrap();
    check_attachment(
        &h,
        &json!({ "phase": "before", "on": "delete", "id": "ca1" }),
    )
    .unwrap();
    // the mailing module's carrier (the marker at the mail) writes it
    h.grants
        .push(("c1m".into(), "create@mail:CampaignWrite".into(), true));
    check_mail(&h, &upd(json!({ "subject": "Other" }))).unwrap();
    check_attachment(&h, &att).unwrap();
    // sent, it is protected against everybody but the module, also against deleting
    let mut s = Fake::new();
    add_view(
        &s,
        "c2m",
        json!({ "id": "c2m", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "campaign": "camp-1", "sendStatus": "sent" } } ] }),
    );
    s.grants
        .push(("c2m".into(), "create@mail:CampaignWrite".into(), true));
    assert_eq!(
        err_id(
            &check_mail(
                &s,
                &json!({ "phase": "before", "on": "delete", "id": "c2m" })
            )
            .unwrap_err()
        ),
        "mail.module_only"
    );
}

#[test]
fn freeze_ready_freezes_each_ready_mail_in_its_own_order() {
    let mut h = open_mails_host();
    // only the schedule (the carrier) runs it
    assert_eq!(
        err_id(&freeze_ready(&h, &json!({})).unwrap_err()),
        "mail.module_only"
    );
    h.system = true;
    // their archive PDFs are made
    for m in ["r1m", "s1m"] {
        set_view(
            &h,
            m,
            &["references", "archivePdf"],
            json!([format!("p-{m}")]),
        );
    }
    // a mail with its archive order waits
    add_view(
        &h,
        "w1",
        json!({ "id": "w1", "room": "r1", "parts": [ { "type": MAIL, "attributes": {} }, { "type": "mail:Imported", "attributes": {} }, { "type": "mail:ArchiveOrder", "attributes": {} } ] }),
    );
    // a mail whose letterhead link ends first
    add_view(
        &h,
        "l1",
        json!({ "id": "l1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "sent" } } ], "references": { "letterhead": ["lh1"] } }),
    );
    // a mail in Trash whose archive PDF is wanted and not made: its archive order, no freeze
    add_view(
        &h,
        "n1",
        json!({ "id": "n1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "folder": "Trash" } }, { "type": "mail:Imported", "attributes": {} } ],
            "content": { "sha256": "ef".repeat(32), "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
    );
    h.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!([{ "id": "r1m" }, { "id": "s1m" }, { "id": "w1" }, { "id": "l1" }, { "id": "n1" }]),
    ));
    let out = freeze_ready(&h, &json!({})).unwrap();
    assert_eq!(
        out,
        json!({ "frozen": 3, "archiveOrders": 1, "failed": 0, "firstFailure": null, "more": false })
    );
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 4, "one order per mail");
    assert_eq!(orders[0], json!([{ "op": "freeze", "id": "r1m" }]));
    assert_eq!(orders[1], json!([{ "op": "freeze", "id": "s1m" }]));
    assert_eq!(orders[2].as_array().unwrap()[0]["op"], "unlink");
    assert_eq!(
        orders[2].as_array().unwrap()[1],
        json!({ "op": "freeze", "id": "l1" })
    );
    assert_eq!(orders[3][0]["op"], "attach");
    assert_eq!(orders[3][0]["type"], "mail:ArchiveOrder");
    assert_eq!(orders[3][0]["id"], "n1");
    let q = h.queries.borrow().last().unwrap().1.clone();
    assert_eq!(q["where"], "@readyToFreeze");
    assert_eq!(q["limit"], 50);
    // each mail in a transaction of its own, ended before the next one is opened
    assert_eq!(
        h.tx_log.borrow().clone(),
        [
            "begin:tx1",
            "end:tx1",
            "begin:tx2",
            "end:tx2",
            "begin:tx3",
            "end:tx3",
            "begin:tx4",
            "end:tx4"
        ]
    );
    assert_eq!(h.tx_pending.borrow().len(), 0);
    // a mail the kernel refuses (a type of another module the carrier may not freeze) is counted
    // and passed over, its transaction rolled back; the rest goes on
    let mut f = open_mails_host();
    f.system = true;
    f.refuse_ids.borrow_mut().push("r1m".into());
    f.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!([{ "id": "r1m" }, { "id": "s1m" }]),
    ));
    let out = freeze_ready(&f, &json!({})).unwrap();
    assert_eq!(out["failed"], 1, "{out}");
    assert_eq!(out["archiveOrders"], 1, "{out}");
    assert_eq!(
        out["firstFailure"],
        json!({ "mail": "r1m", "error": "rights.denied", "params": { "id": "r1m" } })
    );
    assert!(
        !f.system_orders
            .borrow()
            .iter()
            .any(|o| o.to_string().contains("\"r1m\"")),
        "nothing written for it"
    );
    assert!(f.tx_log.borrow().contains(&"rollback:tx1".to_string()));
    // a lock another holds, which no right can ask for, now passes over that mail only; as does
    // a refusal at the end of its transaction (a hook of the end)
    let mut g = open_mails_host();
    g.system = true;
    g.fail_system_order = Some(error("lock.held", "locked", json!({})));
    g.found
        .borrow_mut()
        .push(("@readyToFreeze".into(), json!([{ "id": "s1m" }])));
    let out = freeze_ready(&g, &json!({})).unwrap();
    assert_eq!(
        out,
        json!({ "frozen": 0, "archiveOrders": 0, "failed": 1, "firstFailure": { "mail": "s1m", "error": "lock.held" }, "more": false })
    );
    let mut e = open_mails_host();
    e.system = true;
    e.refuse_end_ids.borrow_mut().push("s1m".into());
    e.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!([{ "id": "s1m" }, { "id": "r1m" }]),
    ));
    let out = freeze_ready(&e, &json!({})).unwrap();
    assert_eq!(out["failed"], 1, "{out}");
    assert_eq!(out["firstFailure"]["error"], "integrity.violated");
    assert!(
        e.system_orders
            .borrow()
            .iter()
            .any(|o| o.to_string().contains("\"r1m\""))
    );
    // an end that runs into a lock is ended again, once
    let mut r = open_mails_host();
    r.system = true;
    r.end_retries.set(1);
    r.found
        .borrow_mut()
        .push(("@readyToFreeze".into(), json!([{ "id": "s1m" }])));
    let out = freeze_ready(&r, &json!({})).unwrap();
    assert_eq!(out["failed"], 0, "{out}");
    assert_eq!(r.system_orders.borrow().len(), 1);
    // with no room for another transaction the run ends there, with candidates left
    let mut b = open_mails_host();
    b.system = true;
    b.fail_system_order = Some(error("server.busy", "busy", json!({})));
    b.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!([{ "id": "s1m" }, { "id": "r1m" }]),
    ));
    let out = freeze_ready(&b, &json!({})).unwrap();
    assert_eq!(out["failed"], 0, "{out}");
    assert_eq!(out["more"], true, "{out}");
    assert_eq!(
        b.tx_log.borrow().len(),
        3,
        "one transaction, then the run stops"
    );
    // a host without transactions writes in the open order, where a refusal aborts the whole
    // request at its end, whatever the run answers
    let mut o = open_mails_host();
    o.system = true;
    o.no_tx = true;
    o.fail_system_order = Some(error("lock.held", "locked", json!({})));
    o.found
        .borrow_mut()
        .push(("@readyToFreeze".into(), json!([{ "id": "s1m" }])));
    let _ = freeze_ready(&o, &json!({}));
    assert!(o.tx_log.borrow().is_empty());
    assert_eq!(err_id(o.aborted.borrow().as_deref().unwrap()), "lock.held");
}

#[test]
fn freeze_ready_pages_past_mails_that_keep_failing() {
    // a full first page of mails the kernel refuses does not hold back the page behind it
    let mut h = Fake::new();
    h.system = true;
    let mail = |id: &str| {
        json!({ "id": id, "room": "r1", "parts": [ { "type": MAIL, "attributes": {} }, { "type": "mail:Imported", "attributes": {} } ],
            "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"], "archivePdf": ["p"] } })
    };
    let first: Vec<Value> = (0..50)
        .map(|i| json!({ "id": format!("x{i:02}") }))
        .collect();
    for i in 0..50 {
        let id = format!("x{i:02}");
        add_view(&h, &id, mail(&id));
        h.refuse_ids.borrow_mut().push(id);
    }
    add_view(&h, "y1", mail("y1"));
    add_view(&h, "y2", mail("y2"));
    // the later page first: the key of the first page stands in its text as well
    h.found.borrow_mut().push((
        "@readyToFreeze after=x49".into(),
        json!({ "items": [ { "id": "y1" }, { "id": "y2" } ], "next": null }),
    ));
    h.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!({ "items": first, "next": "x49" }),
    ));
    let out = freeze_ready(&h, &json!({})).unwrap();
    assert_eq!(out["frozen"], 2, "{out}");
    assert_eq!(out["failed"], 50);
    assert_eq!(out["more"], false);
    assert_eq!(out["firstFailure"]["mail"], "x00");
    let ops = sys_ops(&h);
    for m in ["y1", "y2"] {
        assert!(ops.contains(&json!({ "op": "freeze", "id": m })), "{m}");
    }
    // a cursor that does not move on ends the run
    let mut g = Fake::new();
    g.system = true;
    add_view(&g, "z1", mail("z1"));
    g.refuse_ids.borrow_mut().push("z1".into());
    g.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!({ "items": [ { "id": "z1" } ], "next": "z1" }),
    ));
    let out = freeze_ready(&g, &json!({})).unwrap();
    assert_eq!(
        (out["failed"].clone(), out["more"].clone()),
        (json!(2), json!(true))
    );
}

#[test]
fn a_discarded_failure_marks_the_mail_incomplete_or_drops_the_archive_pdf() {
    let hook = |t: &str, id: &str| json!({ "phase": "after", "on": "delete", "type": t, "id": id, "op": { "op": "detach", "id": id, "type": t } });
    // the module's own detach: nothing
    let h = open_mails_host();
    assert_eq!(
        on_order_detached(&h, &hook("mail:ArchiveOrder", "r1m")).unwrap(),
        json!({})
    );
    assert!(h.system_orders.borrow().is_empty());
    // the kernel's: the archive order gone, the mail freezes without its PDF
    let mut k = open_mails_host();
    k.me = crate::order::KERNEL_ACCOUNT.into();
    on_order_detached(&k, &hook("mail:ArchiveOrder", "r1m")).unwrap();
    assert_eq!(
        sys_ops(&k),
        vec![json!({ "op": "update", "id": "r1m", "types": { MAIL: { "archive": false } } })]
    );
    // a TNEF order at an attachment: the mail is incomplete and gets its archive order
    let mut t = open_mails_host();
    t.me = crate::order::KERNEL_ACCOUNT.into();
    let out = on_order_detached(&t, &hook("mail:TnefOrder", "a1")).unwrap();
    assert_eq!(out["incomplete"], "r1m");
    let ops = sys_ops(&t);
    assert_eq!(
        ops[0],
        json!({ "op": "update", "id": "r1m", "types": { "mail:Imported": { "incomplete": true, "incompleteReason": "tnef" } } })
    );
    assert!(
        ops.iter()
            .any(|o| o["op"] == "attach" && o["type"] == "mail:ArchiveOrder")
    );
    // a re-check order of a mail of earlier versions: Imported comes with the mark
    let mut r = open_mails_host();
    r.me = crate::order::KERNEL_ACCOUNT.into();
    {
        let mut v = r.views.borrow_mut();
        let m = &mut v.iter_mut().find(|(i, _)| i == "r1m").unwrap().1;
        m["parts"].as_array_mut().unwrap().pop();
    }
    on_order_detached(&r, &hook("mail:RecheckOrder", "r1m")).unwrap();
    let ops = sys_ops(&r);
    assert_eq!(ops[0]["op"], "attach");
    assert_eq!(ops[0]["type"], "mail:Imported");
    assert_eq!(ops[0]["values"]["incompleteReason"], "recheck");
    assert_eq!(ops[0]["values"]["importedVia"], "stock");
    // another order: nothing
    let mut o = open_mails_host();
    o.me = crate::order::KERNEL_ACCOUNT.into();
    assert_eq!(
        on_order_detached(&o, &hook("mail:SendOrder", "s1m")).unwrap(),
        json!({})
    );
}

#[test]
fn delivery_events_go_into_the_send_log_or_beside_a_frozen_mail() {
    let mut h = open_mails_host();
    h.grants
        .push(("s1m".into(), "create@mail:DeliveryReport".into(), true));
    h.grants
        .push(("r1m".into(), "create@mail:DeliveryReport".into(), true));
    set_view(&h, "s1m", &["_version"], json!(3));
    let out = record_delivery_event(&h, &json!({ "mail": "s1m", "kind": "bounce", "recipient": "Bob@example.com", "at": "2026-12-01T10:00:00Z", "source": "dsn" })).unwrap();
    assert_eq!(out, json!({ "mail": "s1m", "recorded": "sendLog" }));
    let u = &sys_ops(&h)[0]["types"][crate::order::SEND_LOG];
    assert_eq!(u["lastBounceAt"], "2026-12-01T10:00:00Z");
    assert_eq!(
        u["events"],
        json!([{ "kind": "bounce", "at": "2026-12-01T10:00:00Z", "recipient": "bob@example.com", "source": "dsn", "reportedBy": "acct-person" }])
    );
    assert_eq!(u["bounces"], 1);
    assert_eq!(u["bouncedRecipients"], json!(["bob@example.com"]));
    assert!(u.get("bouncedAll").is_none(), "eve has not bounced");
    // the update expects the version read
    let first = h.system_orders.borrow()[0].clone();
    assert_eq!(first["expectVersions"]["s1m"], 3, "{first}");
    // the last recipient bounces: the log is closed
    {
        let mut v = h.views.borrow_mut();
        let m = &mut v.iter_mut().find(|(i, _)| i == "s1m").unwrap().1;
        m["parts"][1]["attributes"]["events"] = json!([{ "kind": "bounce", "at": "2026-12-01T10:00:00Z", "recipient": "bob@example.com" }]);
        m["parts"][1]["attributes"]["bouncedRecipients"] = json!(["bob@example.com"]);
        m["parts"][1]["attributes"]["bounces"] = json!(1);
    }
    record_delivery_event(
        &h,
        &json!({ "mail": "s1m", "kind": "bounce", "recipient": "eve@example.com" }),
    )
    .unwrap();
    let u = &sys_ops(&h)[1]["types"][crate::order::SEND_LOG];
    assert_eq!(u["bouncedAll"], true);
    assert_eq!(u["bounces"], 2);
    // the log keeps the newest 200 events; the counters count all
    {
        let mut v = h.views.borrow_mut();
        let m = &mut v.iter_mut().find(|(i, _)| i == "s1m").unwrap().1;
        let many: Vec<Value> = (0..200)
            .map(|i| json!({ "kind": "complaint", "at": format!("2026-12-01T10:{:02}:00Z", i % 60) }))
            .collect();
        m["parts"][1]["attributes"]["events"] = json!(many);
        m["parts"][1]["attributes"]["complaints"] = json!(250);
    }
    record_delivery_event(&h, &json!({ "mail": "s1m", "kind": "complaint" })).unwrap();
    let u = &sys_ops(&h)[2]["types"][crate::order::SEND_LOG];
    assert_eq!(u["events"].as_array().unwrap().len(), 200);
    assert_eq!(u["events"][199]["kind"], "complaint");
    assert_eq!(u["events"][199]["reportedBy"], "acct-person");
    assert_eq!(u["complaints"], 251);
    // a received mail was not sent
    assert_eq!(
        err_id(
            &record_delivery_event(&h, &json!({ "mail": "r1m", "kind": "bounce" })).unwrap_err()
        ),
        "mail.not_sent"
    );
    for p in [
        json!({ "mail": "s1m", "kind": "spam" }),
        json!({ "kind": "bounce" }),
        json!({ "mail": "s1m", "kind": "bounce", "at": "yesterday" }),
    ] {
        assert_eq!(
            err_id(&record_delivery_event(&h, &p).unwrap_err()),
            "mail.bad_params",
            "{p}"
        );
    }
    // frozen: an event of its own, pointing to the mail
    let mut f = open_mails_host();
    f.grants
        .push(("s1m".into(), "create@mail:DeliveryReport".into(), true));
    set_view(&f, "s1m", &["frozen"], json!(true));
    let out = record_delivery_event(&f, &json!({ "mail": "s1m", "kind": "complaint" })).unwrap();
    assert_eq!(out["recorded"], "event");
    let ops = sys_ops(&f);
    assert_eq!(
        create(&ops, "event:s1m")["types"]["mail:DeliveryEvent"]["kind"],
        "complaint"
    );
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == "mail:DeliveryEvent.mail"
        && o["to"] == "s1m"));
    // frozen at once, with the reporting account
    assert!(ops.contains(&json!({ "op": "freeze", "id": "event:s1m" })));
    assert_eq!(
        create(&ops, "event:s1m")["types"]["mail:DeliveryEvent"]["reportedBy"],
        "acct-person"
    );
    // a frozen mail whose room cannot be told: a clear error
    let mut r = open_mails_host();
    r.grants
        .push(("s1m".into(), "create@mail:DeliveryReport".into(), true));
    set_view(&r, "s1m", &["frozen"], json!(true));
    set_view(&r, "s1m", &["room"], Value::Null);
    set_view(&r, "s1m", &["rooms"], json!([ROOM_SMTP]));
    set_view(&r, "s1m", &["references", "mailbox"], json!([]));
    assert_eq!(
        err_id(
            &record_delivery_event(&r, &json!({ "mail": "s1m", "kind": "bounce" })).unwrap_err()
        ),
        "mail.room_unknown"
    );
    // frozen meanwhile: the kernel refuses the log entry, the event is made instead
    let mut m = open_mails_host();
    m.grants
        .push(("s1m".into(), "create@mail:DeliveryReport".into(), true));
    m.fail_system_order = Some(error("object.frozen", "frozen", json!({ "id": "s1m" })));
    let e = record_delivery_event(&m, &json!({ "mail": "s1m", "kind": "bounce" }));
    // the fake refuses every order: the second (the event) fails as well, with the kernel's error
    assert_eq!(err_id(&e.unwrap_err()), "object.frozen");
    assert_eq!(m.system_orders.borrow().len(), 0);
    // only the marker right lets report: storing mails there or the mailing module's marker does not
    let mut n = open_mails_host();
    n.grants
        .push(("s1m".into(), "create@mail:DeliveryReport".into(), false));
    n.grants
        .push(("s1m".into(), "create@mail:Mail".into(), true));
    n.grants
        .push(("s1m".into(), "create@mail:CampaignWrite".into(), true));
    assert_eq!(
        err_id(
            &record_delivery_event(&n, &json!({ "mail": "s1m", "kind": "bounce" })).unwrap_err()
        ),
        "mail.not_a_mail"
    );
}

#[test]
fn a_sent_mail_waits_for_bounces_as_long_as_its_mailbox_says() {
    let h = ordered_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "mb1")
        .unwrap()
        .1["parts"][0]["attributes"]["bounceWait"] = json!(7);
    record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "sent" })).unwrap();
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["bounceUntil"], "2026-12-06T18:00:00Z");
    // the mailbox takes 1 to 365 days
    let mut a = Fake::new();
    a.may = true;
    let p = |v: Value| json!({ "phase": "before", "on": "update", "id": "mb1", "op": { "op": "update", "id": "mb1", "types": { MAILBOX: { "bounceWait": v } } } });
    for v in [json!(0), json!(366), json!("30"), json!(1.5)] {
        assert_eq!(
            err_id(&check_mailbox_room(&a, &p(v.clone())).unwrap_err()),
            "mail.bad_bounce_wait",
            "{v}"
        );
    }
    check_mailbox_room(&a, &p(json!(365))).unwrap();
    check_mailbox_room(&a, &p(json!(null))).unwrap();
}

#[test]
fn an_archive_pdf_made_elsewhere_is_attached_or_brought_along() {
    let mut h = archive_host(false);
    h.grants
        .push(("o1".into(), "create@mail:Mail".into(), true));
    let sha = crate::hash::sha256_hex(b"%PDF-1.7 archive");
    let out = attach_archive_pdf(
        &h,
        &json!({ "mail": "o1", "ticket": "pdf1", "sha256": sha }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "mail": "o1", "archivePdf": "id-pdf:o1", "existing": false })
    );
    let ops = sys_ops(&h);
    assert_eq!(create(&ops, "pdf:o1")["types"][ARCHIVE]["tool"], "import");
    assert!(ops.contains(&json!({ "op": "freeze", "id": "pdf:o1" })));
    assert!(ops.contains(&json!({ "op": "detach", "id": "o1", "type": "mail:ArchiveOrder" })));
    // the frozen mail's open PDF is filled
    let mut f = archive_host(false);
    f.grants
        .push(("m1".into(), "create@mail:Mail".into(), true));
    let out = attach_archive_pdf(
        &f,
        &json!({ "mail": "m1", "ticket": "pdf1", "sha256": sha }),
    )
    .unwrap();
    assert_eq!(out["archivePdf"], "k1");
    // another PDF than the sha256 names, not a PDF, no right
    let mut g = archive_host(false);
    g.grants
        .push(("o1".into(), "create@mail:Mail".into(), true));
    assert_eq!(
        err_id(
            &attach_archive_pdf(
                &g,
                &json!({ "mail": "o1", "ticket": "pdf1", "sha256": "00".repeat(32) })
            )
            .unwrap_err()
        ),
        "mail.content_changed"
    );
    assert_eq!(
        err_id(&attach_archive_pdf(&g, &json!({ "mail": "o1", "ticket": "txt1", "sha256": crate::hash::sha256_hex(b"hello") })).unwrap_err()),
        "mail.not_a_pdf"
    );
    assert_eq!(
        err_id(&attach_archive_pdf(&g, &json!({ "mail": "o1" })).unwrap_err()),
        "mail.bad_params"
    );
    let n = archive_host(false);
    assert_eq!(
        err_id(
            &attach_archive_pdf(
                &n,
                &json!({ "mail": "o1", "ticket": "pdf1", "sha256": sha })
            )
            .unwrap_err()
        ),
        "mail.not_importer"
    );
    assert!(n.system_orders.borrow().is_empty());
}

#[test]
fn the_upgrade_turns_archive_tasks_tnef_waits_and_open_received_mails_into_orders() {
    let mut h = Fake::new();
    h.system = true;
    // an archive task of a frozen mail, and one of an open mail
    add_view(
        &h,
        "fm",
        json!({ "id": "fm", "room": "r1", "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ], "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" } }),
    );
    add_view(
        &h,
        "k1",
        json!({ "id": "k1", "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ], "references": { "source": ["fm"] } }),
    );
    // a mail waiting for TNEF parts the way of earlier versions
    add_view(
        &h,
        "wm",
        json!({ "id": "wm", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "waitsFor": "tnef", "folder": "INBOX" } } ], "references": { "attachments": ["wt"] } }),
    );
    add_view(
        &h,
        "wt",
        json!({ "id": "wt", "rooms": ["r1", ROOM_TNEF], "parts": [ { "type": ATTACHMENT, "attributes": { "tnefTries": 2 } }, { "type": DOCUMENT, "attributes": { "title": "winmail.dat" } } ],
            "content": { "mediaType": "application/ms-tnef" }, "references": { "mail": ["wm"] } }),
    );
    // an open received mail without the marker
    add_view(
        &h,
        "om",
        json!({ "id": "om", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "folder": "INBOX" } } ], "content": { "sha256": "cd".repeat(32), "mediaType": "message/rfc822" } }),
    );
    h.found
        .borrow_mut()
        .push(("status.exists()".into(), json!([{ "id": "k1" }])));
    h.found
        .borrow_mut()
        .push(("@tnefStock".into(), json!([{ "id": "wm" }])));
    h.found
        .borrow_mut()
        .push(("@importedStock".into(), json!([{ "id": "om" }])));
    let out = crate::inbox::upgrade_inbox(&h, true, None, &crate::work::Budget::start(&h)).unwrap();
    assert_eq!(
        out,
        json!({ "archiveTasks": 1, "tnef": 1, "imported": 1, "cutFailures": 0, "failed": 0, "firstFailure": null, "failedCuts": 0, "referenced": 0, "more": false, "next": null })
    );
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 3, "each item in an order of its own");
    let task = orders[0].as_array().unwrap();
    assert_eq!(
        create(task, "pdf:k1")["types"][ARCHIVE],
        json!({ "state": "open" })
    );
    assert!(task.contains(
        &json!({ "op": "link", "reference": LINK_ARCHIVE_SOURCE, "from": "pdf:k1", "to": "fm" })
    ));
    assert!(task.contains(&json!({ "op": "delete", "id": "k1" })));
    let tnef = orders[1].as_array().unwrap();
    assert!(
        tnef.contains(
            &json!({ "op": "update", "id": "wm", "types": { MAIL: { "waitsFor": null } } })
        )
    );
    assert!(
        tnef.iter()
            .any(|o| o["op"] == "attach" && o["id"] == "wt" && o["type"] == "mail:TnefOrder")
    );
    assert!(tnef.contains(&json!({ "op": "remove", "id": "wt", "room": ROOM_TNEF })));
    assert!(
        tnef.iter()
            .any(|o| o["op"] == "attach" && o["id"] == "wm" && o["type"] == "mail:Imported")
    );
    let imported = orders[2].as_array().unwrap();
    assert_eq!(imported[0]["type"], "mail:Imported");
    assert_eq!(imported[0]["values"]["importedVia"], "stock");
    assert!(
        imported
            .iter()
            .any(|o| o["op"] == "attach" && o["id"] == "om" && o["type"] == "mail:ArchiveOrder")
    );
    // a refused item is counted and tried again next time
    let mut f = Fake::new();
    f.system = true;
    add_view(
        &f,
        "om",
        json!({ "id": "om", "room": "r1", "parts": [ { "type": MAIL, "attributes": {} } ], "content": { "sha256": "cd".repeat(32), "mediaType": "message/rfc822" } }),
    );
    f.found
        .borrow_mut()
        .push(("@importedStock".into(), json!([{ "id": "om" }])));
    // a refusal no right can ask for (a concurrent change) is counted and passed over, as a
    // refused right is
    f.fail_system_order = Some(error("version.changed", "changed", json!({})));
    let out = crate::inbox::upgrade_inbox(&f, true, None, &crate::work::Budget::start(&f)).unwrap();
    assert_eq!(out["failed"], 1, "{out}");
    assert_eq!(
        out["firstFailure"],
        json!({ "id": "om", "error": "version.changed" })
    );
    f.fail_system_order = None;
    f.next_operation();
    f.refuse_ids.borrow_mut().push("om".into());
    assert_eq!(
        crate::inbox::upgrade_inbox(&f, true, None, &crate::work::Budget::start(&f)).unwrap()["failed"],
        1
    );
    // the schedule (convertStock) leaves the open received mails to upgradeStock
    let c = Fake::new();
    c.found
        .borrow_mut()
        .push(("@importedStock".into(), json!([{ "id": "om" }])));
    let out =
        crate::inbox::upgrade_inbox(&c, false, None, &crate::work::Budget::start(&c)).unwrap();
    assert_eq!(out["imported"], 0);
    assert!(
        !c.queries
            .borrow()
            .iter()
            .any(|(_, q)| q["where"] == "@importedStock")
    );
}

/// The kernel keeps one set of local names for all orders of a module call: the upgrade writes an
/// order per task, so the archive PDF of each task needs a name of its own.
#[test]
fn the_upgrade_names_each_archive_pdf_it_creates_apart() {
    let mut h = Fake::new();
    h.system = true;
    for (m, k) in [("fm1", "k1"), ("fm2", "k2")] {
        add_view(
            &h,
            m,
            json!({ "id": m, "room": "r1", "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ], "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" } }),
        );
        add_view(
            &h,
            k,
            json!({ "id": k, "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ], "references": { "source": [m] } }),
        );
    }
    h.found.borrow_mut().push((
        "status.exists()".into(),
        json!([{ "id": "k1" }, { "id": "k2" }]),
    ));
    let out = crate::inbox::upgrade_inbox(&h, true, None, &crate::work::Budget::start(&h)).unwrap();
    assert_eq!(out["archiveTasks"], 2, "{out}");
    assert_eq!(out["failed"], 0, "{out}");
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 2);
    assert_eq!(
        create(orders[0].as_array().unwrap(), "pdf:k1")["types"][ARCHIVE],
        json!({ "state": "open" })
    );
    assert_eq!(
        create(orders[1].as_array().unwrap(), "pdf:k2")["types"][ARCHIVE],
        json!({ "state": "open" })
    );
    // the fake refuses a name used twice in one order, as the kernel does
    let e = h
        .order_as_system(&json!([
            { "op": "create", "ref": "x", "room": "r1", "types": { ARCHIVE: {} } },
            { "op": "create", "ref": "x", "room": "r1", "types": { ARCHIVE: {} } }
        ]))
        .unwrap_err();
    assert_eq!(err_id(&e), "order.duplicate_ref");
}

/// The kernel keeps the local names of the whole request; the component scopes those of every
/// order (`scope`), so another module may compose twice in one request.
#[test]
fn two_composes_in_one_request_name_their_objects_apart() {
    let one = finished_eml("", true, true);
    let two = finished_eml("", true, true).replace("n-1@example.org", "n-2@example.org");
    let h = original_host(one.as_bytes());
    h.uploads
        .as_ref()
        .unwrap()
        .borrow_mut()
        .push(("orig2".into(), two.as_bytes().to_vec()));
    compose(&h, &original_params(one.as_bytes())).unwrap();
    let mut p = original_params(two.as_bytes());
    p["original"]["ticket"] = json!("orig2");
    compose(&h, &p).unwrap();
    assert_eq!(h.system_orders.borrow().len(), 2);
}

#[test]
fn scope_names_every_local_name_of_an_order_apart_and_maps_the_answer_back() {
    use crate::scope::{scope, unscope};
    let ops = json!({ "ops": [
        { "op": "create", "ref": "m", "room": "r1", "types": { MAIL: { "subject": "m" } } },
        { "op": "create", "ref": "m_a1", "room": "r1", "types": { ATTACHMENT: {} } },
        { "op": "link", "reference": LINK_ATTACHMENT, "from": "m_a1", "to": "m" },
        { "op": "content", "id": "m", "mediaType": "message/rfc822", "filename": "m", "upload": "u1" },
        { "op": "place", "id": "m", "room": "r2" },
        { "op": "link", "reference": LINK_MAILBOX, "from": "m", "to": "mb1" }
    ], "expectVersions": { "mb1": 3 } });
    let (o, names) = scope(&ops, "t");
    assert_eq!(names, vec!["m".to_string(), "m_a1".to_string()]);
    let l = o["ops"].as_array().unwrap();
    assert_eq!(l[0]["ref"], "m~t");
    assert_eq!(l[0]["types"][MAIL]["subject"], "m", "values stay");
    assert_eq!(l[2]["from"], "m_a1~t");
    assert_eq!(l[2]["to"], "m~t");
    assert_eq!(l[3]["id"], "m~t");
    assert_eq!(l[3]["filename"], "m");
    assert_eq!(l[4]["room"], "r2");
    assert_eq!(l[5]["to"], "mb1");
    assert_eq!(o["expectVersions"], json!({ "mb1": 3 }));
    let back = unscope(
        json!({ "m~t": "id1", "m_a1~t": "id2", "conflicts": [] }),
        &names,
        "t",
    );
    assert_eq!(back, json!({ "m": "id1", "m_a1": "id2", "conflicts": [] }));
    // without creates, or without a suffix, the order is unchanged
    let plain = json!([{ "op": "freeze", "id": "m" }]);
    assert_eq!(scope(&plain, "t").0, plain);
    assert_eq!(scope(&ops, "").0, ops);
    assert_ne!(crate::scope::fresh_tag(), crate::scope::fresh_tag());
    // only fields that name objects are scoped
    let o = scope(
        &json!([
            { "op": "create", "ref": "a", "room": "r1", "types": {}, "sameRoomsAs": { "of": "a", "fallback": "r1" } },
            { "op": "create", "ref": "b", "room": "r1", "types": {}, "sameWholeAs": "a", "reference": "a", "upload": "a" },
            { "op": "freeze", "id": "b", "note": "b" }
        ]),
        "t",
    )
    .0;
    assert_eq!(
        o[0]["sameRoomsAs"],
        json!({ "of": "a~t", "fallback": "r1" })
    );
    assert_eq!(o[1]["sameWholeAs"], "a~t");
    assert_eq!(o[1]["reference"], "a", "not a name field");
    assert_eq!(o[1]["upload"], "a");
    assert_eq!(o[2]["id"], "b~t");
    assert_eq!(o[2]["note"], "b");
    // a refusal of the kernel names the local names as the code gave them
    let names = vec!["m".to_string()];
    let e = crate::scope::write_scoped(
        &json!([ { "op": "create", "ref": "m", "room": "r1", "types": {} } ]),
        |o| {
            let r = o[0]["ref"].as_str().unwrap().to_string();
            assert!(r.starts_with("m~"));
            Err(error(
                "order.duplicate_ref",
                "local reference used twice",
                json!({ "ref": r }),
            ))
        },
    )
    .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["ref"],
        "m"
    );
    // only the scoped forms of the order's own names go back; other text keeps its `~t`
    assert_eq!(crate::scope::unscope_error("m~t y", &names, "t"), "m y");
    assert_eq!(
        crate::scope::unscope_error("x~t y m~t", &names, "t"),
        "x~t y m"
    );
    // the longest name first: `m~t` inside `mm~t` is not cut short
    let two = vec!["m".to_string(), "mm".to_string()];
    assert_eq!(crate::scope::unscope_error("mm~t m~t", &two, "t"), "mm m");
}

/// Before writing an item, the carrier is asked for the right each operation needs.
#[test]
fn refused_by_carrier_asks_the_right_each_operation_needs() {
    let arts = |op: Value| -> Vec<String> {
        let h = Fake::new();
        h.refuse_ids.borrow_mut().push("x".into());
        crate::freeze::refused_by_carrier(&h, &[op])
            .unwrap()
            .map(|(_, a)| a)
            .into_iter()
            .collect()
    };
    assert_eq!(
        arts(json!({ "op": "remove", "id": "x", "room": "r" })),
        vec!["remove"]
    );
    assert_eq!(
        arts(json!({ "op": "detach", "id": "x", "type": "mail:SendOrder" })),
        vec!["delete@mail:SendOrder"]
    );
    assert_eq!(
        arts(json!({ "op": "update", "id": "x", "types": { MAIL: {} } })),
        vec![format!("write@{MAIL}")]
    );
    assert_eq!(
        arts(json!({ "op": "link", "reference": "mail:Mail.mailbox", "from": "x", "to": "y" })),
        vec!["write@mail:Mail"]
    );
    assert!(
        arts(json!({ "op": "link", "reference": "mail:Mail.mailbox", "from": "y", "to": "x" }))
            .is_empty(),
        "a lookup end is not written"
    );
    assert_eq!(
        arts(json!({ "op": "unlink", "id": "x", "end": "room", "reference": "mail:Mailbox.room" })),
        vec!["write@mail:Mailbox"]
    );
    assert_eq!(arts(json!({ "op": "content", "id": "x" })), vec!["write"]);
    assert_eq!(arts(json!({ "op": "freeze", "id": "x" })), vec!["freeze"]);
    // a `@partOf` reference writes its target too
    assert_eq!(
        arts(json!({ "op": "link", "reference": crate::LINK_ATTACHMENT, "from": "y", "to": "x" })),
        vec!["write@mail:Mail"]
    );
    assert_eq!(
        arts(
            json!({ "op": "link", "reference": "mail:LetterheadFile.letterhead", "from": "y", "to": "x" })
        ),
        vec!["write@mail:Letterhead"]
    );
    // but not when the same order creates the target
    let h = Fake::new();
    h.refuse_ids.borrow_mut().push("x".into());
    assert!(
        crate::freeze::refused_by_carrier(
            &h,
            &[
                json!({ "op": "create", "ref": "x", "room": "r", "types": {} }),
                json!({ "op": "link", "reference": crate::LINK_CARRIER, "from": "y", "to": "x" })
            ]
        )
        .unwrap()
        .is_none()
    );
    // an unlink by the holder's end asks the target it points to
    let h = Fake::new();
    add_view(
        &h,
        "y",
        json!({ "id": "y", "parts": [ { "type": crate::DEPOSIT, "attributes": {} } ], "references": { "mail": ["x"] } }),
    );
    h.refuse_ids.borrow_mut().push("x".into());
    assert_eq!(
        crate::freeze::refused_by_carrier(
            &h,
            &[json!({ "op": "unlink", "id": "y", "end": "mail", "reference": crate::LINK_DEPOSIT })]
        )
        .unwrap(),
        Some(("x".into(), "write@mail:Mail".into()))
    );
    // what the same order creates is not asked
    let h = Fake::new();
    h.refuse_ids.borrow_mut().push("x".into());
    assert!(
        crate::freeze::refused_by_carrier(
            &h,
            &[
                json!({ "op": "create", "ref": "x", "room": "r", "types": {} }),
                json!({ "op": "content", "id": "x" })
            ]
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn the_upgrade_keeps_a_task_it_cannot_place_and_passes_over_refused_ones() {
    let mut h = Fake::new();
    h.system = true;
    // a frozen mail whose room cannot be told: its task stays, counted as failed
    add_view(
        &h,
        "fa",
        json!({ "id": "fa", "rooms": [ROOM_SMTP], "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ], "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" } }),
    );
    add_view(
        &h,
        "k1",
        json!({ "id": "k1", "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ], "references": { "source": ["fa"] } }),
    );
    // a frozen mail that has an archive PDF (open or made): the task is only deleted
    add_view(
        &h,
        "fb",
        json!({ "id": "fb", "room": "r1", "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ], "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }, "references": { "archiveCopies": ["pb"] } }),
    );
    add_view(
        &h,
        "k2",
        json!({ "id": "k2", "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ], "references": { "source": ["fb"] } }),
    );
    // a task the kernel refuses (a worker of an earlier version holds it), on a full page
    add_view(
        &h,
        "k3",
        json!({ "id": "k3", "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ], "references": { "source": ["fb"] } }),
    );
    h.refuse_ids.borrow_mut().push("k3".into());
    // the page after it
    add_view(
        &h,
        "k4",
        json!({ "id": "k4", "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ], "references": { "source": ["fb"] } }),
    );
    h.found.borrow_mut().push((
        "status.exists() after=k3".into(),
        json!({ "items": [ { "id": "k4" } ], "next": null }),
    ));
    h.found.borrow_mut().push((
        "status.exists()".into(),
        json!({ "items": [ { "id": "k1" }, { "id": "k2" }, { "id": "k3" } ], "next": "k3" }),
    ));
    // a mail that waited for TNEF parts with none left to unpack: its archive order
    add_view(
        &h,
        "wn",
        json!({ "id": "wn", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "waitsFor": "tnef" } }, { "type": "mail:Imported", "attributes": {} } ], "content": { "sha256": "cd".repeat(32), "mediaType": "message/rfc822" } }),
    );
    h.found
        .borrow_mut()
        .push(("@tnefStock".into(), json!([{ "id": "wn" }])));
    // uncut mails an earlier version gave up are reported to the kernel and opened again: u1;
    // u2 whose report the kernel refuses stays given up; u3 the kernel has a failure for already
    let cut = |id: &str| {
        json!({ "id": id, "_version": 7, "room": "r1", "parts": [ { "type": MAIL, "attributes": {} },
            { "type": CUT_RECORD, "attributes": { "cutStatus": "failed", "cutError": "mail.cut_failed: boom", "cutRound": 2, "cutTries": 3 } } ] })
    };
    for id in ["u1", "u2", "u3"] {
        add_view(&h, id, cut(id));
    }
    h.found.borrow_mut().push((
        "cutStatus = 'failed'".into(),
        json!([{ "id": "u1" }, { "id": "u2" }, { "id": "u3" }]),
    ));
    h.fail_answers.borrow_mut().extend([
        Ok(json!({ "counted": true, "failed": true })),
        Err(error("rights.denied", "refused", json!({}))),
        Err(error("failure.open", "a failure hangs", json!({}))),
    ]);
    let out = crate::inbox::upgrade_inbox(&h, true, None, &crate::work::Budget::start(&h)).unwrap();
    assert_eq!(out["archiveTasks"], 2, "{out}");
    assert_eq!(out["failed"], 3);
    assert_eq!(out["firstFailure"]["id"], "k3");
    assert_eq!(out["failedCuts"], 1);
    assert_eq!(out["cutFailures"], 2);
    assert_eq!(out["more"], false);
    assert_eq!(out["tnef"], 1);
    let reported = h.failures.borrow().clone();
    assert_eq!(reported.len(), 3);
    assert_eq!(reported[0].0, "u1");
    assert_eq!(reported[0].1["type"], CUT_RECORD);
    assert_eq!(reported[0].1["final"], true);
    assert_eq!(reported[0].1["message"], "mail.cut_failed: boom");
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 5);
    // the record is opened against the version `fail` left: u1 was reported (a new version),
    // u3 had its failure already
    for (o, id, v) in [(&orders[3], "u1", 8), (&orders[4], "u3", 7)] {
        assert_eq!(o["expectVersions"][id], v);
        let op = &o["ops"][0];
        assert_eq!(op["id"], id);
        assert_eq!(op["types"][CUT_RECORD]["cutStatus"], Value::Null);
        assert_eq!(op["types"][CUT_RECORD]["cutRound"], 3);
    }
    assert!(!sys_ops(&h).iter().any(|o| o["id"] == "u2"));
    assert_eq!(orders[0], json!([{ "op": "delete", "id": "k2" }]));
    assert_eq!(orders[1], json!([{ "op": "delete", "id": "k4" }]));
    assert!(
        orders[2]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["op"] == "attach" && o["id"] == "wn" && o["type"] == "mail:ArchiveOrder")
    );
    assert!(!sys_ops(&h).iter().any(|o| o["id"] == "k1"));
}

#[test]
fn a_recheck_order_at_an_open_mail_is_reported_on_the_mail() {
    let mut h = Fake::with_uploads(&[]);
    h.may = true;
    add_view(
        &h,
        "o1",
        json!({ "id": "o1", "_version": 4, "room": "r1", "parts": [ { "type": MAIL, "attributes": { "contentHash": "mailv2:ab" } }, { "type": "mail:Imported", "attributes": {} }, { "type": "mail:RecheckOrder", "attributes": {} } ],
            "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
    );
    let job = recheck_job(&h, &json!({ "id": "o1" })).unwrap();
    assert_eq!(job["inputs"][0]["object"], "o1");
    let out = recheck_mail(
        &h,
        &json!({ "id": "o1", "sha256": "ab".repeat(32), "idempotencyKey": "k-1", "matches": true }),
    )
    .unwrap();
    assert_eq!(out["status"], "matches");
    let so = h.system_orders.borrow().clone();
    assert_eq!(so[0]["expectVersions"]["o1"], 4);
    let ops = so[0]["ops"].as_array().unwrap();
    assert!(ops.contains(&json!({ "op": "detach", "id": "o1", "type": "mail:RecheckOrder" })));
    assert!(
        ops.iter()
            .any(|o| o["op"] == "attach" && o["type"] == "mail:ArchiveOrder")
    );
    // not the cutting drone
    let mut n = Fake::with_uploads(&[]);
    n.may = false;
    n.views = h.views.clone();
    assert_eq!(
        err_id(&recheck_job(&n, &json!({ "id": "o1" })).unwrap_err()),
        "mail.not_cutter"
    );
    // an original changed meanwhile
    assert_eq!(
        err_id(&recheck_mail(&h, &json!({ "id": "o1", "sha256": "cd".repeat(32), "idempotencyKey": "k-2", "matches": true })).unwrap_err()),
        "mail.content_changed"
    );
}

#[test]
fn the_new_processing_types_and_markers_are_the_modules() {
    let h = Fake::new();
    let p = |on: &str, t: &str| json!({ "phase": "before", "on": on, "type": t, "id": "x1" });
    for t in [
        "mail:Imported",
        "mail:TnefOrder",
        "mail:ArchiveOrder",
        "mail:RecheckOrder",
        "mail:DeliveryEvent",
        "mail:CampaignWrite",
        "mail:ArchivePdf",
    ] {
        for on in ["create", "update", "delete"] {
            assert_eq!(
                err_id(&check_module_only(&h, &p(on, t)).unwrap_err()),
                "mail.module_only",
                "{on} {t}"
            );
        }
    }
    // the kernel (a discard, its failures) writes the orders and the processing results
    let mut k = Fake::new();
    k.me = crate::order::KERNEL_ACCOUNT.into();
    for t in [
        "mail:TnefOrder",
        "mail:ArchiveOrder",
        "mail:RecheckOrder",
        "mail:CutRecord",
        "mail:ArchivePdf",
        "mail:Recheck",
    ] {
        check_module_only(&k, &p("delete", t)).unwrap();
    }
    assert_eq!(
        err_id(&check_module_only(&k, &p("create", "mail:Imported")).unwrap_err()),
        "mail.module_only"
    );
    // the module's carrier writes all of them
    let mut s = Fake::new();
    s.system = true;
    check_module_only(&s, &p("create", "mail:Imported")).unwrap();
    // the catalog hooks them
    let m = include_str!("../../../i3cm/module.ts");
    for t in [
        "mail:Imported",
        "mail:TnefOrder",
        "mail:ArchiveOrder",
        "mail:RecheckOrder",
        "mail:DeliveryEvent",
    ] {
        for on in ["create", "update", "delete"] {
            assert!(
                m.contains(&format!(
                    "{{ type: \"{t}\", on: \"{on}\", phase: \"before\", op: \"checkModuleOnly\" }}"
                )),
                "{t} {on}"
            );
        }
    }
    for t in [
        "mail:TnefOrder",
        "mail:ArchiveOrder",
        "mail:RecheckOrder",
        "mail:CutRecord",
    ] {
        assert!(
            m.contains(&format!(
                "{{ type: \"{t}\", on: \"delete\", phase: \"after\", op: \"onOrderDetached\" }}"
            )),
            "{t}"
        );
    }
    assert!(m.contains("{ name: \"freezeReady\", impersonates: [\"system\"] }"));
}

#[test]
fn an_uncut_import_names_the_archive_pdf_it_brought() {
    let h = Fake::with_uploads(&[("pdf9", b"%PDF-1.7 brought")]);
    let sha = crate::hash::sha256_hex(b"%PDF-1.7 brought");
    let out = import(
        &h,
        &json!({ "mailbox": "mb1", "upload": "huge", "archivePdf": { "ticket": "pdf9", "sha256": sha } }),
    )
    .unwrap();
    assert_eq!(out["cut"], "pending", "{out}");
    assert!(out["archivePdf"].is_string(), "{out}");
    assert!(
        sys_ops(&h).iter().any(|o| o["op"] == "freeze"
            && o["id"].as_str().is_some_and(|i| i.starts_with("pdf:"))),
        "the PDF is stored at once"
    );
    // without one, none is named
    let h = Fake::with_uploads(&[]);
    let out = import(&h, &json!({ "mailbox": "mb1", "upload": "huge" })).unwrap();
    assert!(out.get("archivePdf").is_none(), "{out}");
}

#[test]
fn an_import_may_bring_the_archive_pdf_of_the_mail() {
    let h = Fake::with_uploads(&[("pdf9", b"%PDF-1.7 brought")]);
    let sha = crate::hash::sha256_hex(b"%PDF-1.7 brought");
    let out = import(
        &h,
        &json!({ "mailbox": "mb1", "base64": b64(PLAIN_MAIL), "archivePdf": { "ticket": "pdf9", "sha256": sha } }),
    )
    .unwrap();
    assert_eq!(out["archivePdf"], "id-pdf:id-m");
    assert!(out["waiting"].is_null());
    let last = h.system_orders.borrow().last().cloned().unwrap();
    let ops = last.as_array().unwrap();
    assert_eq!(create(ops, "pdf:id-m")["room"], "r1");
    assert!(ops.contains(
        &json!({ "op": "link", "reference": LINK_ARCHIVE_SOURCE, "from": "pdf:id-m", "to": "id-m" })
    ));
    assert!(ops.contains(&json!({ "op": "freeze", "id": "pdf:id-m" })));
    assert!(
        !ops.iter().any(|o| o["type"] == "mail:ArchiveOrder"),
        "no order when a PDF comes along"
    );
    // a ticket without its hash, or another PDF, is refused before anything is settled
    let g = Fake::with_uploads(&[("pdf9", b"%PDF-1.7 brought")]);
    assert_eq!(
        err_id(&import(&g, &json!({ "mailbox": "mb1", "base64": b64(PLAIN_MAIL), "archivePdf": { "ticket": "pdf9" } })).unwrap_err()),
        "mail.bad_params"
    );
    assert_eq!(
        err_id(&import(&Fake::with_uploads(&[("pdf9", b"%PDF-1.7 brought")]), &json!({ "mailbox": "mb1", "base64": b64(PLAIN_MAIL), "archivePdf": { "ticket": "pdf9", "sha256": "00".repeat(32) } })).unwrap_err()),
        "mail.content_changed"
    );
}

#[test]
fn a_final_send_job_refusal_names_the_attempt_to_report_failed_without_begin() {
    let h = ordered_host();
    for k in ["to", "cc", "bcc"] {
        set_d1(&h, 0, k, json!([]));
    }
    let e = send_job(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.no_recipient");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["params"]["attempt"], 1);
    assert_eq!(v["params"]["final"], true);
    assert!(
        h.system_orders.borrow().is_empty(),
        "sendJob writes nothing"
    );
    // reported under that number, no beginAttempt before it
    let out = record_attempt(
        &h,
        &json!({ "id": "d1", "attempt": 1, "result": "failed", "final": true, "errorId": "mail.no_recipient" }),
    )
    .unwrap();
    assert_eq!(out["state"], "failed");
    let ops = sys_ops(&h);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "detach" && o["type"] == crate::order::SEND_ORDER)
    );
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG]["outcome"],
        "failed"
    );
    // a refusal that is not final names no attempt: the drone releases its lock
    let mut r = ordered_host();
    r.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][1]["attributes"]["unclearAt"] = json!("2026-11-29T17:00:00Z");
    r.may = true;
    let e: Value =
        serde_json::from_str(&send_job(&r, &json!({ "id": "d1" })).unwrap_err()).unwrap();
    assert!(e["params"].get("final").is_none());
}

#[test]
fn a_sent_report_for_the_unclear_attempt_counts_the_mail_as_sent() {
    let unclear = || {
        let h = ordered_host();
        set_d1(&h, 1, "unclearAt", json!("2026-11-29T17:00:00Z"));
        set_d1(&h, 2, "outcome", json!("unclear"));
        set_d1(&h, 2, "lastAttempt", json!(2));
        set_d1(
            &h,
            2,
            "entries",
            json!([ { "attempt": 2, "at": "2026-11-29T17:00:00Z", "result": "unclear" } ]),
        );
        h
    };
    let h = unclear();
    let out = record_attempt(
        &h,
        &json!({ "id": "d1", "attempt": 2, "result": "sent", "serverAnswer": "250 ok" }),
    )
    .unwrap();
    assert_eq!(out["state"], "sent");
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["outcome"], "sent");
    assert!(log["bounceUntil"].is_string());
    assert!(
        ops.iter()
            .any(|o| o["op"] == "detach" && o["type"] == crate::order::SEND_ORDER)
    );
    // another attempt than the unclear one is stale; other results for it as before
    let g = unclear();
    assert_eq!(
        err_id(
            &record_attempt(&g, &json!({ "id": "d1", "attempt": 1, "result": "sent" }))
                .unwrap_err()
        ),
        "mail.stale_attempt"
    );
    assert_eq!(
        record_attempt(
            &g,
            &json!({ "id": "d1", "attempt": 2, "result": "unclear" })
        )
        .unwrap()["repeated"],
        true
    );
    assert!(g.system_orders.borrow().is_empty());
}

// ---------------------------------------------------------------- review round: probes, attempts, guards

#[test]
fn delete_campaign_probe_only_looks() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1", "probe": true });
    // no campaign: nothing to delete, no error
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    assert_eq!(
        delete_campaign(&h, &params).unwrap(),
        json!({ "probe": true, "allowed": true, "campaign": null, "mailing": "c1", "mailbox": "mb1", "releasable": 0, "open": 0, "sent": 0, "failed": 0, "more": false, "until": null, "unlinkable": 0, "unlinkMore": false, "deletable": false })
    );
    // open mails and cancelled ones of the window: told, nothing written, no error
    campaign_found(&h, false, true);
    let open = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false";
    let release = "sendStatus = 'cancelled' and (inWindow.empty() or inWindow = true)";
    h.found.borrow_mut().insert(
        0,
        (
            release.into(),
            json!({ "items": [ { "id": "q1", "_version": 5 } ], "next": null }),
        ),
    );
    h.found.borrow_mut().push((
        open.into(),
        json!({ "items": [ { "id": "s1" }, { "id": "x1" } ], "next": "x1" }),
    ));
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["probe"], true);
    assert_eq!(out["deletable"], false, "more open mails than counted");
    assert_eq!(out["campaign"], "camp1");
    assert_eq!(out["releasable"], 1);
    assert_eq!(out["open"], 2);
    assert_eq!(out["more"], true);
    assert_eq!(out["deletable"], false);
    assert!(h.system_orders.borrow().is_empty());
    // nothing left: deletable, still nothing written
    h.found
        .borrow_mut()
        .retain(|(k, _)| k != open && k != release);
    h.found.borrow_mut().push((open.into(), json!([])));
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["deletable"], true);
    assert_eq!(out["allowed"], true);
    assert!(h.system_orders.borrow().is_empty());
    // a probe that is no boolean is refused; the rights are asked as for a call
    let mut p = params.clone();
    p["probe"] = json!("yes");
    assert_eq!(
        err_id(&delete_campaign(&h, &p).unwrap_err()),
        "mail.bad_params"
    );
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-other");
    let out = delete_campaign(&d, &params).unwrap();
    assert_eq!(out["allowed"], false);
    assert_eq!(out["reason"], "mail.not_campaign_dispatcher");
}

/// A probe never fails on a missing right or on what it cannot read: the refusal comes back as
/// data, since a failed module call aborts the whole request of the module that probes. Only a
/// parameter error stays an error, and the call without `probe` is refused as before.
#[test]
fn delete_campaign_probe_answers_refusals_as_data() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1", "probe": true });
    // allowed: the dispatcher
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["probe"], true);
    assert_eq!(out["allowed"], true);
    assert!(out.get("reason").is_none());
    // neither dispatcher nor sender nor carrier (no CampaignWrite, no SendRight)
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-other");
    let out = delete_campaign(&d, &params).unwrap();
    assert_eq!(
        out,
        json!({ "probe": true, "allowed": false, "reason": "mail.not_campaign_dispatcher", "mailing": "c1", "mailbox": "mb1",
            "hint": "only the dispatcher of a mailing, or anyone who may send from the mailbox (profile sender), steers its campaign" })
    );
    assert!(d.system_orders.borrow().is_empty());
    let mut call = params.clone();
    call["probe"] = json!(false);
    assert_eq!(
        err_id(&delete_campaign(&d, &call).unwrap_err()),
        "mail.not_campaign_dispatcher"
    );
    // no right to create mails in the mailbox's room
    let mut n = sending_host();
    n.grants
        .push(("r1".into(), "create@mail:Mail".into(), false));
    mailing_of(&n, "approved", "acct-person");
    let out = delete_campaign(&n, &params).unwrap();
    assert_eq!(out["allowed"], false);
    assert_eq!(out["reason"], "mail.not_sender");
    // a mailing the caller cannot read: it is no dispatcher's mailing, nor the carrier's
    let mut u = drafter_host();
    mailing_of(&u, "approved", "acct-person");
    u.hidden.push("c1".into());
    u.grants
        .push(("r1".into(), crate::guard::CAMPAIGN_WRITE.into(), true));
    let out = delete_campaign(&u, &params).unwrap();
    assert_eq!(out["allowed"], false);
    assert_eq!(out["reason"], "mail.not_campaign_dispatcher");
    assert_eq!(out["mailing"], "c1");
    assert!(u.system_orders.borrow().is_empty());
    // a mailbox it cannot read
    let out = delete_campaign(
        &h,
        &json!({ "mailbox": "mb-unknown", "campaign": "c1", "probe": true }),
    )
    .unwrap();
    assert_eq!(out["allowed"], false);
    assert_eq!(out["reason"], "mail.not_a_mailbox");
    assert_eq!(out["mailbox"], "mb-unknown");
    // parameter errors still fail the probe
    for p in [
        json!({ "campaign": "c1", "probe": true }),
        json!({ "mailbox": "mb1", "probe": true }),
        json!({ "mailbox": "mb1", "campaign": "c1", "probe": 1 }),
    ] {
        assert_eq!(
            err_id(&delete_campaign(&h, &p).unwrap_err()),
            "mail.bad_params",
            "{p}"
        );
    }
}

/// Only the refusals of the probe come back as data: a kernel or host failure on the way (here
/// reading the caller's account, or the carrier's query of the campaign) fails the probe as it
/// fails a call. A refused answer names the ids trimmed, as an allowed one does.
#[test]
fn delete_campaign_probe_fails_on_host_errors() {
    struct Failing {
        inner: Fake,
        me: Option<String>,
        query: Option<String>,
    }
    impl Host for Failing {
        fn get(&self, id: &str) -> Result<Value, String> {
            self.inner.get(id)
        }
        fn get_as_system(&self, id: &str) -> Result<Value, String> {
            self.inner.get_as_system(id)
        }
        fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.inner.query(t, f)
        }
        fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
            match &self.query {
                Some(e) => Err(e.clone()),
                None => self.inner.query_as_system(t, f),
            }
        }
        fn may(&self, id: &str, art: &str) -> Result<bool, String> {
            self.inner.may(id, art)
        }
        fn me(&self) -> Result<String, String> {
            match &self.me {
                Some(e) => Err(e.clone()),
                None => self.inner.me(),
            }
        }
        fn rooms(&self) -> Result<Value, String> {
            self.inner.rooms()
        }
        fn order(&self, o: &Value) -> Result<Value, String> {
            self.inner.order(o)
        }
        fn order_as_system(&self, o: &Value) -> Result<Value, String> {
            self.inner.order_as_system(o)
        }
    }
    let params = json!({ "mailbox": "mb1", "campaign": "c1", "probe": true });
    let host = |me: Option<String>, query: Option<String>| {
        let inner = rendering_host();
        mailing_of(&inner, "approved", "acct-person");
        Failing { inner, me, query }
    };
    // the delegating host answers as the fake does
    assert_eq!(
        delete_campaign(&host(None, None), &params).unwrap()["allowed"],
        true
    );
    // a failure that is no JSON error passes through unchanged
    let h = host(Some("impersonation denied".into()), None);
    assert_eq!(
        delete_campaign(&h, &params).unwrap_err(),
        "impersonation denied"
    );
    // a kernel error of the carrier's query passes through unchanged
    let kernel = error(
        "query.failed",
        "the query failed",
        json!({ "hint": "try again" }),
    );
    let h = host(None, Some(kernel.clone()));
    assert_eq!(delete_campaign(&h, &params).unwrap_err(), kernel);
    assert!(h.inner.system_orders.borrow().is_empty());
    // a refusal names the ids trimmed
    let d = drafter_host();
    mailing_of(&d, "approved", "acct-other");
    let out = delete_campaign(
        &d,
        &json!({ "mailbox": " mb1 ", "campaign": " c1 ", "probe": true }),
    )
    .unwrap();
    assert_eq!(out["allowed"], false);
    assert_eq!(out["reason"], "mail.not_campaign_dispatcher");
    assert_eq!(out["mailing"], "c1");
    assert_eq!(out["mailbox"], "mb1");
}

#[test]
fn an_order_sends_again_at_once_only_once() {
    // the first unclear attempt: sent again, and the order notes it
    let h = ordered_host();
    set_d1(&h, 1, "resendIfUnclear", json!(true));
    let out = record_attempt(
        &h,
        &json!({ "id": "d1", "attempt": 1, "result": "unclear" }),
    )
    .unwrap();
    assert_eq!(out["resend"], true);
    let ops = sys_ops(&h);
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"][crate::order::SEND_ORDER],
        json!({ "started": null, "startedAt": null, "resentAt": "2026-11-29T18:00:00Z" })
    );
    // a second unclear attempt of the same order waits for a person
    let g = ordered_host();
    set_d1(&g, 1, "resendIfUnclear", json!(true));
    set_d1(&g, 1, "resentAt", json!("2026-11-29T17:00:00Z"));
    set_d1(&g, 2, "lastAttempt", json!(1));
    set_d1(
        &g,
        2,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T17:00:00Z", "result": "resent" } ]),
    );
    let out = record_attempt(
        &g,
        &json!({ "id": "d1", "attempt": 2, "result": "unclear" }),
    )
    .unwrap();
    assert_eq!(out["state"], "unclear");
    assert!(out.get("resend").is_none());
    let ops = sys_ops(&g);
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"][crate::order::SEND_ORDER]
            ["unclearAt"],
        "2026-11-29T18:00:00Z"
    );
    assert!(!ops.iter().any(|o| o["op"] == "detach"), "the order stays");
}

#[test]
fn an_attempt_that_never_handed_the_mail_over_is_not_counted() {
    let h = ordered_host();
    set_d1(
        &h,
        1,
        "started",
        json!({ "attempt": 1, "at": "2026-11-29T17:59:00Z" }),
    );
    set_d1(
        &h,
        2,
        "begun",
        json!({ "attempt": 1, "at": "2026-11-29T17:59:00Z" }),
    );
    let out = record_attempt(&h, &json!({ "id": "d1", "attempt": 1, "result": "not_sent", "errorId": "setup.login", "message": "authentication failed" })).unwrap();
    assert_eq!(out["state"], "waiting");
    let ops = sys_ops(&h);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["begun"], Value::Null);
    assert_eq!(log["entries"][0]["result"], "not_sent");
    assert_eq!(log["entries"][0]["errorId"], "setup.login");
    assert!(log.get("outcome").is_none());
    assert_eq!(
        op_of(&ops, "update", crate::order::SEND_ORDER).unwrap()["types"][crate::order::SEND_ORDER],
        json!({ "started": null, "startedAt": null })
    );
    assert!(!ops.iter().any(|o| o["op"] == "detach"), "the order waits");
    // only for errors before the mail was handed over
    for p in [
        json!({ "id": "d1", "attempt": 1, "result": "not_sent" }),
        json!({ "id": "d1", "attempt": 1, "result": "not_sent", "errorId": "smtp.temporary" }),
    ] {
        assert_eq!(
            err_id(&record_attempt(&ordered_host(), &p).unwrap_err()),
            "mail.bad_params",
            "{p}"
        );
    }
    // the number is used up; the same report again is recognised
    assert_eq!(log["lastAttempt"], 1);
    let g = ordered_host();
    set_d1(&g, 2, "lastAttempt", json!(1));
    set_d1(
        &g,
        2,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T18:00:00Z", "result": "not_sent", "errorId": "setup.login" } ]),
    );
    assert_eq!(
        record_attempt(
            &g,
            &json!({ "id": "d1", "attempt": 1, "result": "not_sent", "errorId": "setup.login" })
        )
        .unwrap()["repeated"],
        true
    );
    // the next not_sent (a new number) replaces the entry and counts the repeats
    let g = ordered_host();
    set_d1(&g, 2, "lastAttempt", json!(1));
    set_d1(
        &g,
        2,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T17:00:00Z", "result": "not_sent", "errorId": "setup.login", "repeats": 2 } ]),
    );
    record_attempt(
        &g,
        &json!({ "id": "d1", "attempt": 2, "result": "not_sent", "errorId": "setup.connect" }),
    )
    .unwrap();
    let ops = sys_ops(&g);
    let log =
        &op_of(&ops, "update", crate::order::SEND_LOG).unwrap()["types"][crate::order::SEND_LOG];
    assert_eq!(log["entries"].as_array().unwrap().len(), 1);
    assert_eq!(log["entries"][0]["repeats"], 3);
    assert_eq!(log["entries"][0]["errorId"], "setup.connect");
    assert_eq!(log["entries"][0]["attempt"], 2);
    assert_eq!(log["lastAttempt"], 2);
    // after 20 repeats the drone reports the attempt to the kernel instead
    let k = ordered_host();
    set_d1(&k, 2, "lastAttempt", json!(1));
    set_d1(
        &k,
        2,
        "entries",
        json!([ { "attempt": 1, "at": "2026-11-29T17:00:00Z", "result": "not_sent", "errorId": "setup.login", "repeats": crate::order::NOT_SENT_REPEATS } ]),
    );
    let e = record_attempt(
        &k,
        &json!({ "id": "d1", "attempt": 2, "result": "not_sent", "errorId": "setup.login" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.report_to_kernel");
    assert_eq!(err_status(&e), 409);
    assert!(k.system_orders.borrow().is_empty());
}

#[test]
fn part_types_of_other_modules_stay_free_on_a_protected_attachment() {
    let h = open_mails_host();
    let upd = |t: &str, a: Value| json!({ "phase": "before", "on": "update", "id": "a1", "op": { "op": "update", "id": "a1", "types": { t: a } } });
    // the attachment's own attributes are the module's
    for (t, a) in [
        (ATTACHMENT, json!({ "inline": true })),
        (DOCUMENT, json!({ "title": "other.pdf" })),
    ] {
        assert_eq!(
            err_id(&check_attachment(&h, &upd(t, a.clone())).unwrap_err()),
            "mail.module_only",
            "{t} {a}"
        );
    }
    // the key dms derives from the content, and part types of other modules, stay free
    check_attachment(&h, &upd(DOCUMENT, json!({ "contentHash": "sha256:ab" }))).unwrap();
    check_attachment(&h, &upd("other:Note", json!({ "text": "seen" }))).unwrap();
    // mixed: refused
    let mixed = json!({ "phase": "before", "on": "update", "id": "a1", "op": { "op": "update", "id": "a1", "types": { "other:Note": { "text": "x" }, DOCUMENT: { "title": "y" } } } });
    assert_eq!(
        err_id(&check_attachment(&h, &mixed).unwrap_err()),
        "mail.module_only"
    );
}

#[test]
fn the_catalog_freezes_every_folder_and_open_sent_mails_of_earlier_versions() {
    let m = include_str!("../../../i3cm/module.ts");
    let t = include_str!("../../../i3cm/types/mail.ts");
    let decl = m
        .lines()
        .find(|l| l.trim_start().starts_with("readyToFreeze:"))
        .unwrap();
    assert!(
        !decl.contains("Trash") && !decl.contains("Drafts"),
        "{decl}"
    );
    assert!(decl.contains("bounceUntil.empty() or bounceUntil <= now()"));
    assert!(!m.contains("stockToFreeze"));
    assert!(!t.contains("recheckKey"));
    // delivery events freeze when they are made; reporting needs the marker of its own
    assert!(t.contains("@ns(\"mail\") @notClonable\nexport class DeliveryEvent"));
    assert!(t.contains("export class DeliveryReport"));
    assert!(m.contains("{ type: \"mail:DeliveryReport\", on: \"create\", phase: \"before\", op: \"checkModuleOnly\" }"));
    assert!(m.contains(
        "{ sign: \"+\", art: [\"create\"], types: [\"mail:DeliveryReport\"], room: \"mail\" }"
    ));
    assert!(m.contains("{ name: \"deliveryReporter\", rights: ["));
    // the not counted attempt and the resend once
    assert!(t.contains("\"resent\" | \"not_sent\""));
    assert!(t.contains("resentAt?: DateTime;"));
}

/// A finished message from the mailbox of `sending_host`, with `extra` header lines in front.
fn finished_eml(extra: &str, date: bool, message_id: bool) -> String {
    let mut s = String::from(extra);
    s.push_str("From: Club <office@example.org>\r\nTo: Bob <bob@Example.com>\r\nCc: carol@example.com\r\nSubject: News\r\n");
    if date {
        s.push_str("Date: Tue, 1 Dec 2026 10:00:00 +0000\r\n");
    }
    if message_id {
        s.push_str("Message-ID: <n-1@example.org>\r\n");
    }
    s.push_str("MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello Bob\r\n--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"offer.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQgb2ZmZXI=\r\n--b--\r\n");
    s
}

/// A host whose caller may create mails in the mailbox's room, with the original uploaded as
/// `orig`.
fn original_host(eml: &[u8]) -> Fake {
    let h = rendering_host();
    h.uploads
        .as_ref()
        .unwrap()
        .borrow_mut()
        .push(("orig".into(), eml.to_vec()));
    h
}

fn original_params(eml: &[u8]) -> Value {
    json!({ "mailbox": "mb1", "original": { "ticket": "orig", "sha256": crate::hash::sha256_hex(eml) },
        "to": ["bob@example.com"], "cc": ["carol@example.com"] })
}

fn stored_original(h: &Fake) -> Vec<u8> {
    let c = sys_ops(h)
        .into_iter()
        .find(|o| o["op"] == "content" && o["id"] == "m")
        .unwrap();
    h.upload(c["upload"].as_str().unwrap()).unwrap()
}

#[test]
fn compose_with_original_stores_it_unchanged_without_building() {
    let eml = finished_eml("", true, true);
    let h = original_host(eml.as_bytes());
    let mut p = original_params(eml.as_bytes());
    p["bcc"] = json!(["dave@example.com"]);
    let out = compose(&h, &p).unwrap();
    assert_eq!(out["mail"], "id-m");
    assert_eq!(out["messageId"], "n-1@example.org");
    assert_eq!(out["dateAdded"], false);
    assert_eq!(out["state"], "draft");
    assert_eq!(out["attachments"], json!(["id-m_a1"]));
    assert!(h.orders.borrow().is_empty(), "written as the carrier");
    assert_eq!(h.system_orders.borrow().len(), 1, "one order");
    let ops = sys_ops(&h);
    let m = &create(&ops, "m")["types"][MAIL];
    assert_eq!(create(&ops, "m")["room"], "r1");
    // "has an original, do not build": marked stored finished
    assert_eq!(m["prerendered"], true);
    assert_eq!(m["sendStatus"], "draft");
    assert!(m.get("folder").is_none(), "not sent yet: no folder");
    assert_eq!(m["archive"], true, "without campaign: archived");
    assert_eq!(m["sentCopy"], false, "as the mailbox's appendSent");
    assert_eq!(m["queueMailbox"], "mb1");
    assert_eq!(m["messageId"], "n-1@example.org");
    assert!(m.get("sentAt").is_none());
    assert_eq!(m["bcc"], json!(["dave@example.com"]));
    assert_eq!(
        m["recipients"],
        json!(["bob@example.com", "carol@example.com", "dave@example.com"]),
        "the envelope is to, cc and bcc"
    );
    assert!(m.get("campaign").is_none());
    let parsed = crate::parse::parse(eml.as_bytes(), None).unwrap();
    assert_eq!(m["contentHash"].as_str(), parsed.mail.key.as_deref());
    assert_eq!(out["contentHash"], m["contentHash"]);
    // the caller's upload is the content: the original is not touched
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "m")
        .unwrap();
    assert_eq!(c["upload"], "orig");
    assert_eq!(c["mediaType"], "message/rfc822");
    // the attachment is a document of its own, linked to the mail
    let a = create(&ops, "m_a1");
    assert_eq!(a["types"][ATTACHMENT]["title"], "offer.pdf");
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_ATTACHMENT
        && o["from"] == "m_a1"
        && o["to"] == "m"));
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_MAILBOX
        && o["from"] == "m"
        && o["to"] == "mb1"));
    assert!(text_of(&ops, "m", TEXT_TXT).is_some_and(|t| t.contains("Hello Bob")));
    // nothing is placed for sending: the caller attaches the order
    assert!(attach_of(&ops, "m", crate::order::SEND_ORDER).is_none());
    assert!(
        !ops.iter()
            .any(|o| o["op"] == "create" && o["types"].get(CAMPAIGN).is_some())
    );

    // parameters that build a message have no place beside an original
    let mut q = original_params(eml.as_bytes());
    q["subject"] = json!("Other");
    let e = compose(&h, &q).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    // the caller must be allowed to create mails in the mailbox's room
    let mut d = original_host(eml.as_bytes());
    d.deny();
    let e = compose(&d, &original_params(eml.as_bytes())).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_sender");
    assert!(d.system_orders.borrow().is_empty());
    // the refusal names the types the caller may not create there
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(
        v["params"]["missing"],
        json!(["mail:Mail", "dms:Document"]),
        "{v}"
    );
    assert!(
        v["params"]["hint"]
            .as_str()
            .unwrap()
            .contains("dms:Document")
    );
    // with the document part allowed, only the mail is named
    let mut d = original_host(eml.as_bytes());
    d.deny();
    d.grants
        .push(("r1".into(), "create@dms:Document".into(), true));
    let v: Value =
        serde_json::from_str(&compose(&d, &original_params(eml.as_bytes())).unwrap_err()).unwrap();
    assert_eq!(v["params"]["missing"], json!(["mail:Mail"]), "{v}");
}

#[test]
fn compose_with_original_checks_to_and_cc_against_the_header() {
    let eml = finished_eml("", true, true);
    // the domain counts without case
    let h = original_host(eml.as_bytes());
    let mut p = original_params(eml.as_bytes());
    p["to"] = json!(["bob@EXAMPLE.COM"]);
    assert!(compose(&h, &p).is_ok());
    for (key, value, header) in [
        ("to", json!(["eve@example.com"]), "To"),
        ("to", json!(["bob@example.com", "eve@example.com"]), "To"),
        ("cc", json!([]), "Cc"),
        ("cc", json!(["carol@example.com", "dave@example.com"]), "Cc"),
    ] {
        let h = original_host(eml.as_bytes());
        let mut p = original_params(eml.as_bytes());
        p[key] = value.clone();
        let e = compose(&h, &p).unwrap_err();
        let v: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(v["error_id"], "mail.header_mismatch", "{value}");
        assert_eq!(v["status"], 409);
        assert_eq!(v["params"]["header"], header);
        assert_eq!(v["params"]["expected"], value);
        assert!(v["params"]["got"].is_array());
        assert!(h.system_orders.borrow().is_empty());
    }
    // the sender is the mailbox's address
    let other = eml.replace("office@example.org", "boss@example.org");
    let h = original_host(other.as_bytes());
    let e = compose(&h, &original_params(other.as_bytes())).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["error_id"], "mail.header_mismatch");
    assert_eq!(v["params"]["header"], "From");
}

/// Every `mail.no_content` refusal says it is final.
#[test]
fn every_no_content_refusal_is_final() {
    for (name, src) in MODULE_SOURCES {
        let mut rest = *src;
        while let Some(i) = rest.find("\"mail.no_content\",") {
            let tail = &rest[i..];
            let end = tail.find("))").unwrap_or(tail.len());
            if tail[..end].contains("json!") {
                assert!(
                    tail[..end].contains("\"final\": true"),
                    "{name}: {}",
                    &tail[..end.min(200)]
                );
            }
            rest = &tail[1..];
        }
    }
}

/// A finished message names exactly one author, the mailbox's sender, and a `Sender` header only
/// with the same address.
#[test]
fn compose_with_original_holds_from_and_sender_to_the_mailbox() {
    let header = |e: &str| -> String {
        serde_json::from_str::<Value>(e).unwrap()["params"]["header"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let two = finished_eml("", true, true).replace(
        "From: Club <office@example.org>",
        "From: Club <office@example.org>, Other <other@example.org>",
    );
    let h = original_host(two.as_bytes());
    let e = compose(&h, &original_params(two.as_bytes())).unwrap_err();
    assert_eq!(err_id(&e), "mail.header_mismatch");
    assert_eq!(header(&e), "From");
    let other = finished_eml("Sender: other@example.org\r\n", true, true);
    let h = original_host(other.as_bytes());
    let e = compose(&h, &original_params(other.as_bytes())).unwrap_err();
    assert_eq!(header(&e), "Sender");
    assert!(h.system_orders.borrow().is_empty());
    let same = finished_eml("Sender: Office@Example.org\r\n", true, true);
    let h = original_host(same.as_bytes());
    compose(&h, &original_params(same.as_bytes())).unwrap();
}

#[test]
fn compose_with_original_refuses_a_bcc_header() {
    let eml = finished_eml("Bcc: dave@example.com\r\n", true, true);
    let h = original_host(eml.as_bytes());
    let mut p = original_params(eml.as_bytes());
    p["bcc"] = json!(["dave@example.com"]);
    let e = compose(&h, &p).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["error_id"], "mail.header_mismatch");
    assert_eq!(v["params"]["header"], "Bcc");
    assert_eq!(v["params"]["expected"], json!([]));
    assert!(h.system_orders.borrow().is_empty());
    // an empty Bcc header is a Bcc header as well
    let eml = finished_eml("Bcc:\r\n", true, true);
    let h = original_host(eml.as_bytes());
    assert_eq!(
        err_id(&compose(&h, &original_params(eml.as_bytes())).unwrap_err()),
        "mail.header_mismatch"
    );
}

#[test]
fn compose_with_original_adds_a_missing_date_and_hashes_the_stored_bytes() {
    let eml = finished_eml("", false, true);
    let h = original_host(eml.as_bytes());
    let out = compose(&h, &original_params(eml.as_bytes())).unwrap();
    assert_eq!(out["dateAdded"], true);
    let stored = stored_original(&h);
    let text = String::from_utf8(stored.clone()).unwrap();
    assert!(
        text.starts_with("Date: Sun, 29 Nov 2026 18:00:00 +0000\r\n"),
        "{text}"
    );
    assert_eq!(
        &stored[stored.len() - eml.len()..],
        eml.as_bytes(),
        "the rest unchanged"
    );
    let ops = sys_ops(&h);
    let c = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "m")
        .unwrap();
    assert_ne!(c["upload"], "orig", "a new upload of the stored bytes");
    let key = crate::parse::parse(&stored, None).unwrap().mail.key;
    assert_eq!(
        create(&ops, "m")["types"][MAIL]["contentHash"].as_str(),
        key.as_deref()
    );
    assert_eq!(out["contentHash"].as_str(), key.as_deref());
}

#[test]
fn compose_with_original_needs_a_message_id_and_the_declared_bytes() {
    let eml = finished_eml("", true, false);
    let h = original_host(eml.as_bytes());
    let e = compose(&h, &original_params(eml.as_bytes())).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["error_id"], "mail.bad_params");
    assert_eq!(v["params"]["param"], "original");
    assert!(v["params"]["hint"].as_str().unwrap().contains("Message-ID"));
    assert!(h.system_orders.borrow().is_empty());

    let eml = finished_eml("", true, true);
    let h = original_host(eml.as_bytes());
    let mut p = original_params(eml.as_bytes());
    p["original"]["sha256"] = json!(crate::hash::sha256_hex(b"something else"));
    let e = compose(&h, &p).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["error_id"], "mail.bad_params");
    assert_eq!(
        v["params"]["found"],
        crate::hash::sha256_hex(eml.as_bytes())
    );
    assert!(h.system_orders.borrow().is_empty());
    for bad in [
        json!({ "ticket": "orig" }),
        json!({ "sha256": "ab" }),
        json!("orig"),
    ] {
        let mut p = original_params(eml.as_bytes());
        p["original"] = bad.clone();
        assert_eq!(
            err_id(&compose(&h, &p).unwrap_err()),
            "mail.bad_params",
            "{bad}"
        );
    }
}

#[test]
fn compose_with_original_refuses_an_oversized_original() {
    let eml = finished_eml("", true, true);
    // larger than module code may read: the kernel refuses to hand it out
    let h = original_host(eml.as_bytes());
    let mut p = original_params(eml.as_bytes());
    p["original"]["ticket"] = json!("huge");
    assert_eq!(err_id(&compose(&h, &p).unwrap_err()), "mail.too_large");
    // handed out, but above the limit
    let mut big = eml.clone().into_bytes();
    big.extend(std::iter::repeat_n(b'x', crate::import::MAX_ORIGINAL));
    let h = original_host(&big);
    let e = compose(&h, &original_params(&big)).unwrap_err();
    assert_eq!(err_id(&e), "mail.too_large");
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn compose_with_original_in_a_campaign() {
    let eml = finished_eml("", true, true);
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    let mut p = original_params(eml.as_bytes());
    p["campaign"] = json!("c1");
    // a mail of a campaign needs its key
    assert_eq!(err_id(&compose(&h, &p).unwrap_err()), "mail.bad_params");
    p["key"] = json!("row-1");
    compose(&h, &p).unwrap();
    let ops = sys_ops(&h);
    let m = &create(&ops, "m")["types"][MAIL];
    assert_eq!(m["campaign"], "c1");
    assert_eq!(m["campaignKey"], "row-1");
    assert_eq!(m["campaignSlot"], "c1|row-1");
    let made = create(&ops, "campaign");
    assert_eq!(
        made["types"][CAMPAIGN],
        json!({ "mailing": "c1", "queueMailbox": "mb1", "slot": "c1|mb1" })
    );
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_CAMPAIGN
        && o["from"] == "m"
        && o["to"] == "campaign"));
    let last = h.system_orders.borrow().last().unwrap().clone();
    assert_eq!(last["expectVersions"]["mb1"], 1, "serialised per mailbox");
    assert!(attach_of(&ops, "m", crate::order::SEND_ORDER).is_none());

    // a campaign there already: linked by id, its version expected
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, true, false);
    compose(&h, &p).unwrap();
    let ops = sys_ops(&h);
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_CAMPAIGN
        && o["from"] == "m"
        && o["to"] == "camp1"));
    let last = h.system_orders.borrow().last().unwrap().clone();
    assert_eq!(last["expectVersions"]["camp1"], 7);

    // cancelled: nothing is stored
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, true);
    assert_eq!(
        err_id(&compose(&h, &p).unwrap_err()),
        "mail.campaign_cancelled"
    );
    assert!(h.system_orders.borrow().is_empty());

    // prepared before the approval: a mailing in any status (or none) takes its mails
    for status in ["draft", ""] {
        let h = original_host(eml.as_bytes());
        mailing_of(&h, status, "acct-person");
        compose(&h, &p).unwrap();
    }
    // another dispatcher, or another mailbox: not released to the caller
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-other");
    assert_eq!(
        err_id(&compose(&h, &p).unwrap_err()),
        "mail.campaign_not_released"
    );
    assert!(h.system_orders.borrow().is_empty());
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "c1")
        .unwrap()
        .1["references"]["mailbox"] = json!(["mb9"]);
    assert_eq!(
        err_id(&compose(&h, &p).unwrap_err()),
        "mail.campaign_not_released"
    );

    // the key stored before: that mail comes back, nothing is written
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    h.found.borrow_mut().push((
        "campaignSlot = 'c1|row-1' and queueMailbox = 'mb1'".into(),
        json!([ { "id": "m7", "attributes": { "messageId": "n-1@example.org", "sendStatus": "draft" } } ]),
    ));
    let out = compose(&h, &p).unwrap();
    assert_eq!(out["mail"], "m7");
    assert_eq!(out["existing"], true);
    assert!(h.system_orders.borrow().is_empty());
}

fn header_error(e: &str) -> Value {
    let v: Value = serde_json::from_str(e).unwrap();
    assert_eq!(v["error_id"], "mail.header_mismatch", "{v}");
    assert_eq!(v["status"], 409);
    v
}

#[test]
fn compose_with_original_refuses_headers_that_occur_twice() {
    for (extra, header) in [
        ("To: eve@example.com\r\n", "To"),
        ("From: office@example.org\r\n", "From"),
        ("Message-ID: <n-2@example.org>\r\n", "Message-ID"),
    ] {
        let eml = finished_eml(extra, true, true);
        let h = original_host(eml.as_bytes());
        let v = header_error(&compose(&h, &original_params(eml.as_bytes())).unwrap_err());
        assert_eq!(v["params"]["header"], header);
        assert_eq!(v["params"]["count"], 2);
        assert!(
            v["params"]["hint"]
                .as_str()
                .unwrap()
                .contains("more than once")
        );
        assert!(h.system_orders.borrow().is_empty());
    }
}

#[test]
fn compose_with_original_compares_addresses_without_case() {
    // folded To with display names (one with a comma); local parts without case
    let eml = finished_eml("", true, true).replace(
        "To: Bob <bob@Example.com>\r\n",
        "To: \"Smith, Bob\" <BOB@Example.com>,\r\n Ann <ann@example.com>\r\n",
    );
    let h = original_host(eml.as_bytes());
    let mut p = original_params(eml.as_bytes());
    p["to"] = json!(["ann@example.com", "bob@example.COM"]);
    compose(&h, &p).unwrap();
    // a group in To counts with its members
    let eml = finished_eml("", true, true).replace(
        "To: Bob <bob@Example.com>\r\n",
        "To: Team: Bob <bob@example.com>, ann@example.com;\r\n",
    );
    let h = original_host(eml.as_bytes());
    let mut p = original_params(eml.as_bytes());
    p["to"] = json!(["bob@example.com", "ann@example.com"]);
    compose(&h, &p).unwrap();
    p["to"] = json!(["bob@example.com"]);
    let h = original_host(eml.as_bytes());
    assert_eq!(
        header_error(&compose(&h, &p).unwrap_err())["params"]["header"],
        "To"
    );
    // From: the first address, without case
    let eml = finished_eml("", true, true).replace("office@example.org", "Office@Example.ORG");
    let h = original_host(eml.as_bytes());
    compose(&h, &original_params(eml.as_bytes())).unwrap();
}

#[test]
fn compose_with_original_adds_the_date_in_the_line_ending_of_the_original() {
    let eml = finished_eml("", false, true).replace("\r\n", "\n");
    let h = original_host(eml.as_bytes());
    let out = compose(&h, &original_params(eml.as_bytes())).unwrap();
    assert_eq!(out["dateAdded"], true);
    let stored = String::from_utf8(stored_original(&h)).unwrap();
    assert!(
        stored.starts_with("Date: Sun, 29 Nov 2026 18:00:00 +0000\nFrom:"),
        "{stored}"
    );
    assert!(!stored.contains('\r'));
    // a Date that cannot be read is refused, not replaced
    let eml = finished_eml("Date: someday\r\n", false, true);
    let h = original_host(eml.as_bytes());
    let e = compose(&h, &original_params(eml.as_bytes())).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    assert!(e.contains("valid Date"));
}

#[test]
fn compose_with_original_checks_mailbox_key_and_duplicates() {
    let eml = finished_eml("", true, true);
    // a retired mailbox stores nothing
    let h = original_host(eml.as_bytes());
    h.views.borrow_mut()[0].1["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": crate::channel::CHANNEL, "attributes": { "state": "retired" } }));
    assert_eq!(
        err_id(&compose(&h, &original_params(eml.as_bytes())).unwrap_err()),
        "mail.mailbox_retired"
    );
    assert!(h.system_orders.borrow().is_empty());
    // a key without a campaign
    let h = original_host(eml.as_bytes());
    let mut p = original_params(eml.as_bytes());
    p["key"] = json!("row-1");
    assert_eq!(err_id(&compose(&h, &p).unwrap_err()), "mail.bad_params");
    // the alias upload is not taken
    let mut p = original_params(eml.as_bytes());
    p["original"] = json!({ "upload": "orig", "sha256": crate::hash::sha256_hex(eml.as_bytes()) });
    assert_eq!(err_id(&compose(&h, &p).unwrap_err()), "mail.bad_params");
    // without a key the same Message-ID in the mailbox's room is a duplicate
    let h = original_host(eml.as_bytes());
    h.found.borrow_mut().push((
        "messageId = 'n-1@example.org'".into(),
        json!([ { "id": "m5", "rooms": ["r1"] } ]),
    ));
    let e = compose(&h, &original_params(eml.as_bytes())).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["error_id"], "mail.duplicate");
    assert_eq!(v["params"]["existing"], "m5");
    assert!(h.system_orders.borrow().is_empty());
    // in another room it is none
    let h = original_host(eml.as_bytes());
    h.found.borrow_mut().push((
        "messageId = 'n-1@example.org'".into(),
        json!([ { "id": "m5", "rooms": ["r9"] } ]),
    ));
    compose(&h, &original_params(eml.as_bytes())).unwrap();
}

#[test]
fn compose_with_original_takes_archive_and_sent_copy() {
    let eml = finished_eml("", true, true);
    // with a campaign both default to false
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    let mut p = original_params(eml.as_bytes());
    p["campaign"] = json!("c1");
    p["key"] = json!("row-1");
    compose(&h, &p).unwrap();
    let m = &create(&sys_ops(&h), "m")["types"][MAIL].clone();
    assert_eq!(
        (m["archive"].clone(), m["sentCopy"].clone()),
        (json!(false), json!(false))
    );
    // as given
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    p["archive"] = json!(true);
    p["sentCopy"] = json!(true);
    compose(&h, &p).unwrap();
    let m = &create(&sys_ops(&h), "m")["types"][MAIL].clone();
    assert_eq!(
        (m["archive"].clone(), m["sentCopy"].clone()),
        (json!(true), json!(true))
    );
    // without a campaign: sentCopy as the mailbox's appendSent
    let h = original_host(eml.as_bytes());
    h.views.borrow_mut()[0].1["parts"][0]["attributes"]["appendSent"] = json!(true);
    compose(&h, &original_params(eml.as_bytes())).unwrap();
    assert_eq!(create(&sys_ops(&h), "m")["types"][MAIL]["sentCopy"], true);
    let mut q = original_params(eml.as_bytes());
    q["archive"] = json!("no");
    assert_eq!(err_id(&compose(&h, &q).unwrap_err()), "mail.bad_params");
    // the flags decide: archive task and copy for the sent folder
    let view = |archive: bool| json!({ "id": "x", "content": { "sha256": "ab" }, "parts": [ { "type": MAIL, "attributes": { "contentHash": "mailv2:x", "prerendered": true, "archive": archive } } ] });
    assert!(crate::inbox::archive_wanted(&view(true)));
    assert!(!crate::inbox::archive_wanted(&view(false)));
    // without the flag a mail rendered elsewhere gets none
    let mut v = view(true);
    v["parts"][0]["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("archive");
    assert!(!crate::inbox::archive_wanted(&v));
    let mut q = ordered_host();
    q.views.borrow_mut()[0].1["parts"][0]["attributes"]["appendSent"] = json!(true);
    {
        let mut v = q.views.borrow_mut();
        let d = &mut v.iter_mut().find(|(i, _)| i == "d1").unwrap().1["parts"][0]["attributes"];
        d["prerendered"] = json!(true);
        d["sentCopy"] = json!(true);
    }
    q.contents.clear();
    q.contents.push(("d1".into(), eml.clone().into_bytes()));
    assert_eq!(
        send_job(&q, &json!({ "id": "d1" })).unwrap()["sentCopy"]["wanted"],
        true
    );
}

#[test]
fn a_mail_without_folder_lies_in_sent_once_it_is_sent() {
    let h = ordered_host();
    let (ops, _) = crate::send::settle_sent_ops(&h, "d1").unwrap();
    assert!(
        ops.iter().any(|o| o["op"] == "update"
            && o["id"] == "d1"
            && o["types"][MAIL]["folder"] == "Sent")
    );
    let h = ordered_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["folder"] = json!("Sent");
    let (ops, _) = crate::send::settle_sent_ops(&h, "d1").unwrap();
    assert!(!ops.iter().any(|o| o["types"][MAIL].get("folder").is_some()));
}

#[test]
fn the_send_path_asks_for_the_approval_only_of_a_mailing_with_a_status() {
    let prepared = |status: Option<&str>| {
        let mut h = sending_host();
        h.grants.push(("p1".into(), "write@mail:Mail".into(), true));
        h.grants
            .push(("p1".into(), "write@dms:Document".into(), true));
        add_view(
            &h,
            "p1",
            json!({ "id": "p1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "prerendered": true, "campaign": "c1", "campaignKey": "row-1", "messageId": "n-1@example.org", "contentHash": "mailv2:abc", "archive": false, "sentCopy": false } } ],
            "content": { "filename": "mail.eml", "mediaType": "message/rfc822" }, "references": { "mailbox": ["mb1"] } }),
        );
        let mut a = json!({ "dispatcher": "acct-person" });
        if let Some(s) = status {
            a["status"] = json!(s);
        }
        add_view(
            &h,
            "c1",
            json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": a } ], "references": { "mailbox": ["mb1"] } }),
        );
        h
    };
    // no status (mailing modules from 0.4): the order is accepted
    let h = prepared(None);
    assert_eq!(
        send(&h, &json!({ "id": "p1" })).unwrap()["state"],
        "waiting"
    );
    assert!(attach_of(&sys_ops(&h), "p1", crate::order::SEND_ORDER).is_some());
    // without a status the dispatcher must also send from the mailbox, or be the mailing
    // module's carrier
    let mut h = prepared(None);
    h.grants
        .push(("r1".into(), "create@mail:SendRight".into(), false));
    assert_eq!(
        err_id(&crate::rendered::check_campaign(&h, "c1", "mb1").unwrap_err()),
        "mail.campaign_not_released"
    );
    h.grants
        .push(("r1".into(), crate::guard::CAMPAIGN_WRITE.into(), true));
    assert!(crate::rendered::check_campaign(&h, "c1", "mb1").is_ok());
    // a status other than approved: refused
    let h = prepared(Some("draft"));
    assert_eq!(
        err_id(&send(&h, &json!({ "id": "p1" })).unwrap_err()),
        "mail.campaign_not_released"
    );
    assert!(h.system_orders.borrow().is_empty());
    // approved: accepted
    let h = prepared(Some("approved"));
    assert_eq!(
        send(&h, &json!({ "id": "p1" })).unwrap()["state"],
        "waiting"
    );
    // another dispatcher stays refused without a status
    let h = prepared(None);
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "c1")
        .unwrap()
        .1["parts"][0]["attributes"]["dispatcher"] = json!("acct-other");
    assert_eq!(
        err_id(&send(&h, &json!({ "id": "p1" })).unwrap_err()),
        "mail.campaign_not_released"
    );
    // the same rule in sendRendered
    let h = rendering_host();
    add_view(
        &h,
        "c1",
        json!({ "id": "c1", "parts": [ { "type": "massmail:Mailing", "attributes": { "dispatcher": "acct-person" } } ], "references": { "mailbox": ["mb1"] } }),
    );
    let mut item = rendered_item("a@example.com");
    item["key"] = json!("row-1");
    let out = send_rendered(
        &h,
        &json!({ "mailbox": "mb1", "campaign": "c1", "items": [item.clone()] }),
    )
    .unwrap();
    assert!(out["results"][0]["id"].is_string(), "{out}");
    let h = rendering_host();
    mailing_of(&h, "draft", "acct-person");
    assert_eq!(
        err_id(
            &send_rendered(
                &h,
                &json!({ "mailbox": "mb1", "campaign": "c1", "items": [item] })
            )
            .unwrap_err()
        ),
        "mail.campaign_not_released"
    );
}

#[test]
fn the_inbox_upgrade_goes_on_where_the_last_call_stopped() {
    let mut h = Fake::new();
    h.system = true;
    for k in ["k1", "k2"] {
        add_view(
            &h,
            k,
            json!({ "id": k, "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ] }),
        );
    }
    h.found.borrow_mut().push((
        "status.exists() after=k1".into(),
        json!({ "items": [ { "id": "k2" } ], "next": null }),
    ));
    h.found.borrow_mut().push((
        "status.exists()".into(),
        json!({ "items": [ { "id": "k1" }, { "id": "k2" } ], "next": null }),
    ));
    // the budget is spent before the first item: the cursor names the phase to go on with
    h.tick_ms = 60_000;
    let out = crate::inbox::upgrade_inbox(&h, true, None, &crate::work::Budget::start(&h)).unwrap();
    assert_eq!(out["more"], true);
    assert_eq!(out["next"], "archiveTasks:");
    assert!(h.system_orders.borrow().is_empty());
    // from a cursor: only what lies after it, and the later phases
    h.tick_ms = 0;
    let out = crate::inbox::upgrade_inbox(
        &h,
        true,
        Some("archiveTasks:k1"),
        &crate::work::Budget::start(&h),
    )
    .unwrap();
    assert_eq!(out["archiveTasks"], 1, "{out}");
    assert_eq!(out["next"], Value::Null);
    assert_eq!(
        h.system_orders.borrow().clone(),
        vec![json!([{ "op": "delete", "id": "k2" }])]
    );
    // a later phase skips the earlier ones
    h.system_orders.borrow_mut().clear();
    crate::inbox::upgrade_inbox(&h, true, Some("tnef:"), &crate::work::Budget::start(&h)).unwrap();
    assert!(h.system_orders.borrow().is_empty());
    assert_eq!(
        err_id(
            &crate::inbox::upgrade_inbox(&h, true, Some("nope:x"), &crate::work::Budget::start(&h))
                .unwrap_err()
        ),
        "mail.bad_params"
    );
}

#[test]
fn send_job_tells_whether_the_order_still_sends_again_at_once() {
    let h = ordered_host();
    set_d1(&h, 1, "resendIfUnclear", json!(true));
    assert_eq!(
        send_job(&h, &json!({ "id": "d1" })).unwrap()["resendIfUnclear"],
        true
    );
    set_d1(&h, 1, "resentAt", json!("2026-11-29T17:00:00Z"));
    assert_eq!(
        send_job(&h, &json!({ "id": "d1" })).unwrap()["resendIfUnclear"],
        false
    );
}

#[test]
fn keeper_moves_mails_and_attachments_with_every_part() {
    // the kernel checks place and remove on each explicit type of the object
    let mail_parts = [
        MAIL,
        crate::order::SEND_ORDER,
        crate::order::SEND_LOG,
        "mail:Imported",
        "mail:ArchiveOrder",
        "mail:RecheckOrder",
        "mail:CutRecord",
        "mail:SendOrderFailure",
        "mail:ArchiveOrderFailure",
        "mail:RecheckOrderFailure",
        "mail:CutRecordFailure",
    ];
    for room in ["mail", "mail-private", "mail-work/smtp", "root"] {
        for t in mail_parts {
            for a in ["place", "remove"] {
                assert!(keeper_holds(a, t, room), "keeper may not {a} {t} in {room}");
            }
        }
    }
    for t in [ATTACHMENT, "mail:TnefOrder", "mail:TnefOrderFailure"] {
        for a in ["place", "remove"] {
            assert!(keeper_holds(a, t, "mail-work/tnef"), "{a} {t}");
        }
    }
    // a drafter moves a plain draft in the module room, but no mail with a part of sending or of
    // its import: the kernel checks place and remove on every explicit type and runs no hook
    let drafter = profile_rights("drafter");
    let moves = |parts: &[&str]| {
        parts.iter().all(|t| {
            ["place", "remove"].iter().all(|a| {
                drafter.iter().any(|(arts, types, room)| {
                    room == "mail"
                        && arts.iter().any(|x| x == a)
                        && types.iter().any(|x| x == t || x == "*")
                })
            })
        })
    };
    assert!(moves(&[MAIL]), "a plain draft");
    for t in [
        crate::order::SEND_ORDER,
        crate::order::SEND_LOG,
        "mail:SendOrderFailure",
        "mail:Imported",
    ] {
        assert!(!moves(&[MAIL, t]), "a mail with {t}");
    }
    // the Fake kernel refuses a placement short of one type, also one attached in the same order
    let mut h = ordered_host();
    h.system = true;
    let err = h
        .check_order(
            &json!([
                { "op": "attach", "id": "d1", "type": "other:Part", "values": {} },
                { "op": "place", "id": "d1", "room": ROOM_ARCHIVE }
            ]),
            true,
        )
        .unwrap_err();
    assert_eq!(err_id(&err), "rights.denied");
    h.check_order(
        &json!([ { "op": "place", "id": "d1", "room": ROOM_SMTP } ]),
        true,
    )
    .unwrap();
}

#[test]
fn the_kernel_resolves_a_failed_order_through_every_hook() {
    use crate::archive::check_module_only;
    let so = crate::order::SEND_ORDER;
    let failure = "mail:SendOrderFailure";
    let resolved = |r: &str| json!({ "op": "update", "id": "d1", "types": { failure: { "resolution": r, "resolvedAt": "2026-11-29T18:00:00Z", "resolvedBy": "acct-admin" } } });
    let hook = |phase: &str, on: &str, t: &str, op: Value| json!({ "phase": phase, "on": on, "type": t, "id": "d1", "op": op });
    for resolution in ["discarded", "retried"] {
        let mut h = ordered_host();
        h.me = crate::order::KERNEL_ACCOUNT.into();
        // op 0: the failure part is written; the hooks of the mail and of the order run
        let up = resolved(resolution);
        check_mail(&h, &hook("before", "update", MAIL, up.clone())).unwrap();
        crate::forward::check_forwarded(&h, &hook("before", "update", MAIL, up.clone())).unwrap();
        check_module_only(&h, &hook("before", "update", so, up.clone())).unwrap();
        // the failure detached, and on a discard the order
        let off = json!({ "op": "detach", "id": "d1", "type": failure });
        check_mail(&h, &hook("before", "update", MAIL, off.clone())).unwrap();
        check_module_only(&h, &hook("before", "delete", so, off)).unwrap();
        if resolution == "discarded" {
            let off = json!({ "op": "detach", "id": "d1", "type": so });
            check_module_only(&h, &hook("before", "delete", so, off.clone())).unwrap();
            crate::order::on_send_order_detached(&h, &hook("after", "delete", so, off)).unwrap();
        }
        // anyone else writing the order's parts is refused as before
        h.me = "acct-admin".into();
        assert_eq!(
            err_id(
                &check_module_only(&h, &hook("before", "update", so, resolved(resolution)))
                    .unwrap_err()
            ),
            "mail.module_only"
        );
        // and the kernel changing the mail's own data is no resolution
        h.me = crate::order::KERNEL_ACCOUNT.into();
        assert!(!crate::guard::kernel_resolves(
            &h,
            &hook(
                "before",
                "update",
                MAIL,
                json!({ "op": "update", "id": "d1", "types": { MAIL: { "subject": "x" }, failure: {} } })
            )
        ));
    }
    // an attachment's TNEF order alike
    let mut h = open_mails_host();
    h.me = crate::order::KERNEL_ACCOUNT.into();
    let up = json!({ "op": "update", "id": "a1", "types": { "mail:TnefOrderFailure": { "resolution": "retried" } } });
    check_attachment(
        &h,
        &json!({ "phase": "before", "on": "update", "id": "a1", "op": up }),
    )
    .unwrap();
}

#[test]
fn a_sent_mail_freezes_once_its_bounce_wait_is_over() {
    // the report: no warning while the order (never frozen) still hangs at the mail
    let h = ordered_host();
    let out = record_attempt(
        &h,
        &json!({ "id": "d1", "attempt": 1, "result": "sent", "at": "2026-11-29T18:05:00Z" }),
    )
    .unwrap();
    assert_eq!(out["state"], "sent");
    assert!(out.get("warnings").is_none(), "{out}");
    // the order went with the report; the bounce wait is over: the schedule freezes the mail
    let mut h = ordered_host();
    h.system = true;
    set_d1(&h, 2, "outcome", json!("sent"));
    set_d1(&h, 2, "bounceUntil", json!("2026-11-01T00:00:00Z"));
    drop_part(&h, 1);
    set_view(
        &h,
        "d1",
        &["content"],
        json!({ "sha256": "ab".repeat(32), "mediaType": "message/rfc822" }),
    );
    set_view(&h, "d1", &["references", "archivePdf"], json!(["p-d1"]));
    h.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!({ "items": [ { "id": "d1" } ], "next": null }),
    ));
    let out = freeze_ready(&h, &json!({})).unwrap();
    assert_eq!(out["frozen"], 1, "{out}");
    assert!(
        sys_ops(&h)
            .iter()
            .any(|o| o["op"] == "freeze" && o["id"] == "d1")
    );
}

#[test]
fn freeze_stock_skips_a_mail_whose_order_the_kernel_refuses() {
    let h = stock_host();
    h.refuse_ids.borrow_mut().push("s2".into());
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["frozen"], 3, "{out}");
    assert_eq!(out["skippedFor"]["cannotFreeze"], 1, "{out}");
    assert_eq!(out["skipped"], 3);
    let ops = sys_ops(&h);
    for m in ["s1", "s4", "s8"] {
        assert!(ops.contains(&json!({ "op": "freeze", "id": m })), "{m}");
    }
    assert!(!ops.contains(&json!({ "op": "freeze", "id": "s2" })));
}

#[test]
fn the_kernel_resolves_only_failures_and_work_of_this_module() {
    use crate::guard::{is_failure_type, kernel_resolves};
    assert!(is_failure_type("mail:SendOrderFailure"));
    assert!(is_failure_type("mail:TnefOrderFailure"));
    assert!(!is_failure_type("base:Failure"));
    assert!(!is_failure_type("other:SendOrderFailure"));
    assert!(!is_failure_type("mail:MailFailure"));
    let mut h = ordered_host();
    h.me = crate::order::KERNEL_ACCOUNT.into();
    let detach = |t: &str| json!({ "phase": "before", "on": "update", "id": "d1", "op": { "op": "detach", "id": "d1", "type": t } });
    assert!(kernel_resolves(&h, &detach("mail:SendOrderFailure")));
    assert!(kernel_resolves(&h, &detach(crate::order::SEND_ORDER)));
    assert!(!kernel_resolves(&h, &detach(crate::order::SEND_LOG)));
    assert!(!kernel_resolves(&h, &detach("mail:Imported")));
    assert!(!kernel_resolves(&h, &detach("other:Note")));
}

#[test]
fn compose_with_original_finds_a_duplicate_id_with_quotes_and_without_rooms() {
    let eml = finished_eml("", true, true).replace("<n-1@example.org>", "<n'1\\x@example.org>");
    let h = original_host(eml.as_bytes());
    // the query item names no rooms: the mail is read
    h.found.borrow_mut().push((
        "messageId = 'n\\'1\\\\x@example.org'".into(),
        json!([ { "id": "m5" } ]),
    ));
    add_view(
        &h,
        "m5",
        json!({ "id": "m5", "rooms": ["r1"], "parts": [ { "type": MAIL, "attributes": {} } ] }),
    );
    let e = compose(&h, &original_params(eml.as_bytes())).unwrap_err();
    assert_eq!(err_id(&e), "mail.duplicate", "{e}");
    // one in another room only is none
    let h = original_host(eml.as_bytes());
    h.found.borrow_mut().push((
        "messageId = 'n\\'1\\\\x@example.org'".into(),
        json!([ { "id": "m6" } ]),
    ));
    add_view(
        &h,
        "m6",
        json!({ "id": "m6", "rooms": ["r9"], "parts": [ { "type": MAIL, "attributes": {} } ] }),
    );
    compose(&h, &original_params(eml.as_bytes())).unwrap();
}

#[test]
fn an_item_alone_is_one_transaction_with_its_expected_versions() {
    let h = Fake::new();
    let budget = crate::work::Budget::start(&h);
    let out = crate::tx::alone(
        &h,
        &json!({ "ops": [ { "op": "create", "ref": "m", "room": "r1", "types": { MAIL: {} } } ], "expectVersions": { "x": 4 } }),
        &budget,
    )
    .unwrap();
    assert_eq!(out["m"], "id-m");
    assert_eq!(
        h.system_orders.borrow().clone(),
        vec![
            json!({ "ops": [ { "op": "create", "ref": "m", "room": "r1", "types": { MAIL: {} } } ], "expectVersions": { "x": 4 } })
        ]
    );
    assert_eq!(h.tx_log.borrow().clone(), ["begin:tx1", "end:tx1"]);
    // an end that keeps running into a lock is tried again once (the kernel waits for the lock up
    // to 5 s before every answer), then rolled back
    h.end_retries.set(5);
    let e = crate::tx::alone(&h, &json!([{ "op": "freeze", "id": "a" }]), &budget).unwrap_err();
    assert_eq!(err_id(&e), "order.retry");
    assert_eq!(
        h.tx_log.borrow()[2..].to_vec(),
        ["begin:tx2", "rollback:tx2"]
    );
    assert_eq!(h.end_retries.get(), 3);
    assert_eq!(h.system_orders.borrow().len(), 1);
    assert!(h.aborted.borrow().is_none());
    assert!(crate::tx::busy(&error("tx.too_many", "", json!({}))));
    assert!(crate::tx::busy(&error("server.busy", "", json!({}))));
    assert!(!crate::tx::busy(&error("lock.held", "", json!({}))));
}

#[test]
fn the_queue_upgrade_passes_over_a_refused_mail_and_stops_when_the_kernel_is_busy() {
    let mut h = Fake::new();
    h.system = true;
    let mail = |id: &str| json!({ "id": id, "_version": 2, "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "failed" } } ], "references": { "mailbox": ["mb1"] } });
    for id in ["f1", "f2", "f3"] {
        add_view(&h, id, mail(id));
    }
    h.refuse_ids.borrow_mut().push("f2".into());
    h.found.borrow_mut().push((
        "sendStatus = 'failed'".into(),
        json!({ "items": [ { "id": "f1" }, { "id": "f2" }, { "id": "f3" } ], "next": null }),
    ));
    let out = convert_stock(&h, &json!({})).unwrap();
    assert_eq!(out["done"], 2, "{out}");
    assert_eq!(out["passed"], 1, "{out}");
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 2);
    assert_eq!(orders[0]["expectVersions"], json!({ "f1": 2 }));
    assert_eq!(orders[1]["expectVersions"], json!({ "f3": 2 }));
    // with no room for another transaction at the first mail the run ends there (`busy`) instead
    // of failing
    let mut b = Fake::new();
    b.system = true;
    add_view(&b, "f1", mail("f1"));
    b.fail_system_order = Some(error("tx.too_many", "too many", json!({})));
    b.found.borrow_mut().push((
        "sendStatus = 'failed'".into(),
        json!({ "items": [ { "id": "f1" } ], "next": null }),
    ));
    let out = convert_stock(&b, &json!({})).unwrap();
    assert_eq!(out["busy"], true, "{out}");
    assert_eq!(out["done"], 0, "{out}");
}

#[test]
fn the_upgrade_goes_on_in_the_phase_cuts_without_walking_the_others_again() {
    let mut h = Fake::new();
    h.system = true;
    add_view(
        &h,
        "u9",
        json!({ "id": "u9", "room": "r1", "parts": [ { "type": MAIL, "attributes": {} },
            { "type": CUT_RECORD, "attributes": { "cutStatus": "failed" } } ] }),
    );
    h.found
        .borrow_mut()
        .push(("cutStatus = 'failed'".into(), json!([{ "id": "u9" }])));
    let out =
        crate::inbox::upgrade_inbox(&h, true, Some("cuts:u1"), &crate::work::Budget::start(&h))
            .unwrap();
    assert_eq!(out["cutFailures"], 1, "{out}");
    // the message names what happened when the record has no error of its own
    assert!(
        h.failures.borrow()[0].1["message"]
            .as_str()
            .unwrap()
            .contains("given up")
    );
    let walked: Vec<String> = h
        .queries
        .borrow()
        .iter()
        .filter_map(|(_, f)| f["where"].as_str().map(String::from))
        .collect();
    assert!(
        walked.iter().all(|w| w == "cutStatus = 'failed'"),
        "{walked:?}"
    );
    // a cursor of an unknown phase is refused
    assert_eq!(
        err_id(
            &crate::inbox::upgrade_inbox(&h, true, Some("nope:x"), &crate::work::Budget::start(&h))
                .unwrap_err()
        ),
        "mail.bad_params"
    );
}

#[test]
fn the_phase_cuts_opens_a_reported_record_against_the_version_fail_left() {
    let mut h = Fake::new();
    h.system = true;
    // `fail` gives the mail a new version (the kernel's failure part): the record is written
    // against the mail read again, so it is opened in the first pass
    add_view(
        &h,
        "u9",
        json!({ "id": "u9", "_version": 3, "room": "r1", "parts": [ { "type": MAIL, "attributes": {} },
            { "type": CUT_RECORD, "attributes": { "cutStatus": "failed", "cutError": format!("  \n{}", "ä".repeat(3000)), "cutRound": 4 } } ] }),
    );
    h.found
        .borrow_mut()
        .push(("cutStatus = 'failed'".into(), json!([{ "id": "u9" }])));
    let out = crate::inbox::upgrade_inbox(&h, true, None, &crate::work::Budget::start(&h)).unwrap();
    assert_eq!(out["cutFailures"], 1, "{out}");
    assert_eq!(out["failedCuts"], 0, "{out}");
    assert_eq!(out["failed"], 0, "{out}");
    let orders = h.system_orders.borrow().clone();
    assert_eq!(orders.len(), 1, "{orders:?}");
    assert_eq!(orders[0]["expectVersions"], json!({ "u9": 4 }));
    let op = &orders[0]["ops"][0];
    assert_eq!(op["types"][CUT_RECORD]["cutStatus"], Value::Null);
    assert_eq!(op["types"][CUT_RECORD]["cutRound"], 5);
    // the kernel takes at most 1000 characters (not bytes) as the message, leading blanks trimmed
    let message = h.failures.borrow()[0].1["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(message.chars().count(), 1000);
    assert!(message.chars().all(|c| c == 'ä'));
    // the fake refuses an order against a version the object no longer has
    let g = Fake::new();
    add_view(&g, "x1", json!({ "id": "x1", "_version": 2 }));
    let e = crate::tx::alone(
        &g,
        &json!({ "ops": [ { "op": "update", "id": "x1", "types": {} } ], "expectVersions": { "x1": 1 } }),
        &crate::work::Budget::start(&g),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
}

#[test]
fn an_end_is_not_tried_again_once_the_budget_is_spent() {
    let h = Fake::new();
    // a budget of 0 ms is spent from the start
    let spent = crate::work::Budget::start_with(&h, 0);
    h.end_retries.set(1);
    let e = crate::tx::alone(&h, &json!([{ "op": "freeze", "id": "a" }]), &spent).unwrap_err();
    assert_eq!(err_id(&e), "order.retry");
    assert_eq!(h.end_retries.get(), 0, "one end, no retry");
    assert_eq!(h.tx_log.borrow().clone(), ["begin:tx1", "rollback:tx1"]);
    // in a run the item is passed over and counted; the run does not fail
    let mut r = open_mails_host();
    r.system = true;
    r.end_retries.set(5);
    r.found
        .borrow_mut()
        .push(("@readyToFreeze".into(), json!([{ "id": "s1m" }])));
    let out = freeze_ready(&r, &json!({})).unwrap();
    assert_eq!(out["failed"], 1, "{out}");
    assert_eq!(out["firstFailure"]["error"], "order.retry", "{out}");
    assert!(r.system_orders.borrow().is_empty());
}

#[test]
fn a_first_failure_keeps_the_params_of_the_kernel_error() {
    let mut h = open_mails_host();
    h.system = true;
    h.refuse_ids.borrow_mut().push("s1m".into());
    h.found
        .borrow_mut()
        .push(("@readyToFreeze".into(), json!([{ "id": "s1m" }])));
    let out = freeze_ready(&h, &json!({})).unwrap();
    assert_eq!(out["failed"], 1, "{out}");
    assert_eq!(
        out["firstFailure"],
        json!({ "mail": "s1m", "error": "rights.denied", "params": { "id": "s1m" } })
    );
    // an error without params gives none
    assert_eq!(
        crate::mailbox::failure_entry(&h, "id", "s1m", &error("lock.held", "held", json!({}))),
        json!({ "id": "s1m", "error": "lock.held" })
    );
}

#[test]
fn upgrade_stock_checks_the_inbox_cursor_before_writing_and_ends_early_when_busy() {
    let upgrading = || {
        let mut h = sending_host();
        h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
        h.grants
            .push(("mb1".into(), "write@mail:Mailbox".into(), true));
        add_view(
            &h,
            "f1",
            json!({ "id": "f1", "_version": 3, "parts": [ { "type": MAIL, "attributes": { "sendStatus": "failed" } } ], "references": { "mailbox": ["mb1"] } }),
        );
        h.found.borrow_mut().push((
            "sendStatus in ('queued', 'failed', 'cancelled')".into(),
            json!({ "items": [ { "id": "f1" } ], "next": null }),
        ));
        h
    };
    let h = upgrading();
    assert_eq!(
        err_id(&upgrade_stock(&h, &json!({ "inboxAfter": "nope:x" })).unwrap_err()),
        "mail.bad_params"
    );
    assert!(h.system_orders.borrow().is_empty(), "nothing written");
    assert!(h.tx_log.borrow().is_empty(), "no transaction opened");
    // no room for a transaction at the first mail: the page ends there, `next` where it began
    let mut b = upgrading();
    b.fail_system_order = Some(error("server.busy", "busy", json!({})));
    add_view(&b, "f0", json!({ "id": "f0" }));
    let out = upgrade_stock(&b, &json!({ "after": "f0" })).unwrap();
    assert_eq!(out["busy"], true, "{out}");
    assert_eq!(out["done"], 0, "{out}");
    assert_eq!(out["next"], "f0", "{out}");
}

#[test]
fn everyday_adoptions_leave_a_move_to_link_mailbox_room() {
    let mut h = admin_host();
    h.offers = true;
    as_channel(&h, Some("active"));
    // lists and room fit, a move is under way
    h.views.borrow_mut()[0].1["parts"][1]["attributes"]["formerRooms"] = json!(["r-old"]);
    assert!(!crate::channel::ensure(&h, "mb1", "r1").unwrap());
    assert!(adopt_calls(&h).is_empty());
    h.answers
        .borrow_mut()
        .push(Ok(json!({ "id": "mb1", "moved": 3, "skippedCount": 0 })));
    let b = crate::work::Budget::start(&h);
    let a = crate::channel::ensure_moving(&h, "mb1", "r1", &b).unwrap();
    assert_eq!(a.unwrap()["moved"], 3);
    assert_eq!(adopt_calls(&h).len(), 1);
    // without a move nothing is called
    h.views.borrow_mut()[0].1["parts"][1]["attributes"]["formerRooms"] = json!([]);
    assert!(
        crate::channel::ensure_moving(&h, "mb1", "r1", &b)
            .unwrap()
            .is_none()
    );
    assert_eq!(adopt_calls(&h).len(), 1);
}

#[test]
fn a_move_of_the_channel_stops_with_the_budget_and_names_what_is_left() {
    let mut h = admin_host();
    h.offers = true;
    h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
    // the clock moves on 3 s at every reading: after the first call half the budget is gone
    h.tick_ms = 3000;
    let next = json!({ "id": "mb1", "at": 100 });
    h.answers.borrow_mut().extend([Ok(
        json!({ "id": "mb1", "moved": 100, "skipped": ["a.eml"], "skippedCount": 1, "align": ["d1"], "more": true, "next": next }),
    )]);
    // the caller reads the document
    add_view(&h, "d1", json!({ "id": "d1" }));
    let out = link_mailbox_room(&h, &json!({ "id": "mb1" })).unwrap();
    assert_eq!(out["more"], true, "{out}");
    assert_eq!(out["alignLeft"], json!(["d1"]), "{out}");
    assert_eq!(adopt_calls(&h).len(), 1);
    assert!(
        !h.calls
            .borrow()
            .iter()
            .any(|(o, _)| o == crate::work::ALIGN_ROOMS)
    );
}

#[test]
fn the_names_skipped_by_a_move_are_summed_over_its_calls() {
    let mut h = admin_host();
    h.offers = true;
    let next = json!({ "id": "mb1", "at": 100 });
    h.answers.borrow_mut().extend([
        Ok(
            json!({ "id": "mb1", "moved": 100, "skipped": ["a", "b"], "skippedCount": 2, "more": true, "next": next }),
        ),
        Ok(json!({ "id": "mb1", "moved": 1, "skipped": ["b", "c"], "skippedCount": 2 })),
    ]);
    let b = crate::work::Budget::start(&h);
    let a = crate::channel::ensure_moving(&h, "mb1", "r1", &b)
        .unwrap()
        .unwrap();
    assert_eq!(a["skippedCount"], 4, "{a}");
    assert_eq!(a["skipped"], json!(["a", "b", "c"]), "{a}");
    assert_eq!(a["more"], false, "{a}");
    // the names kept are bounded
    let mut g = admin_host();
    g.offers = true;
    let many: Vec<String> = (0..150).map(|i| format!("n{i}")).collect();
    g.answers.borrow_mut().push(Ok(
        json!({ "id": "mb1", "moved": 1, "skipped": many, "skippedCount": 150 }),
    ));
    let a = crate::channel::ensure_moving(&g, "mb1", "r1", &b)
        .unwrap()
        .unwrap();
    assert_eq!(
        a["skipped"].as_array().unwrap().len(),
        crate::channel::MAX_SKIPPED_NAMES
    );
    assert_eq!(a["skippedCount"], 150);
}

#[test]
fn prepare_stock_goes_on_with_a_move_in_the_phase_channel() {
    let mut h = Fake::with_uploads(&[]);
    h.offers = true;
    h.may = true;
    add_view(
        &h,
        "mbA",
        json!({ "id": "mbA", "rooms": ["rA"], "parts": [ { "type": MAILBOX, "attributes": { "name": "A", "server": "s", "account": "a" } },
            { "type": crate::channel::CHANNEL, "attributes": { "name": "A", "kind": "mailbox", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": ["rA"], "formerRooms": ["r-old"] } } ],
            "references": { "room": ["rA"], "channelRoom": ["rA"] } }),
    );
    add_room(&h, "rA");
    h.found.borrow_mut().push((
        "@withoutChannel".into(),
        json!({ "items": [ { "id": "mbA" } ], "next": null }),
    ));
    let next = json!({ "id": "mbA", "at": 100 });
    // the move needs more calls than this one makes (the clock moves on 3 s with every reading)
    h.tick_ms = 3000;
    h.answers.borrow_mut().push(Ok(
        json!({ "id": "mbA", "moved": 100, "skippedCount": 0, "more": true, "next": next }),
    ));
    let out = prepare_stock(&h, &json!({ "after": "channel:" })).unwrap();
    // the next call begins with this mailbox again
    assert_eq!(out["next"], "channel:", "{out}");
    // a half-moved mailbox is not done
    assert_eq!(out["done"], 0, "{out}");
    assert_eq!(out["moving"], 1, "{out}");
    assert_eq!(adopt_calls(&h).len(), 1);
}

fn moving_mailbox_host(answer: Value) -> Fake {
    let mut h = Fake::with_uploads(&[]);
    h.offers = true;
    h.may = true;
    add_view(
        &h,
        "mbA",
        json!({ "id": "mbA", "rooms": ["rA"], "parts": [ { "type": MAILBOX, "attributes": { "name": "A", "server": "s", "account": "a" } },
            { "type": crate::channel::CHANNEL, "attributes": { "name": "A", "kind": "mailbox", "ingestTypes": [MAIL, ATTACHMENT], "ingestRooms": ["rA"], "formerRooms": ["r-old"] } } ],
            "references": { "room": ["rA"], "channelRoom": ["rA"] } }),
    );
    add_room(&h, "rA");
    h.found.borrow_mut().push((
        "@withoutChannel".into(),
        json!({ "items": [ { "id": "mbA" } ], "next": null }),
    ));
    // the clock moves on 3 s with every reading
    h.tick_ms = 3000;
    h.answers.borrow_mut().push(Ok(answer));
    h
}

#[test]
fn a_move_left_half_done_at_the_first_mailbox_keeps_the_cursor_it_began_with() {
    let next = json!({ "id": "mbA", "at": 100 });
    let h = moving_mailbox_host(
        json!({ "id": "mbA", "moved": 100, "skippedCount": 0, "more": true, "next": next }),
    );
    // the caller reads the mailbox the cursor names: it is handed out as it is
    add_view(&h, "mb0", json!({ "id": "mb0" }));
    let out = prepare_stock(&h, &json!({ "after": "channel:mb0" })).unwrap();
    assert_eq!(out["next"], "channel:mb0", "{out}");
    assert_eq!(out["moving"], 1, "{out}");
    assert_eq!(out["done"], 0, "{out}");
}

#[test]
fn prepare_stock_names_the_documents_a_move_left_unaligned() {
    let mut h =
        moving_mailbox_host(json!({ "id": "mbA", "moved": 3, "skippedCount": 0, "align": ["d1"] }));
    // the budget is gone after the call of `dms:adoptChannel`
    h.tick_ms = 10_000;
    add_view(&h, "d1", json!({ "id": "d1" }));
    let out = prepare_stock(&h, &json!({ "after": "channel:" })).unwrap();
    assert_eq!(out["alignLeft"], json!(["d1"]), "{out}");
    // the move itself is through but its alignment is not: the mailbox counts as moving, and the
    // phase does not come back to it (a call again would not align them)
    assert_eq!(out["moving"], 1, "{out}");
    assert_eq!(out["done"], 0, "{out}");
    assert_eq!(out["next"], "mailboxes:", "{out}");
}

#[test]
fn first_failure_names_nothing_the_caller_cannot_read() {
    // an item the caller cannot read is not named, nor are the parameters of its error
    let h = Fake {
        hidden: vec!["mB".into()],
        ..Fake::new()
    };
    let e = error(
        "lock.held",
        "locked",
        json!({ "id": "mB", "holder": "acc1", "expires": "2026-12-25T15:52:47Z" }),
    );
    assert_eq!(
        crate::mailbox::failure_entry(&h, "id", "mB", &e),
        json!({ "id": null, "error": "lock.held" })
    );
    assert_eq!(
        crate::mailbox::failure_entry(&h, "mail", "nowhere", &e),
        json!({ "mail": null, "error": "lock.held" })
    );
    assert!(h.aborted.borrow().is_none(), "reading aborts nothing");
}

#[test]
fn first_failure_keeps_only_harmless_parameters() {
    // a readable item is named; the lock holder and other objects never show
    let h = Fake::new();
    add_view(
        &h,
        "mA",
        json!({ "id": "mA", "parts": [], "references": {} }),
    );
    let e = error(
        "lock.held",
        "locked",
        json!({ "id": "mA", "holder": "acc1", "mode": "write", "op_index": 0, "expires": "2026-12-25T15:52:47Z", "part": "pX" }),
    );
    assert_eq!(
        crate::mailbox::failure_entry(&h, "mail", "mA", &e),
        json!({ "mail": "mA", "error": "lock.held", "params": { "id": "mA", "mode": "write", "op_index": 0, "expires": "2026-12-25T15:52:47Z" } })
    );
    // an id of another object shows only when the caller can read it
    let other = error(
        "mail.would_be_refused",
        "refused",
        json!({ "id": "oX", "art": "write@dms:Document" }),
    );
    assert_eq!(
        crate::mailbox::failure_entry(&h, "mail", "mA", &other),
        json!({ "mail": "mA", "error": "mail.would_be_refused", "params": { "art": "write@dms:Document" } })
    );
    let bare = error(
        "version.changed",
        "changed",
        json!({ "objects": [{ "id": "oX" }] }),
    );
    assert_eq!(
        crate::mailbox::failure_entry(&h, "mail", "mA", &bare),
        json!({ "mail": "mA", "error": "version.changed" })
    );
}

#[test]
fn the_drones_read_the_failures_their_filters_ask() {
    // a filter asking `failedAt` of a processing type reads its failure type (`<Type>Failure`):
    // without read on it a drone that locks the type would see work whose failure hangs
    let src = include_str!("../../../i3cm/module.ts");
    let start = src.find("export const filters").unwrap();
    let end = src[start..].find("\n};").unwrap() + start;
    let asked: Vec<String> = src[start..end]
        .lines()
        .filter(|l| l.contains("failedAt"))
        .map(|l| {
            let s = l.find("type: \"").unwrap() + 7;
            let e = l[s..].find('"').unwrap() + s;
            l[s..e].to_string()
        })
        .collect();
    for t in [
        "mail:SendOrder",
        "mail:ArchiveOrder",
        "mail:ArchivePdf",
        "mail:TnefOrder",
        "mail:CutRecord",
        "mail:RecheckOrder",
        "mail:Recheck",
    ] {
        assert!(asked.iter().any(|a| a == t), "{t}");
    }
    let mut checked = 0;
    for drone in ["archiver", "tnefReader", "cutter"] {
        let rights = catalog_rights(drone);
        for room in ["mail", "mail-private"] {
            for t in &asked {
                if holds(&rights, "write", t, room) {
                    checked += 1;
                    let failure = format!("{t}Failure");
                    assert!(
                        holds(&rights, "read", &failure, room),
                        "{drone} {failure} {room}"
                    );
                }
            }
        }
    }
    // archive order and PDF, TNEF order, cut record, re-check order and re-check, in both rooms
    assert_eq!(checked, 12);
}

#[test]
fn the_upgrade_names_no_item_the_caller_cannot_read() {
    // upgradeStock writes as the carrier, but `inbox.firstFailure` names an item only when the
    // caller reads it: not when it is hidden, and not when reading it fails otherwise
    for (hidden, fails) in [(true, false), (false, true)] {
        let mut f = Fake::new();
        f.system = true;
        if hidden {
            f.hidden.push("om".into());
        }
        if fails {
            f.get_fails.push(("om".into(), "server.busy".into()));
        }
        add_view(
            &f,
            "om",
            json!({ "id": "om", "room": "r1", "parts": [ { "type": MAIL, "attributes": {} } ], "content": { "sha256": "cd".repeat(32), "mediaType": "message/rfc822" } }),
        );
        f.found
            .borrow_mut()
            .push(("@importedStock".into(), json!([{ "id": "om" }])));
        f.fail_system_order = Some(error(
            "lock.held",
            "locked",
            json!({ "id": "om", "holder": "acc1", "mode": "write" }),
        ));
        let out =
            crate::inbox::upgrade_inbox(&f, true, None, &crate::work::Budget::start(&f)).unwrap();
        assert_eq!(out["failed"], 1, "{out}");
        assert_eq!(
            out["firstFailure"],
            json!({ "id": null, "error": "lock.held" }),
            "hidden {hidden}, fails {fails}"
        );
    }
}

#[test]
fn first_failure_keeps_only_scalar_parameters() {
    // an allowed parameter with an object or list value could carry what the caller may not see
    let h = Fake::new();
    add_view(
        &h,
        "mA",
        json!({ "id": "mA", "parts": [], "references": {} }),
    );
    let e = error(
        "tx.too_many",
        "too many",
        json!({ "limit": 8, "field": { "holder": "acc1" }, "mode": ["write"], "expected": true, "current": null }),
    );
    assert_eq!(
        crate::mailbox::failure_entry(&h, "mail", "mA", &e),
        json!({ "mail": "mA", "error": "tx.too_many", "params": { "limit": 8, "expected": true } })
    );
}

// ---- letterheads as template series of `tpl` ----

const SERIES_HTML: &str =
    "<html><body><img src=\"logo.png\" alt=\"Logo\" width=\"1\">{{ content }}</body></html>";

/// A sending host whose draft `d1` points to the letterhead series `ts1`: its edition in force
/// `te2` and an earlier edition `te1`, each with the logo and the text frame as assets (the text
/// frame signs with `Club` and `Old club`).
fn series_host(md: &str) -> Fake {
    let mut h = sending_host();
    h.texts.retain(|(i, _, _)| i != "d1");
    h.texts.push(("d1".into(), TEXT_MD.into(), md.into()));
    let mut d = draft_view("draft");
    d["references"] = json!({ "mailbox": ["mb1"], "letterheadSeries": ["ts1"] });
    add_view(&h, "d1", d);
    // the sender reads the series (tpl:user at its room)
    h.grants
        .push(("ts1".into(), crate::letterhead::READ_SERIES.into(), true));
    add_view(
        &h,
        "ts1",
        json!({ "id": "ts1", "parts": [
            { "type": TPL_TEMPLATE, "attributes": { "name": "Club", "kind": "other" } },
            { "type": LETTERHEAD_SERIES, "attributes": {} } ],
        "references": { "current": ["te2"], "editions": ["te1", "te2"] } }),
    );
    for (e, n, sig) in [("te1", 1, "Old club"), ("te2", 2, "Club")] {
        let (logo, txt) = (format!("{e}-logo"), format!("{e}-txt"));
        add_view(
            &h,
            e,
            json!({ "id": e, "frozen": true,
            "parts": [ { "type": TPL_EDITION, "attributes": { "number": n, "engine": "typst", "output": "pdf" } } ],
            "content": { "filename": "letterhead.html", "mediaType": "text/html" },
            "references": { "template": ["ts1"], "assets": [logo, txt] } }),
        );
        h.contents.push((e.into(), SERIES_HTML.as_bytes().to_vec()));
        add_view(
            &h,
            &logo,
            json!({ "id": logo, "parts": [ { "type": TPL_ASSET, "attributes": { "name": "logo.png" } } ],
            "content": { "filename": "logo.png", "mediaType": "image/png" } }),
        );
        h.contents
            .push((logo.clone(), B64.decode(PNG_1X1).unwrap()));
        add_view(
            &h,
            &txt,
            json!({ "id": txt, "parts": [ { "type": TPL_ASSET, "attributes": { "name": crate::letterhead::TEXT_FRAME } } ],
            "content": { "filename": "letterhead.txt", "mediaType": "text/plain" } }),
        );
        h.contents.push((
            txt.clone(),
            format!("{{{{ content }}}}\n-- \n{sig}").into_bytes(),
        ));
    }
    h
}

/// The letterheads `@stockLetterhead` finds, in this order.
fn stock_order(h: &Fake, ids: &[&str]) {
    h.found
        .borrow_mut()
        .retain(|(k, _)| k != "@stockLetterhead");
    let items: Vec<Value> = ids.iter().map(|i| json!({ "id": i })).collect();
    h.found
        .borrow_mut()
        .push(("@stockLetterhead".into(), Value::Array(items)));
}

/// Puts view `v` in place of the view of `id`.
fn put_view(h: &Fake, id: &str, v: Value) {
    h.views.borrow_mut().retain(|(i, _)| i != id);
    add_view(h, id, v);
}

fn set_refs(h: &Fake, id: &str, end: &str, ids: Value) {
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == id)
        .unwrap()
        .1["references"][end] = ids;
}

#[test]
fn a_letterhead_series_frames_the_message_in_its_edition_in_force() {
    let h = series_host("Hello **Bob**");
    send(&h, &json!({ "id": "d1" })).unwrap();
    let text = stored(&h, "d1");
    let parsed = crate::parse::parse(text.as_bytes(), None).unwrap();
    let html = parsed.mail.html.clone().unwrap();
    assert!(
        html.contains("cid:img1") && html.contains("<strong>Bob</strong>"),
        "the logo is embedded from the asset: {html}"
    );
    let txt = parsed.mail.txt.clone().unwrap();
    assert!(
        txt.contains("Club") && !txt.contains("Old club"),
        "the text frame of the edition in force: {txt}"
    );
    let ops = sys_ops(&h);
    let up = ops.iter().find(|o| o["op"] == "update").unwrap();
    assert_eq!(up["types"][MAIL]["letterheadName"], "Club");
    assert!(
        ops.iter().any(|o| o["op"] == "link"
            && o["reference"] == LINK_LETTERHEAD_EDITION
            && o["from"] == "d1"
            && o["to"] == "te2"),
        "the edition is recorded: {ops:#?}"
    );
    assert!(!ops.iter().any(|o| o["op"] == "unlink"));
}

#[test]
fn a_mail_built_again_keeps_the_edition_it_was_built_in() {
    // the mail was built in edition 1 before: it is built in it again, and nothing is relinked
    let h = series_host("Hi");
    set_refs(&h, "d1", "letterheadEdition", json!(["te1"]));
    send(&h, &json!({ "id": "d1" })).unwrap();
    let parsed = crate::parse::parse(stored(&h, "d1").as_bytes(), None).unwrap();
    assert!(parsed.mail.txt.unwrap().contains("Old club"));
    assert!(
        !sys_ops(&h)
            .iter()
            .any(|o| o["reference"] == LINK_LETTERHEAD_EDITION),
        "the edition stays"
    );
    // an edition of another series does not count: the edition in force, relinked
    let h = series_host("Hi");
    add_view(
        &h,
        "te9",
        json!({ "id": "te9", "frozen": true, "parts": [ { "type": TPL_EDITION, "attributes": { "number": 1 } } ],
        "content": { "mediaType": "text/html" }, "references": { "template": ["ts9"] } }),
    );
    set_refs(&h, "d1", "letterheadEdition", json!(["te9"]));
    send(&h, &json!({ "id": "d1" })).unwrap();
    let ops = sys_ops(&h);
    assert!(
        ops.iter()
            .any(|o| o["op"] == "unlink" && o["end"] == "letterheadEdition")
    );
    assert!(ops.iter().any(|o| o["op"] == "link" && o["to"] == "te2"));
}

#[test]
fn a_series_that_is_no_letterhead_or_has_no_edition_stops_the_build() {
    // not a template series at all
    let h = series_host("Hi");
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "ts1")
        .unwrap()
        .1["parts"]
        .as_array_mut()
        .unwrap()
        .retain(|p| p["type"] != TPL_TEMPLATE);
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead", "{e}");
    assert!(sys_ops(&h).is_empty(), "nothing written");
    // no edition in force
    let h = series_host("Hi");
    set_refs(&h, "ts1", "current", json!([]));
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead", "{e}");
    // an SVG asset
    let h = series_host("Hi");
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "te2-logo")
        .unwrap()
        .1["content"]["mediaType"] = json!("image/svg+xml");
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead", "{e}");
    // the caller cannot read the series: never built without the frame
    let mut h = series_host("Hi");
    h.hidden.push("ts1".into());
    h.grants.retain(|(i, _, _)| i != "ts1");
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead", "{e}");
    assert!(
        e.contains("tpl:user") && e.contains("read@tpl:Template") && !e.contains("ts1"),
        "the right it lacks named, no id of the series: {e}"
    );
    assert!(sys_ops(&h).is_empty(), "nothing written");
}

#[test]
fn a_retired_series_still_frames_the_drafts_linked_to_it() {
    let h = series_host("Hi");
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "ts1")
        .unwrap()
        .1["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "type": TPL_RETIRED, "attributes": { "retiredSince": "2026-12-01T00:00:00Z" } }));
    send(&h, &json!({ "id": "d1" })).unwrap();
    let parsed = crate::parse::parse(stored(&h, "d1").as_bytes(), None).unwrap();
    assert!(parsed.mail.txt.unwrap().contains("Club"));
}

#[test]
fn the_link_to_the_series_ends_when_the_mail_is_sent() {
    let mut h = series_host("Hi");
    h.may = true;
    set_refs(&h, "d1", "letterheadEdition", json!(["te2"]));
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["sendStatus"] = json!("queued");
    sent(&h, &json!({ "id": "d1", "status": "sent" })).unwrap();
    let ops = sys_ops(&h);
    assert!(ops.iter().any(|o| o["op"] == "unlink"
        && o["id"] == "d1"
        && o["end"] == "letterheadSeries"
        && o["reference"] == LINK_LETTERHEAD_SERIES));
    assert!(
        !ops.iter().any(|o| o["end"] == "letterheadEdition"),
        "the frozen edition stays with the mail"
    );
    // freezing ends the link to the series as well
    let v = json!({ "references": { "letterheadSeries": ["ts1"], "letterheadEdition": ["te2"] } });
    assert_eq!(
        crate::freeze::letterhead_ops("d1", &v),
        vec![
            json!({ "op": "unlink", "id": "d1", "end": "letterheadSeries", "reference": LINK_LETTERHEAD_SERIES })
        ]
    );
}

#[test]
fn a_draft_points_only_to_a_readable_marked_series_in_force() {
    let mut h = series_host("Hi");
    h.grants.retain(|(i, _, _)| i != "ts1");
    let link = |other: &str| json!({ "phase": "before", "on": "link", "type": MAIL, "end": "letterheadSeries", "id": "d1", "other": other });
    // the writer may not read it: "cannot be read", naming neither the series nor what it is
    let unread = check_letterhead_series(&h, &link("ts1")).unwrap_err();
    assert_eq!(err_id(&unread), "mail.bad_letterhead", "{unread}");
    assert!(
        unread.contains("cannot be read") && !unread.contains("ts1"),
        "{unread}"
    );
    let e = check_letterhead_series(&h, &link("nowhere")).unwrap_err();
    assert_eq!(e, unread, "a series that is gone reads the same");
    h.grants
        .push(("ts1".into(), crate::letterhead::READ_SERIES.into(), true));
    assert_eq!(
        check_letterhead_series(&h, &link("ts1")).unwrap(),
        json!({})
    );
    // not marked, without an edition in force, retired, not a series, gone
    add_view(
        &h,
        "ts2",
        json!({ "id": "ts2", "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "Invoice", "kind": "invoice" } } ], "references": { "current": ["x"] } }),
    );
    add_view(
        &h,
        "ts3",
        json!({ "id": "ts3", "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "New" } }, { "type": LETTERHEAD_SERIES, "attributes": {} } ], "references": {} }),
    );
    add_view(
        &h,
        "ts4",
        json!({ "id": "ts4", "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "Old" } }, { "type": LETTERHEAD_SERIES, "attributes": {} }, { "type": TPL_RETIRED, "attributes": { "retiredSince": "2026-12-01T00:00:00Z" } } ], "references": { "current": ["x"] } }),
    );
    for s in ["ts2", "ts3", "ts4", "mb1"] {
        let e = check_letterhead_series(&h, &link(s)).unwrap_err();
        assert_eq!(
            e, unread,
            "{s}: nothing said about a series the writer cannot read"
        );
        h.grants
            .push((s.into(), crate::letterhead::READ_SERIES.into(), true));
        let e = check_letterhead_series(&h, &link(s)).unwrap_err();
        assert_eq!(err_id(&e), "mail.bad_letterhead", "{s}: {e}");
        assert!(!e.contains("cannot be read"), "{s}: {e}");
    }
    // a plain read right is not the right on the series
    h.grants.push(("ts7".into(), "read".into(), true));
    add_view(
        &h,
        "ts7",
        json!({ "id": "ts7", "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "L", "kind": "other" } }, { "type": LETTERHEAD_SERIES, "attributes": {} } ], "references": { "current": ["x"] } }),
    );
    assert_eq!(
        check_letterhead_series(&h, &link("ts7")).unwrap_err(),
        unread
    );
    // a series of kind `letterhead` (tpl 0.5.0-alpha.3) is a letterhead with or without the mark;
    // one of kind `other` only with it; a series of another kind is none, marked or not
    for (s, kind, marked, ok) in [
        ("ts5", "letterhead", true, true),
        ("tk4", "letterhead", false, true),
        ("tk3", "other", false, false),
        ("ts6", "invoice", true, false),
        ("tk8", "invoice", false, false),
    ] {
        let mut parts =
            vec![json!({ "type": TPL_TEMPLATE, "attributes": { "name": "L", "kind": kind } })];
        if marked {
            parts.push(json!({ "type": LETTERHEAD_SERIES, "attributes": {} }));
        }
        add_view(
            &h,
            s,
            json!({ "id": s, "parts": parts, "references": { "current": ["x"] } }),
        );
        h.grants
            .push((s.into(), crate::letterhead::READ_SERIES.into(), true));
        assert_eq!(
            check_letterhead_series(&h, &link(s)).is_ok(),
            ok,
            "{kind} {marked}"
        );
    }
    // unlinking is free; other ends are not this hook's
    let un = json!({ "phase": "before", "on": "unlink", "type": MAIL, "end": "letterheadSeries", "id": "d1", "other": "ts2" });
    assert!(check_letterhead_series(&h, &un).is_ok());
    // the edition a mail was built in is linked only by the module; unlinking is free (a mail
    // deleted ends its links)
    let p = json!({ "phase": "before", "on": "link", "type": MAIL, "end": "letterheadEdition", "id": "x1", "other": "y1" });
    let e = check_letterhead_series(&h, &p).unwrap_err();
    assert_eq!(err_id(&e), "mail.module_only", "{e}");
    let p = json!({ "phase": "before", "on": "unlink", "type": MAIL, "end": "letterheadEdition", "id": "x1", "other": "y1" });
    assert!(check_letterhead_series(&h, &p).is_ok());
    h.system = true;
    let p = json!({ "phase": "before", "on": "link", "type": MAIL, "end": "letterheadEdition", "id": "d1", "other": "te2" });
    assert!(check_letterhead_series(&h, &p).is_ok());
    // the carrier bringing drafts over is not asked whether it reads the series
    h.grants.retain(|(i, _, _)| i != "ts1");
    assert!(check_letterhead_series(&h, &link("ts1")).is_ok());
}

#[test]
fn only_a_draft_gets_a_letterhead_series() {
    let h = series_host("Hi");
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["sendStatus"] = json!("queued");
    let p = json!({ "phase": "commit", "id": "d1", "triggers": [ { "on": "link", "end": "letterheadSeries" } ] });
    let e = check_mail(&h, &p).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_a_draft", "{e}");
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "d1")
        .unwrap()
        .1["parts"][0]["attributes"]["sendStatus"] = json!("draft");
    assert!(check_mail(&h, &p).is_ok());
}

/// A host for the letterhead phases of `prepareStock`: the caller manages mailboxes, the kernel
/// offers calls; the room `tpl` lies beside the module room `mail` below the root room, the room
/// `letterheads` below it; the letterheads `lh1` (with a text frame, a description and the file
/// `lf1`), `lh2` (brought over before) and `lh3` (a frame without the slot); `ts1` a marked series
/// in force.
fn letterhead_stock_host() -> Fake {
    let mut h = Fake::with_uploads(&[]);
    h.may = true;
    h.offers = true;
    h.mailboxes = vec![json!({ "id": "mbA" })];
    add_view(
        &h,
        "room-mail",
        json!({ "id": "room-mail", "parts": [ { "type": ROOM, "attributes": { "name": "mail" } } ], "references": { "parent": ["root"] } }),
    );
    h.found.borrow_mut().push((
        "name = 'tpl'".into(),
        json!([
            { "id": "room-x", "references": { "parent": ["room-other"] } },
            { "id": "room-tpl", "references": { "parent": ["root"] } },
        ]),
    ));
    h.found.borrow_mut().push((
        "name = 'letterheads'".into(),
        json!([
            { "id": "room-y", "references": { "parent": ["root"] } },
            { "id": "room-lh", "references": { "parent": ["room-tpl"] } },
        ]),
    ));
    for (sid, name) in [("ts1", "Club"), ("ts0", "Done")] {
        add_view(
            &h,
            sid,
            json!({ "id": sid, "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": name, "kind": "other" } }, { "type": LETTERHEAD_SERIES, "attributes": {} } ], "references": { "current": ["te1"] } }),
        );
    }
    h.found.borrow_mut().push((
        "@stockLetterhead".into(),
        json!([ { "id": "lh1" }, { "id": "lh2" }, { "id": "lh3" } ]),
    ));
    add_view(
        &h,
        "lh1",
        json!({ "id": "lh1", "parts": [ { "type": LETTERHEAD, "attributes": { "name": "Club", "html": SERIES_HTML, "txt": "{{ content }}\n-- \nClub", "description": "The club's" } } ],
        "references": { "files": ["lf1"], "mails": ["d1"] } }),
    );
    add_view(
        &h,
        "lf1",
        json!({ "id": "lf1", "parts": [ { "type": LETTERHEAD_FILE, "attributes": { "name": "logo.png" } } ], "content": { "filename": "logo.png", "mediaType": "image/png" } }),
    );
    h.contents
        .push(("lf1".into(), B64.decode(PNG_1X1).unwrap()));
    add_view(
        &h,
        "lh2",
        json!({ "id": "lh2", "parts": [ { "type": LETTERHEAD, "attributes": { "name": "Done", "html": "<p>{{ content }}</p>", "convertedTo": "ts0" } } ], "references": {} }),
    );
    add_view(
        &h,
        "lh3",
        json!({ "id": "lh3", "parts": [ { "type": LETTERHEAD, "attributes": { "name": "Broken", "html": "<p>no slot</p>" } } ], "references": {} }),
    );
    h
}

#[test]
fn prepare_stock_makes_a_published_series_of_every_letterhead() {
    let h = letterhead_stock_host();
    stock_order(&h, &["lh3", "lh2", "lh1"]);
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(out["phase"], "letterheads");
    assert_eq!(
        (&out["done"], &out["passed"], &out["failed"]),
        (&json!(1), &json!(1), &json!(1)),
        "{out}"
    );
    assert_eq!(out["firstFailure"]["letterhead"], "lh3");
    assert_eq!(out["firstFailure"]["error"], "mail.bad_letterhead");
    assert_eq!(
        out["next"], "letterheads:lh1",
        "the call ends after its one publication"
    );
    let orders = h.system_orders.borrow().clone();
    assert_eq!(
        orders.len(),
        2,
        "the series of the one letterhead brought over, then its record at the letterhead"
    );
    assert_eq!(
        orders[1],
        json!([ { "op": "update", "id": "lh1", "types": { LETTERHEAD: { "convertedTo": "id-lhs:lh1" } } } ])
    );
    let ops = orders[0].as_array().unwrap().clone();
    assert_eq!(
        ops[0],
        json!({ "op": "hold", "id": "lh1" }),
        "the letterhead held first"
    );
    assert_eq!(
        h.tx_log.borrow().clone(),
        vec!["begin:tx1".to_string(), "end:tx1".to_string()],
        "in a transaction of its own"
    );
    let s = create(&ops, "lhs:lh1");
    assert_eq!(s["room"], "room-lh", "in the room letterheads below tpl");
    // of kind letterhead (tpl 0.5.0-alpha.3): no mark, `convertedTo` keeps it from coming twice
    assert_eq!(
        s["types"][TPL_TEMPLATE],
        json!({ "name": "Club", "kind": "letterhead" })
    );
    assert!(s["types"].get(LETTERHEAD_SERIES).is_none(), "{s}");
    assert!(
        ops.iter()
            .filter(|o| o["op"] == "create")
            .all(|o| o["room"] == "room-lh")
    );
    let e = create(&ops, "lhe:lh1");
    assert_eq!(
        e["types"][TPL_EDITION],
        json!({ "engine": "typst", "output": "pdf" })
    );
    assert!(ops.iter().any(|o| o["op"] == "link"
        && o["reference"] == LINK_TPL_EDITION_TEMPLATE
        && o["from"] == "lhe:lh1"
        && o["to"] == "lhs:lh1"));
    let html = ops
        .iter()
        .find(|o| o["op"] == "content" && o["id"] == "lhe:lh1")
        .unwrap();
    assert_eq!(html["mediaType"], "text/html");
    assert_eq!(
        B64.decode(html["base64"].as_str().unwrap()).unwrap(),
        SERIES_HTML.as_bytes(),
        "inline: no ticket of module code is valid in the transaction"
    );
    let names: Vec<Value> = ops
        .iter()
        .filter(|o| o["op"] == "create" && o["types"].get(TPL_ASSET).is_some())
        .map(|o| o["types"][TPL_ASSET]["name"].clone())
        .collect();
    assert_eq!(names, vec![json!("letterhead.txt"), json!("logo.png")]);
    assert!(
        ops.iter()
            .filter(|o| o["op"] == "link" && o["reference"] == LINK_TPL_ASSET_EDITION)
            .all(|o| o["to"] == "lhe:lh1")
    );
    assert!(
        ops.iter().any(|o| o["op"] == "content"
            && o["mediaType"] == "image/png"
            && o["base64"] == B64.encode(B64.decode(PNG_1X1).unwrap())),
        "the file inline, read as the carrier"
    );
    assert!(
        !ops.iter()
            .any(|o| o.get("upload").is_some() || o.get("ticket").is_some())
    );
    assert!(
        ops.iter().any(|o| o["op"] == "text"
            && o["id"] == "lhs:lh1"
            && o["textType"] == "tpl:description")
    );
    assert_eq!(
        h.calls.borrow().clone(),
        vec![(
            "tpl:publish".to_string(),
            json!({ "template": "id-lhs:lh1", "draft": "id-lhe:lh1" })
        )]
    );
}

#[test]
fn prepare_stock_brings_letterheads_over_only_for_who_manages_mailboxes() {
    // a caller who manages no mailbox: every letterhead is skipped, nothing written
    let mut h = letterhead_stock_host();
    h.may = false;
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(out["skipped"], 3, "{out}");
    assert!(h.system_orders.borrow().is_empty() && h.calls.borrow().is_empty());
    // a kernel that offers no calls refuses before writing
    let mut h = letterhead_stock_host();
    h.offers = false;
    let e = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.no_call", "{e}");
    assert!(h.system_orders.borrow().is_empty());
    // a file the edition could not take (named `template`) keeps the letterhead back
    let h = letterhead_stock_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lf1")
        .unwrap()
        .1["parts"][0]["attributes"]["name"] = json!("template");
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["failed"]),
        (&json!(0), &json!(2)),
        "{out}"
    );
    assert_eq!(out["firstFailure"]["letterhead"], "lh1");
    assert!(h.calls.borrow().is_empty());
}

#[test]
fn prepare_stock_moves_drafts_to_the_series_of_their_letterhead() {
    let h = letterhead_stock_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lh1")
        .unwrap()
        .1["parts"][0]["attributes"]["convertedTo"] = json!("ts1");
    let mail = |id: &str, status: &str, lh: &str| {
        json!({ "id": id, "parts": [ { "type": MAIL, "attributes": { "sendStatus": status } } ],
            "references": { "mailbox": ["mbA"], "letterhead": [lh] } })
    };
    add_view(&h, "m1", mail("m1", "draft", "lh1"));
    add_view(&h, "m2", mail("m2", "queued", "lh1"));
    add_view(&h, "m3", mail("m3", "draft", "lh3"));
    h.found.borrow_mut().insert(
        0,
        (
            "@onOldLetterhead".into(),
            json!({ "items": [ { "id": "m1" }, { "id": "m2" }, { "id": "m3" } ], "next": null }),
        ),
    );
    let out = prepare_stock(&h, &json!({ "after": "letterheadDrafts:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["passed"], &out["skipped"]),
        (&json!(1), &json!(1), &json!(1)),
        "a queued mail keeps its frame, a draft whose letterhead has no series waits: {out}"
    );
    assert_eq!(out["next"], Value::Null);
    assert_eq!(
        last_sys(&h),
        json!([
            { "op": "unlink", "id": "m1", "end": "letterhead", "reference": LINK_LETTERHEAD },
            { "op": "link", "reference": LINK_LETTERHEAD_SERIES, "from": "m1", "to": "ts1" },
        ])
    );
}

#[test]
fn prepare_stock_makes_the_room_of_letterheads_below_tpl_when_it_is_missing() {
    let h = letterhead_stock_host();
    h.found
        .borrow_mut()
        .retain(|(k, _)| k != "name = 'letterheads'");
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    // made in an order of the carrier, outside any transaction (a room cannot be written in one);
    // the letterheads go into it from the next call on
    assert_eq!(
        (&out["done"], &out["madeRoom"], &out["next"]),
        (&json!(0), &json!("letterheads"), &json!("letterheads:")),
        "{out}"
    );
    assert!(h.tx_log.borrow().is_empty(), "no transaction");
    assert_eq!(
        h.system_orders.borrow().clone(),
        vec![json!([
            { "op": "create", "ref": "lhroom:room-tpl", "room": "room-tpl", "types": { ROOM: { "name": "letterheads" } } },
            { "op": "link", "reference": LINK_PARENT, "from": "lhroom:room-tpl", "to": "room-tpl" },
        ])]
    );
    assert!(h.calls.borrow().is_empty());
    // two runs made one each: every run takes the same, the smallest id
    let h = letterhead_stock_host();
    h.found
        .borrow_mut()
        .retain(|(k, _)| k != "name = 'letterheads'");
    h.found.borrow_mut().push((
        "name = 'letterheads'".into(),
        json!([
            { "id": "room-lh2", "references": { "parent": ["room-tpl"] } },
            { "id": "room-lh1", "references": { "parent": ["room-tpl"] } },
        ]),
    ));
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(out["done"], 1, "{out}");
    assert_eq!(
        create(h.system_orders.borrow()[0].as_array().unwrap(), "lhs:lh1")["room"],
        "room-lh1"
    );
}

#[test]
fn a_letterhead_with_a_blank_file_name_fails_alone() {
    // as the stock of an earlier version can hold it: the others are still brought over
    let h = letterhead_stock_host();
    add_view(
        &h,
        "lf3",
        json!({ "id": "lf3", "parts": [ { "type": LETTERHEAD_FILE, "attributes": { "name": "   " } } ], "content": { "filename": "x.png", "mediaType": "image/png" } }),
    );
    put_view(
        &h,
        "lh3",
        json!({ "id": "lh3", "parts": [ { "type": LETTERHEAD, "attributes": { "name": "Blank", "html": "<p>{{ content }}</p>" } } ], "references": { "files": ["lf3"] } }),
    );
    stock_order(&h, &["lh3", "lh2", "lh1"]);
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["passed"], &out["failed"]),
        (&json!(1), &json!(1), &json!(1)),
        "{out}"
    );
    assert_eq!(
        out["firstFailure"],
        json!({ "letterhead": "lh3", "error": "mail.bad_letterhead", "reason": "file lf3 has no name" })
    );
}

#[test]
fn the_mark_goes_only_onto_a_series_of_a_letterhead_kind() {
    let h = series_host("Hi");
    let attach = |id: &str| {
        json!({ "phase": "before", "on": "create", "type": LETTERHEAD_SERIES, "id": id,
            "op": { "op": "attach", "id": id, "types": { LETTERHEAD_SERIES: {} } } })
    };
    for (s, kind, ok) in [
        ("ts5", "letterhead", true),
        ("ts6", "invoice", false),
        ("ts8", "other", true),
    ] {
        add_view(
            &h,
            s,
            json!({ "id": s, "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "L", "kind": kind } } ], "references": {} }),
        );
        let r = check_letterhead_series(&h, &attach(s));
        assert_eq!(r.is_ok(), ok, "{kind}: {r:?}");
        if let Err(e) = r {
            assert_eq!(err_id(&e), "mail.bad_letterhead");
            assert!(e.contains("tpl:user"), "{e}");
        }
    }
    // a series made with the mark: the kind written counts
    let made = |kind: &str| {
        json!({ "phase": "before", "on": "create", "type": LETTERHEAD_SERIES,
            "op": { "op": "create", "types": { TPL_TEMPLATE: { "name": "N", "kind": kind }, LETTERHEAD_SERIES: {} } } })
    };
    assert!(check_letterhead_series(&h, &made("other")).is_ok());
    assert!(check_letterhead_series(&h, &made("dunning")).is_err());
}

#[test]
fn another_module_may_update_an_attachment_with_an_open_order() {
    // dms writes `contentHash` of a document whose attachment waits for unpacking: no value of the
    // order's type is written
    let h = Fake::new();
    let p = json!({ "phase": "before", "on": "update", "type": "mail:TnefOrder", "id": "a1",
        "op": { "op": "update", "id": "a1", "types": { DOCUMENT: { "contentHash": null } } } });
    assert!(check_module_only(&h, &p).is_ok());
    // a value of the order is still the module's
    let p = json!({ "phase": "before", "on": "update", "type": "mail:TnefOrder", "id": "a1",
        "op": { "op": "update", "id": "a1", "types": { "mail:TnefOrder": { "status": "done" } } } });
    assert_eq!(
        err_id(&check_module_only(&h, &p).unwrap_err()),
        "mail.module_only"
    );
}

#[test]
fn prepare_stock_never_writes_a_letterhead_over_twice() {
    // the record is the letterhead's: a series that lost its mark does not bring it over again
    let h = letterhead_stock_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lh1")
        .unwrap()
        .1["parts"][0]["attributes"]["convertedTo"] = json!("ts1");
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["passed"]),
        (&json!(0), &json!(2)),
        "{out}"
    );
    assert!(h.calls.borrow().is_empty());
    // only the module writes the record
    let mut h = letterhead_stock_host();
    h.system = false;
    let p = json!({ "phase": "before", "on": "write", "type": LETTERHEAD, "id": "lh3",
        "op": { "op": "update", "id": "lh3", "types": { LETTERHEAD: { "convertedTo": "ts9" } } } });
    let e = check_letterhead(&h, &p).unwrap_err();
    assert_eq!(err_id(&e), "mail.module_only", "{e}");
    h.system = true;
    assert!(check_letterhead(&h, &p).is_ok());
}

#[test]
fn prepare_stock_checks_a_letterhead_as_tpl_checks_an_edition() {
    let file = |h: &Fake, id: &str, name: &str| {
        h.views.borrow_mut().retain(|(i, _)| i != id);
        add_view(
            h,
            id,
            json!({ "id": id, "parts": [ { "type": LETTERHEAD_FILE, "attributes": { "name": name } } ], "content": { "filename": "x.png", "mediaType": "image/png" } }),
        );
    };
    let failed_lh1 = |h: &Fake, why: &str| {
        let out = prepare_stock(h, &json!({ "after": "letterheads:" })).unwrap();
        assert_eq!(
            (&out["done"], &out["failed"]),
            (&json!(0), &json!(2)),
            "{why}: {out}"
        );
        assert_eq!(out["firstFailure"]["letterhead"], "lh1", "{why}");
        assert!(h.calls.borrow().is_empty(), "{why}: nothing published");
        assert!(
            h.system_orders.borrow().is_empty(),
            "{why}: nothing written"
        );
    };
    // a name that is blank once trimmed
    let h = letterhead_stock_host();
    file(&h, "lf1", "   ");
    failed_lh1(&h, "blank name");
    // two names alike once trimmed
    let h = letterhead_stock_host();
    file(&h, "lf2", " logo.png ");
    set_refs(&h, "lh1", "files", json!(["lf1", "lf2"]));
    failed_lh1(&h, "names alike");
    // more assets than an edition takes, the text frame counted
    let h = letterhead_stock_host();
    let ids: Vec<String> = (0..100).map(|i| format!("lfx{i}")).collect();
    for (i, id) in ids.iter().enumerate() {
        file(&h, id, &format!("f{i}.png"));
    }
    set_refs(&h, "lh1", "files", json!(ids));
    failed_lh1(&h, "too many assets");
}

#[test]
fn prepare_stock_brings_each_letterhead_over_in_a_transaction_of_its_own() {
    // the transaction of the first letterhead is refused: counted, the next one goes on
    let h = letterhead_stock_host();
    add_view(
        &h,
        "lh4",
        json!({ "id": "lh4", "parts": [ { "type": LETTERHEAD, "attributes": { "name": "Second", "html": "<p>{{ content }}</p>" } } ], "references": {} }),
    );
    h.found
        .borrow_mut()
        .retain(|(k, _)| k != "@stockLetterhead");
    h.found.borrow_mut().push((
        "@stockLetterhead".into(),
        json!([ { "id": "lh1" }, { "id": "lh4" } ]),
    ));
    h.refuse_end_ids.borrow_mut().push("lh1".into());
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["failed"]),
        (&json!(1), &json!(1)),
        "{out}"
    );
    assert_eq!(
        out["firstFailure"],
        json!({ "letterhead": "lh1", "error": "integrity.violated", "params": { "id": "lh1" } })
    );
    assert_eq!(
        h.calls.borrow().clone(),
        vec![(
            "tpl:publish".to_string(),
            json!({ "template": "id-lhs:lh4", "draft": "id-lhe:lh4" })
        )],
        "only the letterhead whose transaction ended is published"
    );
    // a refusal of tpl:publish aborts the call (a call cannot be caught), but the series stays
    // with its record: a later run counts the letterhead in failed and goes on with the others
    let h = letterhead_stock_host();
    h.answers
        .borrow_mut()
        .push(Err(error("tpl.bad_edition", "refused", json!({}))));
    let e = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.letterhead_not_published", "{e}");
    assert!(e.contains("lh1") && e.contains("tpl.bad_edition"), "{e}");
    let committed = h.system_orders.borrow().clone();
    assert_eq!(
        committed[1],
        json!([ { "op": "update", "id": "lh1", "types": { LETTERHEAD: { "convertedTo": "id-lhs:lh1" } } } ])
    );
    let h = letterhead_stock_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lh1")
        .unwrap()
        .1["parts"][0]["attributes"]["convertedTo"] = json!("ts9");
    add_view(
        &h,
        "ts9",
        json!({ "id": "ts9", "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "Club", "kind": "other" } }, { "type": LETTERHEAD_SERIES, "attributes": {} } ], "references": {} }),
    );
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["passed"], &out["failed"]),
        (&json!(0), &json!(1), &json!(2)),
        "{out}"
    );
    assert_eq!(out["firstFailure"]["letterhead"], "lh1");
    assert!(
        h.calls.borrow().is_empty(),
        "never published again by the run"
    );
    // the letterhead is named only when the caller reads it
    let mut h = letterhead_stock_host();
    h.hidden.push("lh1".into());
    h.refuse_end_ids.borrow_mut().push("lh1".into());
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(
        out["firstFailure"],
        json!({ "letterhead": null, "error": "integrity.violated" })
    );
    // a kernel without transactions refuses before writing
    let mut h = letterhead_stock_host();
    h.no_tx = true;
    let e = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.no_transactions", "{e}");
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn a_series_frames_a_draft_by_its_kind_or_its_mark() {
    let unmark = |h: &Fake| {
        h.views
            .borrow_mut()
            .iter_mut()
            .find(|(i, _)| i == "ts1")
            .unwrap()
            .1["parts"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p["type"] != LETTERHEAD_SERIES);
    };
    let kind = |h: &Fake, k: &str| {
        let mut v = h.views.borrow_mut();
        let sv = &mut v.iter_mut().find(|(i, _)| i == "ts1").unwrap().1;
        for p in sv["parts"].as_array_mut().unwrap() {
            if p["type"] == TPL_TEMPLATE {
                p["attributes"]["kind"] = json!(k);
            }
        }
    };
    let link = json!({ "phase": "before", "on": "link", "type": MAIL, "end": "letterheadSeries", "id": "d2", "other": "ts1" });
    // a series of kind other without the mark is no letterhead: neither sent in nor linked
    let h = series_host("Hi");
    unmark(&h);
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead", "{e}");
    let e = check_letterhead_series(&h, &link).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead", "{e}");
    // one of kind letterhead (tpl 0.5.0-alpha.3) is, without the mark
    let h = series_host("Hi");
    unmark(&h);
    kind(&h, "letterhead");
    assert!(check_letterhead_series(&h, &link).is_ok());
    send(&h, &json!({ "id": "d1" })).unwrap();
    // a series whose kind was changed to another is none any more, marked or not
    let h = series_host("Hi");
    kind(&h, "invoice");
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead", "{e}");
    // a sender who sees the series but not the mark (tpl:user only) sends in it
    let mut h = series_host("Hi");
    h.hidden_parts.push(LETTERHEAD_SERIES);
    send(&h, &json!({ "id": "d1" })).unwrap();
    let parsed = crate::parse::parse(stored(&h, "d1").as_bytes(), None).unwrap();
    assert!(parsed.mail.txt.unwrap().contains("Club"));
}

#[test]
fn an_edition_the_sender_cannot_read_is_no_reason_to_take_another() {
    let mut h = series_host("Hi");
    set_refs(&h, "d1", "letterheadEdition", json!(["te1"]));
    h.hidden.push("te1".into());
    let e = send(&h, &json!({ "id": "d1" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_letterhead", "{e}");
    assert!(
        e.contains("read@tpl:Template") && e.contains("built in"),
        "{e}"
    );
    assert!(sys_ops(&h).is_empty(), "nothing relinked");
}

#[test]
fn the_mark_of_a_letterhead_is_not_taken_off_and_deletes_no_series_alone() {
    let mut h = series_host("Hi");
    let detach = json!({ "phase": "before", "on": "delete", "type": LETTERHEAD_SERIES, "id": "ts1",
        "op": { "op": "detach", "id": "ts1", "type": LETTERHEAD_SERIES } });
    let e = check_letterhead_series(&h, &detach).unwrap_err();
    assert_eq!(err_id(&e), "mail.module_only", "{e}");
    let delete = json!({ "phase": "before", "on": "delete", "type": LETTERHEAD_SERIES, "id": "ts1",
        "op": { "op": "delete", "id": "ts1" } });
    let e = check_letterhead_series(&h, &delete).unwrap_err();
    assert_eq!(err_id(&e), "rights.denied", "{e}");
    h.grants
        .push(("ts1".into(), "delete@tpl:Template".into(), true));
    assert!(check_letterhead_series(&h, &delete).is_ok());
    h.system = true;
    assert!(check_letterhead_series(&h, &detach).is_ok());
}

#[test]
fn prepare_stock_leaves_drafts_whose_series_can_frame_no_new_draft() {
    let h = letterhead_stock_host();
    let mail = |id: &str, lh: &str| {
        json!({ "id": id, "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft" } } ],
            "references": { "mailbox": ["mbA"], "letterhead": [lh] } })
    };
    for (lh, series) in [("lh1", "ts1"), ("lh2", "ts0"), ("lh3", "ts7")] {
        h.views
            .borrow_mut()
            .iter_mut()
            .find(|(i, _)| i == lh)
            .unwrap()
            .1["parts"][0]["attributes"]["convertedTo"] = json!(series);
    }
    // ts0 retired, ts7 gone
    put_view(
        &h,
        "ts0",
        json!({ "id": "ts0", "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "Done", "kind": "other" } }, { "type": LETTERHEAD_SERIES, "attributes": {} }, { "type": TPL_RETIRED, "attributes": {} } ], "references": { "current": ["x"] } }),
    );
    add_view(&h, "m1", mail("m1", "lh2"));
    add_view(&h, "m2", mail("m2", "lh1"));
    add_view(&h, "m3", mail("m3", "lh3"));
    h.found.borrow_mut().insert(
        0,
        (
            "@onOldLetterhead".into(),
            json!({ "items": [ { "id": "m1" }, { "id": "m2" }, { "id": "m3" } ], "next": null }),
        ),
    );
    let out = prepare_stock(&h, &json!({ "after": "letterheadDrafts:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["failed"]),
        (&json!(1), &json!(2)),
        "{out}"
    );
    assert_eq!(out["firstFailure"]["mail"], "m1");
    assert_eq!(out["firstFailure"]["reason"], "the letterhead is retired");
    assert_eq!(
        last_sys(&h),
        json!([
            { "op": "unlink", "id": "m2", "end": "letterhead", "reference": LINK_LETTERHEAD },
            { "op": "link", "reference": LINK_LETTERHEAD_SERIES, "from": "m2", "to": "ts1" },
        ])
    );
}

#[test]
fn prepare_stock_publishes_one_letterhead_per_call() {
    // two letterheads to bring over: the first is published and the call ends; the second comes
    // in the next call (a second publication in one call meets order.retry and aborts it)
    let h = letterhead_stock_host();
    add_view(
        &h,
        "lh0",
        json!({ "id": "lh0", "parts": [ { "type": LETTERHEAD, "attributes": { "name": "Zero", "html": "<p>{{ content }}</p>" } } ], "references": {} }),
    );
    stock_order(&h, &["lh0", "lh1"]);
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["next"]),
        (&json!(1), &json!("letterheads:lh0")),
        "{out}"
    );
    assert_eq!(h.calls.borrow().len(), 1, "one publication");
    // the next call (a new order) goes on after lh0
    h.published.set(false);
    h.found.borrow_mut().push((
        "@stockLetterhead after=lh0".into(),
        json!([ { "id": "lh1" } ]),
    ));
    h.found
        .borrow_mut()
        .sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
    let out = prepare_stock(&h, &json!({ "after": "letterheads:lh0" })).unwrap();
    assert_eq!(out["done"], 1, "{out}");
    assert_eq!(h.calls.borrow().len(), 2);
}

#[test]
fn prepare_stock_publishes_a_series_whose_publication_was_lost() {
    // an earlier call made the series and was aborted at its publication: its only, draft edition
    // is published now, as the one publication of the call
    let h = letterhead_stock_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lh1")
        .unwrap()
        .1["parts"][0]["attributes"]["convertedTo"] = json!("ts9");
    add_view(
        &h,
        "ts9",
        json!({ "id": "ts9", "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "Club", "kind": "other" } }, { "type": LETTERHEAD_SERIES, "attributes": {} } ], "references": { "editions": ["te9"] } }),
    );
    add_view(
        &h,
        "te9",
        json!({ "id": "te9", "parts": [ { "type": TPL_EDITION, "attributes": { "engine": "typst", "output": "pdf" } } ], "references": { "template": ["ts9"] } }),
    );
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(
        (&out["done"], &out["failed"], &out["next"]),
        (&json!(1), &json!(0), &json!("letterheads:lh1")),
        "{out}"
    );
    assert_eq!(
        h.calls.borrow().clone(),
        vec![(
            "tpl:publish".to_string(),
            json!({ "template": "ts9", "draft": "te9" })
        )]
    );
    assert!(
        h.system_orders.borrow().is_empty(),
        "nothing written but the publication"
    );
    // a series that has other editions, or a frozen one, is no lost publication: failed
    let h = letterhead_stock_host();
    h.views
        .borrow_mut()
        .iter_mut()
        .find(|(i, _)| i == "lh1")
        .unwrap()
        .1["parts"][0]["attributes"]["convertedTo"] = json!("ts9");
    add_view(
        &h,
        "ts9",
        json!({ "id": "ts9", "parts": [ { "type": TPL_TEMPLATE, "attributes": { "name": "Club", "kind": "other" } }, { "type": LETTERHEAD_SERIES, "attributes": {} } ], "references": { "editions": ["te9", "te8"] } }),
    );
    let out = prepare_stock(&h, &json!({ "after": "letterheads:" })).unwrap();
    assert_eq!(out["failed"], 2, "{out}");
    assert!(h.calls.borrow().is_empty());
}

// References and deleting (kernel 0.13.0-beta.1): a delete keeps the links, and a live reference
// from outside refuses the order at its end (`object.referenced`; the fake's `end_of_order`).

fn deleted_hook(type_: &str, id: &str) -> Value {
    json!({ "phase": "after", "on": "delete", "type": type_, "id": id, "op": { "op": "delete", "id": id } })
}

#[test]
fn deleting_a_mail_releases_the_modules_own_references_and_keeps_those_of_others() {
    let mut h = Fake::new();
    // a person's order deletes the draft m1 with its attachment a1
    h.parts_of.push(("a1".into(), "m1".into()));
    h.orders
        .borrow_mut()
        .push(json!([{ "op": "delete", "id": "m1" }]));
    h.point("src1", SOURCE, "mail", "m1");
    h.point("m2", MAIL, "replaces", "m1");
    h.point("p9", ATTACHMENT, "fromTnef", "a1");
    h.point("task1", "tasks:Task", "concerns", "m1");
    h.point("m3", MAIL, "mailbox", "mb1");
    // without the hook the kernel names the module's own references as well
    let before = h.end_of_order().unwrap_err();
    assert!(before.contains(SOURCE), "{before}");
    let out = release_references(&h, &deleted_hook(MAIL, "m1")).unwrap();
    assert_eq!(out["released"], 3, "{out}");
    let ops = sys_ops(&h);
    assert!(
        ops.contains(&json!({ "op": "delete", "id": "src1" })),
        "{ops:?}"
    );
    assert!(ops.contains(&json!({ "op": "unlink", "id": "m2", "end": "replaces", "reference": "mail:Mail.replaces", "target": "m1" })), "{ops:?}");
    assert!(ops.contains(&json!({ "op": "unlink", "id": "p9", "end": "fromTnef", "reference": "mail:MailAttachment.fromTnef", "target": "a1" })), "{ops:?}");
    // the task of another module still refuses the order: its module or the deleter releases it
    let e = h.end_of_order().unwrap_err();
    assert_eq!(err_id(&e), "object.referenced");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(
        v["params"]["blockers"],
        json!([{ "object": "task1", "type": "tasks:Task", "field": "concerns", "target": "m1" }])
    );
    // asked again, nothing of the module is left: it writes nothing more
    let n = h.system_orders.borrow().len();
    assert_eq!(
        release_references(&h, &deleted_hook(MAIL, "m1")).unwrap()["released"],
        0
    );
    assert_eq!(h.system_orders.borrow().len(), n);
}

#[test]
fn detaching_a_type_or_another_event_releases_nothing() {
    let h = Fake::new();
    h.point("src1", SOURCE, "mail", "m1");
    for p in [
        json!({ "phase": "after", "on": "delete", "type": LETTERHEAD_SERIES, "id": "m1", "op": { "op": "detach", "id": "m1", "type": LETTERHEAD_SERIES } }),
        json!({ "phase": "before", "on": "delete", "type": MAIL, "id": "m1", "op": { "op": "delete", "id": "m1" } }),
        json!({ "phase": "after", "on": "update", "type": MAIL, "id": "m1", "op": { "op": "update", "id": "m1" } }),
    ] {
        assert_eq!(release_references(&h, &p).unwrap()["released"], 0, "{p}");
    }
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn a_mailbox_with_live_mails_and_a_letterhead_series_in_use_stay_protected() {
    let h = Fake::new();
    h.orders.borrow_mut().push(
        json!([{ "op": "delete", "id": "mb1" }, { "op": "delete", "id": "ser1" }, { "op": "delete", "id": "lh1" }]),
    );
    h.point("m1", MAIL, "mailbox", "mb1");
    h.point("m2", MAIL, "letterheadSeries", "ser1");
    // a letterhead of earlier versions lets go of the mails framed in it
    h.point("m3", MAIL, "letterhead", "lh1");
    assert_eq!(
        release_references(&h, &deleted_hook(LETTERHEAD, "lh1")).unwrap()["released"],
        1
    );
    for (t, id) in [(MAILBOX, "mb1"), (LETTERHEAD_SERIES, "ser1")] {
        assert_eq!(
            release_references(&h, &deleted_hook(t, id)).unwrap()["released"],
            0
        );
    }
    let e = h.end_of_order().unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["params"]["total"], 2, "{v}");
}

#[test]
fn the_hook_is_declared_for_the_types_whose_deletes_it_releases() {
    let m = include_str!("../../../i3cm/module.ts");
    for t in [MAIL, ATTACHMENT, CAMPAIGN, LETTERHEAD] {
        let hook = format!(
            "{{ type: \"{t}\", on: \"delete\", phase: \"after\", op: \"releaseReferences\" }}"
        );
        assert!(m.contains(&hook), "{hook}");
    }
    assert!(
        m.contains("{ name: \"releaseReferences\", impersonates: [\"system\"], hookOnly: true }")
    );
    // the carrier deletes what it releases
    for t in [SOURCE, RECHECK, ARCHIVE] {
        assert!(
            keeper_holds("delete", t, "mail") && keeper_holds("delete", t, "mail-private"),
            "{t}"
        );
    }
    for (t, f, _) in crate::release::RELEASED
        .iter()
        .chain(crate::release::RELEASED_PARTS.iter())
    {
        assert!(
            t.starts_with("mail:"),
            "{t}.{f}: only the module's own references"
        );
    }
}

#[test]
fn delete_campaign_lets_the_mails_still_pointing_to_it_go_of_it() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    let h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, true);
    // no open mail; a cancelled one and a withdrawn one still point to the campaign
    let open = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false and (sendStatus.empty() or sendStatus != 'cancelled') and not(outcome = 'withdrawn')";
    let holding = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false";
    h.found.borrow_mut().push((open.into(), json!([])));
    h.found.borrow_mut().push((
        holding.into(),
        json!([{ "id": "x1" }, { "id": "x2" }, { "id": "x3" }]),
    ));
    for (id, refs) in [
        ("x1", json!({ "campaignRef": ["camp1"] })),
        ("x2", json!({ "campaignRef": ["camp1"] })),
        ("x3", json!({})),
    ] {
        add_view(
            &h,
            id,
            json!({ "id": id, "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "cancelled", "campaign": "c1", "inWindow": false } } ], "references": refs }),
        );
        if refs.get("campaignRef").is_some() {
            h.point(id, MAIL, "campaignRef", "camp1");
        }
    }
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["deleted"], true, "{out}");
    assert_eq!(out["unlinked"], 2, "{out}");
    let last = h.system_orders.borrow().last().unwrap().clone();
    // the mails let go first, then the campaign is deleted
    assert_eq!(
        last["ops"][0],
        json!({ "op": "unlink", "id": "x1", "end": "campaignRef", "reference": LINK_CAMPAIGN, "target": "camp1" })
    );
    assert_eq!(last["ops"][2], json!({ "op": "delete", "id": "camp1" }));
    h.end_of_order().unwrap();
    // the other way round the delete's hook releases them first, and the unlinks after it find
    // no reference left: the order fails
    let o = rendering_host();
    o.point("x1", MAIL, "campaignRef", "camp1");
    let e = o
        .order_as_system(&json!([
            { "op": "delete", "id": "camp1" },
            { "op": "unlink", "id": "x1", "end": "campaignRef", "reference": LINK_CAMPAIGN, "target": "camp1" },
        ]))
        .unwrap_err();
    assert_eq!(err_id(&e), "reference.not_found", "{e}");
    // more mails than one call looks at: `delete_campaign_pages_on_through_the_mails_until_none_points_to_it`
}

#[test]
fn freeze_stock_keeps_a_deposit_another_module_points_at() {
    let h = stock_host();
    h.point("task1", "tasks:Task", "concerns", "d1");
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["frozen"], 4, "{out}");
    assert_eq!(
        out["deposits"],
        json!({ "deleted": 0, "failed": 1, "referenced": 1 })
    );
    assert!(!sys_ops(&h).contains(&json!({ "op": "delete", "id": "d1" })));
    h.end_of_order().unwrap();
}

#[test]
fn the_upgrade_leaves_an_archive_task_another_module_points_at() {
    let mut h = Fake::new();
    h.system = true;
    for (m, k) in [("fm1", "k1"), ("fm2", "k2")] {
        add_view(
            &h,
            m,
            json!({ "id": m, "room": "r1", "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ], "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" } }),
        );
        add_view(
            &h,
            k,
            json!({ "id": k, "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ], "references": { "source": [m] } }),
        );
    }
    h.found.borrow_mut().push((
        "status.exists()".into(),
        json!([{ "id": "k1" }, { "id": "k2" }]),
    ));
    h.point("task1", "tasks:Task", "concerns", "k1");
    let out = crate::inbox::upgrade_inbox(&h, true, None, &crate::work::Budget::start(&h)).unwrap();
    assert_eq!(out["archiveTasks"], 1, "{out}");
    assert_eq!(out["referenced"], 1, "{out}");
    let ops = sys_ops(&h);
    assert!(
        !ops.contains(&json!({ "op": "delete", "id": "k1" })),
        "{ops:?}"
    );
    assert!(
        ops.contains(&json!({ "op": "delete", "id": "k2" })),
        "{ops:?}"
    );
    h.end_of_order().unwrap();
}

#[test]
fn blocked_tells_which_objects_are_in_the_way() {
    let mut h = Fake::new();
    let ids: Vec<String> = ["d1", "d2", "d3"].map(String::from).to_vec();
    assert!(crate::release::blocked(&h, &ids).unwrap().is_empty());
    assert!(crate::release::blocked(&h, &[]).unwrap().is_empty());
    h.point("t1", "tasks:Task", "concerns", "d2");
    h.point("t2", "tasks:Task", "concerns", "d2");
    // references among the objects asked about do not count
    h.point("d1", "x:Y", "other", "d3");
    let want = json!({ "id": "d2", "by": [ { "type": "tasks:Task", "field": "concerns" } ] });
    assert_eq!(
        crate::release::blocked(&h, &ids).unwrap(),
        vec![want.clone()]
    );
    // a refused trial delete: each is asked alone, the refused one with its reason
    h.blockers_refuse
        .push(("d3".into(), "object.frozen".into()));
    let got = crate::release::blocked(&h, &ids).unwrap();
    assert_eq!(got[0], want);
    assert_eq!(
        (got.len(), got[1]["id"].clone(), got[1]["reason"].clone()),
        (2, json!("d3"), json!("object.frozen"))
    );
    assert_eq!(err_id(got[1]["error"].as_str().unwrap()), "object.frozen");
    // no reference: the refused one counts as a failure, not as referenced
    let (referenced, failed) = crate::release::split(&got);
    assert_eq!(referenced, vec!["d2".to_string()]);
    assert_eq!(failed.map(|(i, _)| i), Some("d3".to_string()));
}

#[test]
fn delete_campaign_probe_counts_the_mails_to_unlink_and_skips_deleted_ones() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1", "probe": true });
    let open = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false and (sendStatus.empty() or sendStatus != 'cancelled') and not(outcome = 'withdrawn')";
    let holding = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false";
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found(&h, false, true);
    h.found.borrow_mut().push((open.into(), json!([])));
    h.found
        .borrow_mut()
        .push((holding.into(), json!([{ "id": "x1" }, { "id": "x2" }])));
    for id in ["x1", "x2"] {
        add_view(
            &h,
            id,
            json!({ "id": id, "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "cancelled", "campaign": "c1", "inWindow": false } } ], "references": { "campaignRef": ["camp1"] } }),
        );
        h.point(id, MAIL, "campaignRef", "camp1");
    }
    // x2 the caller deleted earlier in the same order: the carrier no longer reads it
    h.orders
        .borrow_mut()
        .push(json!([{ "op": "delete", "id": "x2" }]));
    h.system_hidden.push("x2".into());
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["unlinkable"], 1, "{out}");
    assert_eq!(out["unlinkMore"], false, "{out}");
    assert_eq!(out["deletable"], true, "{out}");
    assert!(
        h.system_orders.borrow().is_empty(),
        "a probe writes nothing"
    );
    // the call unlinks x1 only and deletes the campaign; nothing is in the way at the end
    let out = delete_campaign(&h, &json!({ "mailbox": "mb1", "campaign": "c1" })).unwrap();
    assert_eq!(out["deleted"], true, "{out}");
    assert_eq!(out["unlinked"], 1, "{out}");
    h.end_of_order().unwrap();
    // more than a call looks at: `delete_campaign_pages_on_through_the_mails_until_none_points_to_it`
}

/// Holding mails `x000`… of the campaign `camp1`, `with` of them (from `from` on) still pointing
/// to it, answered in pages of 50 by the cursor (`<where> after=<last id>`).
fn holding_pages(h: &mut Fake, n: usize, from: usize) {
    let holding = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false";
    let open = "campaign = 'c1' and queueMailbox = 'mb1' and _frozen = false and (sendStatus.empty() or sendStatus != 'cancelled') and not(outcome = 'withdrawn')";
    let ids: Vec<String> = (0..n).map(|i| format!("x{i:03}")).collect();
    let mut pages = vec![];
    for (k, chunk) in ids.chunks(50).enumerate() {
        let next = (k * 50 + 50 < n).then(|| chunk.last().unwrap().clone());
        let key = if k == 0 {
            holding.to_string()
        } else {
            format!("{holding} after={}", ids[k * 50 - 1])
        };
        let items: Vec<Value> = chunk.iter().map(|i| json!({ "id": i })).collect();
        pages.push((key, json!({ "items": items, "next": next })));
    }
    // the open mails first, then the later pages before the first (a key is found as part of
    // the query's text)
    let mut f = h.found.borrow_mut();
    f.push((open.into(), json!([])));
    for p in pages.iter().skip(1) {
        f.push(p.clone());
    }
    f.push(pages[0].clone());
    drop(f);
    for (i, id) in ids.iter().enumerate() {
        let refs = if i >= from {
            json!({ "campaignRef": ["camp1"] })
        } else {
            json!({})
        };
        add_view(
            h,
            id,
            json!({ "id": id, "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "cancelled", "campaign": "c1", "inWindow": false } } ], "references": refs }),
        );
        if i >= from {
            h.point(id, MAIL, "campaignRef", "camp1");
        }
    }
}

/// The campaign `camp1` of `campaign_found`, with where `deleteCampaign` goes on.
fn campaign_found_after(h: &Fake, after: Option<&str>) {
    h.found.borrow_mut().retain(|(k, _)| k != "slot = 'c1|mb1'");
    h.found.borrow_mut().push((
        "slot = 'c1|mb1'".into(),
        json!([ { "id": "camp1", "_version": 7, "attributes": { "mailing": "c1", "queueMailbox": "mb1", "slot": "c1|mb1", "paused": false, "cancelled": true, "unlinkAfter": after } } ]),
    ));
}

/// The cursor the last order of the carrier kept at the campaign.
fn kept_cursor(h: &Fake) -> Value {
    let last = h.system_orders.borrow().last().unwrap().clone();
    let ops = last["ops"].as_array().unwrap().clone();
    let up = ops
        .iter()
        .find(|o| o["op"] == "update" && o["id"] == "camp1")
        .expect("the cursor is kept at the campaign");
    assert_eq!(last["expectVersions"]["camp1"], 7, "{last}");
    up["types"][CAMPAIGN]["unlinkAfter"].clone()
}

#[test]
fn delete_campaign_pages_on_through_the_mails_until_none_points_to_it() {
    let params = json!({ "mailbox": "mb1", "campaign": "c1" });
    let probe = json!({ "mailbox": "mb1", "campaign": "c1", "probe": true });
    // 120 mails still pointing: 50, 50, then the last 20 with the delete
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found_after(&h, None);
    holding_pages(&mut h, 120, 0);
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(
        (
            out["deleted"].clone(),
            out["unlinked"].clone(),
            out["more"].clone()
        ),
        (json!(false), json!(50), json!(true)),
        "{out}"
    );
    // the cursor is no mail id the caller gets: it stays at the campaign
    assert!(out.get("next").is_none(), "{out}");
    assert_eq!(kept_cursor(&h), "x049");
    campaign_found_after(&h, Some("x049"));
    let p = delete_campaign(&h, &probe).unwrap();
    assert_eq!(p["unlinkMore"], true, "{p}");
    assert_eq!(p["deletable"], false, "{p}");
    assert!(p.get("unlinkNext").is_none(), "{p}");
    delete_campaign(&h, &params).unwrap();
    assert_eq!(kept_cursor(&h), "x099");
    campaign_found_after(&h, Some("x099"));
    // the probe counts from where the last call stopped
    let p = delete_campaign(&h, &probe).unwrap();
    assert_eq!(p["deletable"], true, "{p}");
    assert_eq!(p["unlinkable"], 20, "{p}");
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["deleted"], true, "{out}");
    assert_eq!(out["unlinked"], 20, "{out}");
    h.end_of_order().unwrap();
    // mails that let go already do not stall the walk: 70 of them, then 50 still pointing, all in
    // one call
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found_after(&h, None);
    holding_pages(&mut h, 120, 70);
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["deleted"], true, "{out}");
    assert_eq!(out["unlinked"], 50, "{out}");
    h.end_of_order().unwrap();
    // ten pages without a mail to unlink: only the cursor moves on
    let mut h = rendering_host();
    mailing_of(&h, "approved", "acct-person");
    campaign_found_after(&h, None);
    holding_pages(&mut h, 600, 600);
    let out = delete_campaign(&h, &params).unwrap();
    assert_eq!(out["more"], true, "{out}");
    assert_eq!(out["unlinked"], 0, "{out}");
    assert_eq!(kept_cursor(&h), "x499", "ten pages a call");
    let last = h.system_orders.borrow().last().unwrap().clone();
    assert_eq!(last["ops"].as_array().unwrap().len(), 1, "{last}");
}

#[test]
fn freeze_stock_passes_over_a_mail_whose_deposit_the_kernel_cannot_answer_for() {
    // a lock another holds: no reference, the mail is passed over and not frozen
    let mut h = stock_host();
    h.blockers_refuse.push(("d1".into(), "lock.held".into()));
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["frozen"], 3, "{out}");
    assert_eq!(out["skippedFor"]["cannotFreeze"], 1, "{out}");
    assert_eq!(out["deposits"]["referenced"], 0, "{out}");
    assert!(
        out["firstFailure"].to_string().contains("lock.held"),
        "{out}"
    );
    assert!(!sys_ops(&h).contains(&json!({ "op": "delete", "id": "d1" })));
    // a dry run asks as well, and answers as the run
    let mut h = stock_host();
    h.blockers_refuse.push(("d1".into(), "lock.held".into()));
    let dry = freeze_stock(&h, &json!({ "dryRun": true })).unwrap();
    assert_eq!(
        (
            dry["frozen"].clone(),
            dry["skippedFor"]["cannotFreeze"].clone()
        ),
        (json!(3), json!(1)),
        "{dry}"
    );
    let h = stock_host();
    h.point("task1", "tasks:Task", "concerns", "d1");
    let dry = freeze_stock(&h, &json!({ "dryRun": true })).unwrap();
    assert_eq!(dry["deposits"]["referenced"], 1, "{dry}");
    assert!(h.system_orders.borrow().is_empty());
}

#[test]
fn the_upgrade_counts_an_archive_task_the_kernel_cannot_answer_for_as_failed() {
    let mut h = Fake::new();
    h.system = true;
    add_view(
        &h,
        "fm1",
        json!({ "id": "fm1", "room": "r1", "frozen": true, "parts": [ { "type": MAIL, "attributes": {} } ], "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" } }),
    );
    add_view(
        &h,
        "k1",
        json!({ "id": "k1", "room": "r1", "parts": [ { "type": ARCHIVE_TASK, "attributes": { "status": "open" } } ], "references": { "source": ["fm1"] } }),
    );
    h.found
        .borrow_mut()
        .push(("status.exists()".into(), json!([{ "id": "k1" }])));
    h.blockers_refuse
        .push(("k1".into(), "blockers.unavailable".into()));
    let out = crate::inbox::upgrade_inbox(&h, true, None, &crate::work::Budget::start(&h)).unwrap();
    assert_eq!(out["referenced"], 0, "{out}");
    assert_eq!(out["failed"], 1, "{out}");
    assert!(!sys_ops(&h).contains(&json!({ "op": "delete", "id": "k1" })));
}

#[test]
fn release_references_lets_an_object_still_alive_be() {
    // the hook named an object the carrier still reads alive: nothing was deleted
    let h = Fake::new();
    add_view(
        &h,
        "m1",
        json!({ "id": "m1", "room": "r1", "parts": [ { "type": MAIL, "attributes": {} } ] }),
    );
    h.point("m2", MAIL, "replaces", "m1");
    assert_eq!(
        release_references(&h, &deleted_hook(MAIL, "m1")).unwrap()["released"],
        0
    );
    assert!(h.system_orders.borrow().is_empty());
}

/// The `create` hook of a clone of `src` (`clonedFrom`), with the values it takes over.
fn clone_hook(src: &str, t: &str, values: Value) -> Value {
    json!({ "on": "create", "phase": "before", "id": "clone1", "clonedFrom": src,
        "op": { "op": "create", "room": "r1", "types": { t: values } } })
}

#[test]
fn a_clone_is_made_only_of_an_ordinary_draft() {
    let h = Fake::new();
    let mail = |id: &str, attrs: Value, extra: Value| {
        let mut v =
            json!({ "id": id, "room": "r1", "parts": [ { "type": MAIL, "attributes": attrs } ] });
        if let Some(o) = extra.as_object() {
            for (k, x) in o {
                if k == "parts" {
                    for p in x.as_array().unwrap() {
                        v["parts"].as_array_mut().unwrap().push(p.clone());
                    }
                } else {
                    v[k] = x.clone();
                }
            }
        }
        add_view(&h, id, v);
    };
    mail(
        "d1",
        json!({ "sendStatus": "draft", "subject": "hi" }),
        json!({}),
    );
    mail("d2", json!({ "subject": "no state" }), json!({}));
    mail(
        "f1",
        json!({ "sendStatus": "draft" }),
        json!({ "frozen": true }),
    );
    mail(
        "i1",
        json!({}),
        json!({ "parts": [ { "type": crate::inbox::IMPORTED, "attributes": {} } ] }),
    );
    mail("s1", json!({ "sendStatus": "sent" }), json!({}));
    mail("s2", json!({ "sendStatus": "failed" }), json!({}));
    mail(
        "s3",
        json!({ "sendStatus": "draft" }),
        json!({ "parts": [ { "type": "mail:SendLog", "attributes": {} } ] }),
    );
    mail("q1", json!({ "sendStatus": "queued" }), json!({}));
    // sending withdrawn: the draft has a send log (and was built), so it is refused all the same
    mail(
        "w1",
        json!({ "sendStatus": "draft" }),
        json!({ "parts": [ { "type": "mail:SendLog", "attributes": { "outcome": "withdrawn", "entries": [ { "attempt": 1, "at": "2026-01-01T00:00:00Z", "result": "retry" } ] } } ] }),
    );
    mail(
        "w2",
        json!({ "sendStatus": "draft" }),
        json!({ "parts": [ { "type": "mail:SendLog", "attributes": { "outcome": "withdrawn", "entries": [ { "attempt": 1, "at": "2026-01-01T00:00:00Z", "result": "unclear" } ] } } ] }),
    );
    mail(
        "w3",
        json!({ "sendStatus": "draft" }),
        json!({ "parts": [ { "type": "mail:SendLog", "attributes": { "outcome": "failed" } } ] }),
    );
    mail(
        "c1",
        json!({ "sendStatus": "draft" }),
        json!({ "references": { "campaignRef": ["camp1"] } }),
    );
    mail(
        "c2",
        json!({ "sendStatus": "draft", "campaign": "mailing1" }),
        json!({}),
    );
    mail(
        "o1",
        json!({ "sendStatus": "draft", "prerendered": true }),
        json!({}),
    );
    mail(
        "o2",
        json!({ "sendStatus": "draft" }),
        json!({ "content": { "sha256": "ab".repeat(32), "mediaType": "message/rfc822" } }),
    );
    mail(
        "e1",
        json!({ "sendStatus": "draft" }),
        json!({ "references": { "letterheadEdition": ["ed1"] } }),
    );
    // a nested mail of a sent one follows its top mail
    mail(
        "n1",
        json!({}),
        json!({ "references": { "carrier": ["s1"] } }),
    );
    for ok in ["d1", "d2"] {
        assert!(
            check_mail(&h, &clone_hook(ok, MAIL, json!({ "subject": "hi" }))).is_ok(),
            "{ok}"
        );
    }
    for (src, why) in [
        ("f1", "frozen"),
        ("i1", "received"),
        ("s1", "sent"),
        ("s2", "sent"),
        ("s3", "sent"),
        ("w1", "sent"),
        ("w2", "sent"),
        ("w3", "sent"),
        ("q1", "sent"),
        ("c1", "campaign"),
        ("c2", "campaign"),
        ("o1", "original"),
        ("o2", "original"),
        ("e1", "built"),
        ("n1", "sent"),
    ] {
        let e = check_mail(&h, &clone_hook(src, MAIL, json!({}))).unwrap_err();
        let v: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(v["error_id"], "mail.not_clonable", "{src}: {e}");
        assert_eq!(v["status"], 409);
        assert_eq!(v["params"]["reason"], why, "{src}: {e}");
        assert_eq!(v["params"]["id"], src);
    }
    // also for the module's carrier: the module never clones
    let mut s = Fake::new();
    s.system = true;
    add_view(
        &s,
        "s1",
        json!({ "id": "s1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "sent" } } ] }),
    );
    assert_eq!(
        err_id(&check_mail(&s, &clone_hook("s1", MAIL, json!({}))).unwrap_err()),
        "mail.not_clonable"
    );
    // a create without `clonedFrom` is no clone
    assert!(
        check_mail(
            &h,
            &json!({ "on": "create", "phase": "before", "id": "new", "op": { "op": "create", "types": { MAIL: { "subject": "x" } } } })
        )
        .is_ok()
    );
}

#[test]
fn an_attachment_is_cloned_only_with_an_ordinary_draft() {
    let h = Fake::new();
    for (m, st) in [("d1", "draft"), ("s1", "sent")] {
        add_view(
            &h,
            m,
            json!({ "id": m, "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": st } } ] }),
        );
    }
    for (a, m) in [("a1", "d1"), ("a2", "s1")] {
        add_view(
            &h,
            a,
            json!({ "id": a, "room": "r1", "parts": [ { "type": ATTACHMENT, "attributes": {} } ], "references": { "mail": [m] } }),
        );
    }
    assert!(check_attachment(&h, &clone_hook("a1", ATTACHMENT, json!({}))).is_ok());
    let e = check_attachment(&h, &clone_hook("a2", ATTACHMENT, json!({}))).unwrap_err();
    assert_eq!(err_id(&e), "mail.not_clonable", "{e}");
    // any other create of an attachment passes the hook
    assert!(
        check_attachment(
            &h,
            &json!({ "on": "create", "phase": "before", "id": "new", "op": { "op": "create", "types": { ATTACHMENT: {} } } })
        )
        .is_ok()
    );
    let m = include_str!("../../../i3cm/module.ts");
    assert!(m.contains(
        "{ type: \"mail:MailAttachment\", on: \"create\", phase: \"before\", op: \"checkAttachment\" }"
    ));
    assert!(
        m.contains("{ type: \"mail:Mail\", on: \"create\", phase: \"before\", op: \"checkMail\" }")
    );
}

#[test]
fn a_clone_takes_what_only_the_module_writes_over_as_it_is() {
    let h = Fake::new();
    add_view(
        &h,
        "d1",
        json!({ "id": "d1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "prerendered": false, "inWindow": false, "subject": "hi" } } ] }),
    );
    // taken over unchanged: a clone; the attributes the clone leaves out (`@noClone`) are absent
    assert!(
        check_mail(
            &h,
            &clone_hook(
                "d1",
                MAIL,
                json!({ "sendStatus": "draft", "subject": "other" })
            )
        )
        .is_ok()
    );
    assert!(check_mail(&h, &clone_hook("d1", MAIL, json!({ "subject": "hi" }))).is_ok());
    // a value given for one the clone leaves out is compared with none, not with the source's
    for k in ["prerendered", "inWindow"] {
        let e = check_mail(
            &h,
            &clone_hook("d1", MAIL, json!({ "subject": "hi", k: false })),
        )
        .unwrap_err();
        let ev: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(
            (ev["error_id"].clone(), ev["params"]["attribute"].clone()),
            (json!("mail.module_only"), json!(k)),
            "{e}"
        );
    }
    // one the clone takes over (`archive`) is compared with the source's
    let a = Fake::new();
    add_view(
        &a,
        "d1",
        json!({ "id": "d1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "archive": false } } ] }),
    );
    assert!(check_mail(&a, &clone_hook("d1", MAIL, json!({ "archive": false }))).is_ok());
    assert!(check_mail(&a, &clone_hook("d1", MAIL, json!({ "archive": true }))).is_err());
    // every attribute the clone leaves out is marked so in the types
    let types = include_str!("../../../i3cm/types/mail.ts");
    for k in crate::guard::NOT_CLONED {
        assert!(types.contains(&format!("@noClone {k}?:")), "{k}");
        assert!(crate::guard::MODULE_ONLY.contains(&k), "{k}");
    }
    for k in crate::guard::MODULE_ONLY {
        if !crate::guard::NOT_CLONED.contains(&k) {
            assert!(!types.contains(&format!("@noClone {k}?:")), "{k}");
        }
    }
    // values the clone operation gives instead are the module's
    for (k, v) in [
        ("sendStatus", json!("queued")),
        ("campaign", json!("mailing1")),
        ("prerendered", json!(true)),
        ("queueMailbox", json!("mb1")),
        ("inWindow", json!(true)),
    ] {
        let mut t = json!({ "subject": "hi" });
        t[k] = v;
        let e = check_mail(&h, &clone_hook("d1", MAIL, t)).unwrap_err();
        let ev: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(ev["error_id"], "mail.module_only", "{k}: {e}");
        assert_eq!(ev["params"]["attribute"], k, "{e}");
    }
    // the carrier writes them as at any create
    let mut s = Fake::new();
    s.system = true;
    add_view(
        &s,
        "d1",
        json!({ "id": "d1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft" } } ] }),
    );
    assert!(check_mail(&s, &clone_hook("d1", MAIL, json!({ "inWindow": true }))).is_ok());
}

#[test]
fn a_clone_of_a_draft_with_a_deposit_or_of_an_unreadable_source_is_refused() {
    let h = Fake::new();
    add_view(
        &h,
        "d1",
        json!({ "id": "d1", "room": "r1", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft" } } ], "references": { "deposit": ["dep1"] } }),
    );
    let e = check_mail(&h, &clone_hook("d1", MAIL, json!({}))).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(
        (v["error_id"].clone(), v["params"]["reason"].clone()),
        (json!("mail.not_clonable"), json!("deposit")),
        "{e}"
    );
    // a source the kernel does not know is the kernel's to refuse
    let mut h = Fake::new();
    h.system_hidden.push("gone".into());
    assert!(check_mail(&h, &clone_hook("gone", MAIL, json!({}))).is_ok());
    // a read that fails otherwise refuses the clone
    struct Failing(Fake);
    impl Host for Failing {
        fn get_as_system(&self, _: &str) -> Result<Value, String> {
            Err(error("kernel.internal", "database unavailable", json!({})))
        }
        fn get(&self, id: &str) -> Result<Value, String> {
            self.0.get(id)
        }
        fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.0.query(t, f)
        }
        fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
            self.0.query_as_system(t, f)
        }
        fn may(&self, id: &str, art: &str) -> Result<bool, String> {
            self.0.may(id, art)
        }
        fn order(&self, o: &Value) -> Result<Value, String> {
            self.0.order(o)
        }
        fn order_as_system(&self, o: &Value) -> Result<Value, String> {
            self.0.order_as_system(o)
        }
    }
    let f = Failing(Fake::new());
    let e = check_mail(&f, &clone_hook("d1", MAIL, json!({}))).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["params"]["reason"], "unreadable", "{e}");
    // releaseReferences: a read that fails otherwise fails the hook with that error
    let e = release_references(&f, &deleted_hook(MAIL, "m1")).unwrap_err();
    assert_eq!(err_id(&e), "kernel.internal");
}

#[test]
fn release_references_fails_with_the_kernels_error_when_blockers_cannot_answer() {
    let mut h = Fake::new();
    h.orders
        .borrow_mut()
        .push(json!([{ "op": "delete", "id": "m1" }]));
    h.system_hidden.push("m1".into());
    h.point("m2", MAIL, "replaces", "m1");
    h.blockers_refuse
        .push(("m1".into(), "blockers.unavailable".into()));
    let e = release_references(&h, &deleted_hook(MAIL, "m1")).unwrap_err();
    assert_eq!(err_id(&e), "blockers.unavailable");
    assert!(h.system_orders.borrow().is_empty());
}

/// `cut_host` with the attachments `parts` stored so far.
fn cut_host_with_parts(parts: &[&str]) -> Fake {
    let mut h = cut_host(json!({ "cutGroups": 1, "cutKey": "k" }));
    for (i, v) in h.views.borrow_mut().iter_mut() {
        if i == "u1" {
            v["references"]["attachments"] = json!(parts);
        }
    }
    for p in parts {
        h.parts_of.push((p.to_string(), "u1".into()));
    }
    h
}

#[test]
fn fail_cut_restart_names_a_reference_of_another_module_instead_of_failing_at_the_end() {
    let restart = json!({ "id": "u1", "status": "restart" });
    // nothing points at the parts: they are deleted with the new round
    let h = cut_host_with_parts(&["a1", "a2"]);
    crate::cut::fail_cut(&h, &restart).unwrap();
    let ops = sys_ops(&h);
    assert!(
        ops.contains(&json!({ "op": "delete", "id": "a1" })),
        "{ops:?}"
    );
    assert!(
        ops.contains(&json!({ "op": "delete", "id": "a2" })),
        "{ops:?}"
    );
    // the module's own reference between them is released by the delete's hook: no refusal
    let h = cut_host_with_parts(&["a1", "a2"]);
    h.point("p9", ATTACHMENT, "fromTnef", "a1");
    crate::cut::fail_cut(&h, &restart).unwrap();
    // a task of another module points at a part: refused before anything is written, naming the
    // kind of reference only
    let h = cut_host_with_parts(&["a1", "a2"]);
    h.point("task1", "tasks:Task", "concerns", "a2");
    let e = crate::cut::fail_cut(&h, &restart).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["error_id"], "mail.cut_blocked", "{e}");
    assert_eq!(v["status"], 409);
    assert_eq!(
        v["params"]["blocked"],
        json!([{ "type": "tasks:Task", "field": "concerns" }])
    );
    assert_eq!(v["params"]["count"], 1);
    assert!(!e.contains("task1"), "no ids: {e}");
    assert!(
        h.system_orders.borrow().is_empty(),
        "the cut record stays as it is"
    );
    // the kernel cannot tell: its error, and nothing written
    let mut h = cut_host_with_parts(&["a1"]);
    h.blockers_refuse.push(("a1".into(), "lock.held".into()));
    let e = crate::cut::fail_cut(&h, &restart).unwrap_err();
    assert_eq!(err_id(&e), "lock.held", "{e}");
    assert!(h.system_orders.borrow().is_empty());
}

/// A delivery status notification as Postfix sends it: `bob` failed, the message returned whole.
const DSN_POSTFIX: &str = "From: MAILER-DAEMON@mx.example.com (Mail Delivery System)\r\nTo: anna@example.org\r\nSubject: Undelivered Mail Returned to Sender\r\nDate: Tue, 22 Dec 2026 10:05:00 +0100\r\nMessage-ID: <dsn-pf-1@mx.example.com>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/report; report-type=delivery-status;\r\n\tboundary=\"PF.BOUNDARY\"\r\n\r\nThis is a MIME-encapsulated message.\r\n\r\n--PF.BOUNDARY\r\nContent-Description: Notification\r\nContent-Type: text/plain; charset=us-ascii\r\n\r\nI'm sorry to have to inform you that your message could not\r\nbe delivered to one or more recipients.\r\n\r\n--PF.BOUNDARY\r\nContent-Description: Delivery report\r\nContent-Type: message/delivery-status\r\n\r\nReporting-MTA: dns; mx.example.com\r\nX-Postfix-Queue-ID: 4ABC\r\nArrival-Date: Tue, 24 Nov 2026 10:00:00 +0100 (CET)\r\n\r\nFinal-Recipient: rfc822; bob@example.com\r\nOriginal-Recipient: rfc822;bob@example.com\r\nAction: failed\r\nStatus: 5.1.1\r\nDiagnostic-Code: smtp; 550 5.1.1 <bob@example.com>: Recipient address\r\n    rejected: User unknown\r\n\r\n--PF.BOUNDARY\r\nContent-Description: Undelivered Message\r\nContent-Type: message/rfc822\r\n\r\nFrom: Anna <anna@example.org>\r\nTo: bob@example.com, eve@example.com\r\nSubject: Out\r\nMessage-ID: <orig-1@example.org>\r\n\r\nHello.\r\n\r\n--PF.BOUNDARY--\r\n";

/// As Exchange sends one: the recipient rewritten (`Final-Recipient` differs, `Original-Recipient`
/// is the envelope's, in other case), the headers only, the status part quoted-printable.
const DSN_EXCHANGE: &str = "From: postmaster@corp.example.net\r\nTo: anna@example.org\r\nSubject: Undeliverable: Out\r\nDate: Tue, 22 Dec 2026 11:00:00 +0000\r\nMessage-ID: <dsn-ex-1@corp.example.net>\r\nContent-Type: multipart/report; report-type=\"delivery-status\"; boundary=\"_000_ex_\"\r\nMIME-Version: 1.0\r\n\r\n--_000_ex_\r\nContent-Type: text/plain; charset=\"us-ascii\"\r\n\r\nDelivery has failed to these recipients or groups.\r\n\r\n--_000_ex_\r\nContent-Type: message/delivery-status\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nReporting-MTA: dns;corp.example.net\r\nReceived-From-MTA: dns;mail.example.org\r\nArrival-Date: Tue, 22 Dec 2026 10:59:00 +0000\r\n\r\nOriginal-Recipient: rfc822;Bob@Example.com\r\nFinal-Recipient: rfc822;robert.b@corp.example.net\r\nAction: failed\r\nStatus: 5.1.10\r\nDiagnostic-Code: smtp;550 5.1.10 RESOLVER.ADR.RecipientNotFound; Recipient not=\r\n found\r\n\r\n--_000_ex_\r\nContent-Type: text/rfc822-headers\r\n\r\nFrom: Anna <anna@example.org>\r\nTo: <bob@example.com>\r\nSubject: Out\r\nMessage-ID: <orig-1@example.org>\r\n\r\n--_000_ex_--\r\n";

/// Gmail-like: the status part in base64, two recipients (`eve` failed, `bob` only delayed) and
/// one the mail was not sent to.
fn dsn_gmail() -> String {
    let status = "Reporting-MTA: dns; googlemail.com\r\nArrival-Date: Tue, 22 Dec 2026 04:01:02 -0800 (PST)\r\n\r\nFinal-Recipient: rfc822; eve@example.com\r\nAction: failed\r\nStatus: 5.0.0\r\n\r\nFinal-Recipient: rfc822; bob@example.com\r\nAction: delayed\r\nStatus: 4.4.1\r\n\r\nFinal-Recipient: rfc822; mallory@example.com\r\nAction: failed\r\nStatus: 5.0.0\r\n";
    format!(
        "From: Mail Delivery Subsystem <mailer-daemon@googlemail.com>\r\nTo: anna@example.org\r\nSubject: Delivery Status Notification (Failure)\r\nDate: Tue, 22 Dec 2026 04:01:03 -0800\r\nMessage-ID: <dsn-g-1@mx.google.com>\r\nContent-Type: multipart/report; boundary=\"000g\"; report-type=delivery-status\r\n\r\n--000g\r\nContent-Type: multipart/related; boundary=\"000r\"\r\n\r\n--000r\r\nContent-Type: text/plain\r\n\r\nAddress not found\r\n\r\n--000r--\r\n\r\n--000g\r\nContent-Type: message/delivery-status\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n\r\n--000g\r\nContent-Type: message/rfc822\r\n\r\nFrom: Anna <anna@example.org>\r\nMessage-ID: <orig-1@example.org>\r\nSubject: Out\r\n\r\nHello.\r\n\r\n--000g--\r\n",
        B64.encode(status)
    )
}

/// A host with the sent mail `sent1` (`Message-ID` `orig-1@example.org`, to bob and eve) from
/// `mailbox`, open or frozen.
fn dsn_host(mailbox: &str, frozen: bool) -> Fake {
    let h = Fake::new();
    add_view(
        &h,
        "sent1",
        json!({ "id": "sent1", "room": "r1", "_version": 3, "frozen": frozen,
            "parts": [ { "type": MAIL, "attributes": { "subject": "Out", "messageId": "orig-1@example.org", "sendStatus": "sent", "recipients": ["bob@example.com", "eve@example.com"] } },
                { "type": crate::order::SEND_LOG, "attributes": { "outcome": "sent" } } ],
            "references": { "mailbox": [mailbox] } }),
    );
    h.found.borrow_mut().push((
        "messageId = 'orig-1@example.org'".into(),
        json!([{ "id": "sent1" }]),
    ));
    h
}

/// The send log values written at `sent1`.
fn sent1_logs(h: &Fake) -> Vec<Value> {
    sys_ops(h)
        .into_iter()
        .filter(|o| o["id"] == "sent1" && o["op"] == "update")
        .map(|o| o["types"][crate::order::SEND_LOG].clone())
        .collect()
}

#[test]
fn the_reader_tells_a_delivery_status_notification_and_what_it_says() {
    let r = crate::dsn_read::read(DSN_POSTFIX.as_bytes()).unwrap();
    assert_eq!(r.message_id.as_deref(), Some("orig-1@example.org"));
    assert_eq!(
        r.arrival_date.as_deref(),
        Some("Tue, 24 Nov 2026 10:00:00 +0100 (CET)")
    );
    assert_eq!(r.recipients.len(), 1);
    assert_eq!(r.recipients[0].action, "failed");
    assert_eq!(
        r.recipients[0].final_recipient.as_deref(),
        Some("bob@example.com")
    );
    let r = crate::dsn_read::read(DSN_EXCHANGE.as_bytes()).unwrap();
    assert_eq!(r.message_id.as_deref(), Some("orig-1@example.org"));
    assert_eq!(
        r.recipients[0].original_recipient.as_deref(),
        Some("bob@example.com")
    );
    let r = crate::dsn_read::read(dsn_gmail().as_bytes()).unwrap();
    assert_eq!(
        r.recipients
            .iter()
            .map(|x| x.action.as_str())
            .collect::<Vec<_>>(),
        vec!["failed", "delayed", "failed"]
    );
    // a plain mail and another report are none
    assert!(crate::dsn_read::read(PLAIN.as_bytes()).is_none());
    let mdn = DSN_POSTFIX.replace(
        "report-type=delivery-status",
        "report-type=disposition-notification",
    );
    assert!(crate::dsn_read::read(mdn.as_bytes()).is_none());
}

#[test]
fn an_imported_delivery_status_notification_records_its_bounce_at_the_sent_mail() {
    let h = dsn_host("mb1", false);
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(DSN_POSTFIX) })).unwrap();
    assert_eq!(
        out["dsn"],
        json!({ "matched": 1, "recorded": 1, "already": 0, "skipped": 0, "firstFailure": null }),
        "{out}"
    );
    let logs = sent1_logs(&h);
    assert_eq!(logs.len(), 1, "{logs:?}");
    let ev = &logs[0]["events"][0];
    assert_eq!(ev["kind"], "bounce");
    assert_eq!(ev["recipient"], "bob@example.com");
    assert_eq!(ev["source"], "dsn");
    assert_eq!(ev["report"], out["mail"]);
    assert_eq!(ev["at"], "2026-11-24T09:00:00Z");
    assert_eq!(logs[0]["bouncedRecipients"], json!(["bob@example.com"]));
    // the report stays an imported mail
    assert!(out["mail"].is_string());
    // Exchange: matched by the original recipient
    let h = dsn_host("mb1", false);
    let out = import(
        &h,
        &json!({ "mailbox": "mb1", "base64": b64(DSN_EXCHANGE) }),
    )
    .unwrap();
    assert_eq!(out["dsn"]["recorded"], 1, "{out}");
    assert_eq!(
        sent1_logs(&h)[0]["events"][0]["recipient"],
        "bob@example.com"
    );
    // several recipients: only the failed envelope recipient, not the delayed one nor an address
    // the mail was not sent to
    let h = dsn_host("mb1", false);
    let out = import(
        &h,
        &json!({ "mailbox": "mb1", "base64": b64(&dsn_gmail()) }),
    )
    .unwrap();
    assert_eq!(out["dsn"]["recorded"], 1, "{out}");
    let logs = sent1_logs(&h);
    assert_eq!(logs[0]["events"][0]["recipient"], "eve@example.com");
    assert_eq!(logs.len(), 1);
}

#[test]
fn a_delivery_status_notification_for_a_frozen_mail_becomes_a_delivery_event() {
    let h = dsn_host("mb1", true);
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(DSN_POSTFIX) })).unwrap();
    assert_eq!(out["dsn"]["recorded"], 1, "{out}");
    let ops = sys_ops(&h);
    let ev = create(&ops, "event:sent1");
    assert_eq!(ev["types"]["mail:DeliveryEvent"]["source"], "dsn");
    assert!(ops.contains(&json!({ "op": "freeze", "id": "event:sent1" })));
}

#[test]
fn a_delivery_status_notification_without_its_mail_is_only_imported() {
    // the reported mail was sent from another mailbox
    let h = dsn_host("mb2", false);
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(DSN_POSTFIX) })).unwrap();
    assert!(out.get("dsn").is_none(), "{out}");
    assert!(sent1_logs(&h).is_empty());
    // no mail with that Message-ID
    let h = Fake::new();
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(DSN_POSTFIX) })).unwrap();
    assert!(out.get("dsn").is_none(), "{out}");
    // a mail not sent
    let h = dsn_host("mb1", false);
    set_view(
        &h,
        "sent1",
        &["parts"],
        json!([ { "type": MAIL, "attributes": { "messageId": "orig-1@example.org", "sendStatus": "draft", "recipients": ["bob@example.com"] } } ]),
    );
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(DSN_POSTFIX) })).unwrap();
    assert!(out.get("dsn").is_none(), "{out}");
    // a plain mail has no `dsn`
    let h = Fake::new();
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(PLAIN) })).unwrap();
    assert!(out.get("dsn").is_none(), "{out}");
}

#[test]
fn a_bounce_that_cannot_be_written_does_not_fail_the_import() {
    let h = dsn_host("mb1", false);
    h.refuse_ids.borrow_mut().push("sent1".into());
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(DSN_POSTFIX) })).unwrap();
    assert_eq!(out["dsn"]["matched"], 1, "{out}");
    assert_eq!(out["dsn"]["recorded"], 0, "{out}");
    assert_eq!(out["dsn"]["skipped"], 1, "{out}");
    assert_eq!(
        out["dsn"]["firstFailure"]["error"], "rights.denied",
        "{out}"
    );
    assert!(out["mail"].is_string());
}

/// A report on `orig-1@example.org` with these `(recipient, action)` groups and arrival date.
fn dsn_report(groups: &[(&str, &str)], arrival: &str) -> String {
    let mut status = format!("Reporting-MTA: dns; mx.example.com\r\nArrival-Date: {arrival}\r\n");
    for (r, a) in groups {
        status.push_str(&format!(
            "\r\nFinal-Recipient: rfc822; {r}\r\nAction: {a}\r\nStatus: 5.0.0\r\n"
        ));
    }
    format!(
        "From: mailer-daemon@mx.example.com\r\nSubject: failure\r\nDate: Tue, 22 Dec 2026 10:05:00 +0100\r\nMessage-ID: <dsn-{n}@mx.example.com>\r\nContent-Type: multipart/report; report-type=delivery-status; boundary=\"B\"\r\n\r\n--B\r\nContent-Type: text/plain\r\n\r\nfailed\r\n\r\n--B\r\nContent-Type: message/delivery-status\r\n\r\n{status}\r\n--B\r\nContent-Type: text/rfc822-headers\r\n\r\nMessage-ID: <orig-1@example.org>\r\n\r\n--B--\r\n",
        n = groups.len() * 7 + arrival.len()
    )
}

#[test]
fn all_bounces_of_a_report_go_into_one_transaction_and_none_twice() {
    let h = dsn_host("mb1", false);
    let report = dsn_report(
        &[("bob@example.com", "failed"), ("eve@example.com", "failed")],
        "Tue, 24 Nov 2026 10:00:00 +0100",
    );
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(out["dsn"]["recorded"], 2, "{out}");
    let logs = sent1_logs(&h);
    assert_eq!(logs.len(), 1, "one write: {logs:?}");
    assert_eq!(logs[0]["events"].as_array().unwrap().len(), 2);
    assert_eq!(logs[0]["bounces"], 2);
    assert_eq!(logs[0]["bouncedAll"], true);
    // the same bounces again (another report, or the same one forwarded): already recorded
    let h = dsn_host("mb1", false);
    set_at(
        &h,
        "sent1",
        "/parts/1/attributes",
        json!({ "outcome": "sent", "bouncedRecipients": ["bob@example.com"],
            "events": [ { "kind": "bounce", "source": "dsn", "recipient": "eve@example.com" } ] }),
    );
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(
        (
            out["dsn"]["recorded"].clone(),
            out["dsn"]["already"].clone()
        ),
        (json!(0), json!(2)),
        "{out}"
    );
    assert!(sent1_logs(&h).is_empty());
    // a frozen mail with a delivery event from a report for bob
    let h = dsn_host("mb1", true);
    add_view(
        &h,
        "de1",
        json!({ "id": "de1", "room": "r1", "frozen": true, "parts": [ { "type": "mail:DeliveryEvent", "attributes": { "kind": "bounce", "source": "dsn", "recipient": "bob@example.com" } } ], "references": { "mail": ["sent1"] } }),
    );
    set_at(&h, "sent1", "/references/deliveryEvents", json!(["de1"]));
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(
        (
            out["dsn"]["recorded"].clone(),
            out["dsn"]["already"].clone()
        ),
        (json!(1), json!(1)),
        "{out}"
    );
    let ops = sys_ops(&h);
    let ev = create(&ops, "event:sent1");
    assert_eq!(
        ev["types"]["mail:DeliveryEvent"]["recipient"],
        "eve@example.com"
    );
}

#[test]
fn a_refused_write_is_tried_once_more_and_a_busy_kernel_passes_it_over() {
    let report = dsn_report(
        &[("bob@example.com", "failed")],
        "Tue, 24 Nov 2026 10:00:00 +0100",
    );
    // the mail changed (or froze) between the read and the write: read again, written
    for e in ["version.changed", "object.frozen"] {
        let h = dsn_host("mb1", false);
        h.tx_refusals.borrow_mut().push(e.into());
        let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
        assert_eq!(out["dsn"]["recorded"], 1, "{e}: {out}");
    }
    // twice: skipped, named
    let h = dsn_host("mb1", false);
    h.tx_refusals
        .borrow_mut()
        .extend(["version.changed".to_string(), "version.changed".to_string()]);
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(out["dsn"]["skipped"], 1, "{out}");
    assert_eq!(out["dsn"]["firstFailure"]["error"], "version.changed");
    // the kernel busy: not tried again, the import stays
    let h = dsn_host("mb1", false);
    h.tx_refusals.borrow_mut().push("tx.too_many".into());
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(out["dsn"]["skipped"], 1, "{out}");
    assert_eq!(out["dsn"]["firstFailure"]["error"], "tx.too_many");
    assert!(h.tx_refusals.borrow().is_empty());
    assert!(out["mail"].is_string());
}

#[test]
fn the_sent_mail_is_found_behind_other_mails_with_its_message_id() {
    let h = dsn_host("mb1", false);
    // a first page of sent mails of other mailboxes with the same id, then the one of mb1
    let q = "messageId = 'orig-1@example.org' and (outcome = 'sent' or sendStatus = 'sent')";
    let mut first = vec![];
    for i in 0..20 {
        let id = format!("cp{i:02}");
        add_view(
            &h,
            &id,
            json!({ "id": id, "room": "r9", "parts": [ { "type": MAIL, "attributes": { "messageId": "orig-1@example.org", "sendStatus": "sent", "recipients": ["bob@example.com"] } } ], "references": { "mailbox": ["mb9"] } }),
        );
        first.push(json!({ "id": id }));
    }
    {
        let mut f = h.found.borrow_mut();
        f.clear();
        f.push((
            format!("{q} after=cp19"),
            json!({ "items": [ { "id": "sent1" } ], "next": null }),
        ));
        f.push((q.into(), json!({ "items": first, "next": "cp19" })));
    }
    let report = dsn_report(
        &[("bob@example.com", "failed")],
        "Tue, 24 Nov 2026 10:00:00 +0100",
    );
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(out["dsn"]["recorded"], 1, "{out}");
    assert_eq!(sent1_logs(&h).len(), 1);
}

#[test]
fn the_arrival_date_counts_only_between_sending_and_now_and_the_answer_only_for_readers() {
    // an arrival before the mail was sent (or in the future) is not believed: now
    let h = dsn_host("mb1", false);
    set_at(
        &h,
        "sent1",
        "/parts/0/attributes/sentAt",
        json!("2026-11-24T09:30:00Z"),
    );
    let report = dsn_report(
        &[("bob@example.com", "failed")],
        "Tue, 24 Nov 2026 10:00:00 +0100",
    );
    import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    let at = sent1_logs(&h)[0]["events"][0]["at"].clone();
    assert_eq!(at, json!(stamp_of(&h)));
    // within: as written
    let h = dsn_host("mb1", false);
    set_at(
        &h,
        "sent1",
        "/parts/0/attributes/sentAt",
        json!("2026-11-24T08:00:00Z"),
    );
    import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(sent1_logs(&h)[0]["events"][0]["at"], "2026-11-24T09:00:00Z");
    // in the future: now
    let h = dsn_host("mb1", false);
    let later = dsn_report(
        &[("bob@example.com", "failed")],
        "Tue, 22 Dec 2026 10:00:00 +0100",
    );
    import(&h, &json!({ "mailbox": "mb1", "base64": b64(&later) })).unwrap();
    assert_eq!(sent1_logs(&h)[0]["events"][0]["at"], json!(stamp_of(&h)));
    // a caller who may not read the matched mail learns nothing of it; the bounce is recorded
    let mut h = dsn_host("mb1", false);
    h.hidden.push("sent1".into());
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert!(out.get("dsn").is_none(), "{out}");
    assert_eq!(sent1_logs(&h).len(), 1);
}

/// The fake's time now, as the module stamps it.
fn stamp_of(h: &Fake) -> String {
    h.now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

#[test]
fn the_reader_stays_within_bounds_on_hostile_input() {
    // another type: decided on the header section alone
    let big = format!(
        "Content-Type: text/plain\r\n\r\n{}",
        "x\r\n".repeat(200_000)
    );
    assert!(crate::dsn_read::read(big.as_bytes()).is_none());
    // no end of the header section within its bound: none
    let endless = "X-A: b\r\n".repeat(20_000);
    assert!(crate::dsn_read::read(endless.as_bytes()).is_none());
    // many empty lines, broken base64, recipients without empty lines between them, a quoted
    // boundary with `;`, an xtext recipient
    let r = format!(
        "Content-Type: multipart/report; boundary=\"a;b\"; report-type=delivery-status\r\n\r\n--a;b\r\nContent-Type: message/delivery-status\r\n\r\n{}Reporting-MTA: dns; x\r\n\r\nFinal-Recipient: rfc822; bob@example.com\r\nAction: failed\r\nFinal-Recipient: rfc822; eve@example.com\r\nAction: delayed\r\n\r\nOriginal-Recipient: rfc822;b+2Bo@example.com\r\nFinal-Recipient: rfc822;bo@example.com\r\nAction: failed\r\n--a;b\r\nContent-Type: message/delivery-status\r\nContent-Transfer-Encoding: base64\r\n\r\n!!!not*base64###\r\n--a;b\r\nContent-Type: message/rfc822\r\n\r\nMessage-ID: <orig-1@example.org>\r\n\r\n{}--a;b--\r\n",
        "\r\n".repeat(5_000),
        "body line\r\n".repeat(50_000)
    );
    let rep = crate::dsn_read::read(r.as_bytes()).unwrap();
    // of the returned message only its header section counts
    assert_eq!(rep.message_id.as_deref(), Some("orig-1@example.org"));
    let got: Vec<(Option<String>, Option<String>, String)> = rep
        .recipients
        .iter()
        .map(|x| {
            (
                x.final_recipient.clone(),
                x.original_recipient.clone(),
                x.action.clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (Some("bob@example.com".into()), None, "failed".into()),
            (Some("eve@example.com".into()), None, "delayed".into()),
            (
                Some("bo@example.com".into()),
                Some("b+o@example.com".into()),
                "failed".into()
            ),
        ]
    );
    // a report nested in another multipart is not read (only the top level counts)
    let nested = format!(
        "Content-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\n{}--M--\r\n",
        DSN_POSTFIX
    );
    assert!(crate::dsn_read::read(nested.as_bytes()).is_none());
}

/// Sets the value at a JSON pointer of a stored view (array steps by index).
fn set_at(h: &Fake, id: &str, pointer: &str, v: Value) {
    let mut views = h.views.borrow_mut();
    let view = &mut views.iter_mut().find(|(i, _)| i == id).unwrap().1;
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    let at = view.pointer_mut(parent).unwrap();
    at[key] = v;
}

#[test]
fn a_recipient_block_is_read_as_a_whole() {
    let report = |status: &str| {
        format!(
            "Content-Type: multipart/report; report-type=delivery-status; boundary=\"B\"\r\n\r\n--B\r\nContent-Type: message/delivery-status\r\n\r\nReporting-MTA: dns; x\r\n\r\n{status}\r\n--B--\r\n"
        )
    };
    // the action first, the original recipient after it: one recipient
    let r = crate::dsn_read::read(
        report("Action: failed\r\nFinal-Recipient: rfc822; bob@example.com\r\nOriginal-Recipient: rfc822; bob@example.com\r\nStatus: 5.1.1\r\n").as_bytes(),
    )
    .unwrap();
    assert_eq!(r.recipients.len(), 1, "{r:?}");
    assert_eq!(r.recipients[0].action, "failed");
    assert_eq!(
        r.recipients[0].original_recipient.as_deref(),
        Some("bob@example.com")
    );
    // xtext only in Original-Recipient: a `+` in Final-Recipient stays as written
    let r = crate::dsn_read::read(
        report("Original-Recipient: rfc822; bob+2Btag@example.com\r\nFinal-Recipient: rfc822; bob+2Btag@example.com\r\nAction: failed\r\n").as_bytes(),
    )
    .unwrap();
    assert_eq!(
        r.recipients[0].original_recipient.as_deref(),
        Some("bob+tag@example.com")
    );
    assert_eq!(
        r.recipients[0].original_recipient_raw.as_deref(),
        Some("bob+2btag@example.com")
    );
    assert_eq!(
        r.recipients[0].final_recipient.as_deref(),
        Some("bob+2btag@example.com")
    );
    // more recipients than the reader takes: counted
    let many: String = (0..105)
        .map(|i| format!("Final-Recipient: rfc822; r{i}@example.com\r\nAction: failed\r\n\r\n"))
        .collect();
    let r = crate::dsn_read::read(report(&many).as_bytes()).unwrap();
    assert_eq!((r.recipients.len(), r.dropped), (100, 5));
}

#[test]
fn a_plus_address_matches_written_or_decoded() {
    let h = dsn_host("mb1", false);
    set_at(
        &h,
        "sent1",
        "/parts/0/attributes/recipients",
        json!(["bob+tag@example.com"]),
    );
    let report = "Content-Type: multipart/report; report-type=delivery-status; boundary=\"B\"\r\nMessage-ID: <dsn-plus@x>\r\n\r\n--B\r\nContent-Type: message/delivery-status\r\n\r\nReporting-MTA: dns; x\r\n\r\nFinal-Recipient: rfc822; bob+tag@example.com\r\nAction: failed\r\n\r\n--B\r\nContent-Type: text/rfc822-headers\r\n\r\nMessage-ID: <orig-1@example.org>\r\n\r\n--B--\r\n"
        .to_string();
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(out["dsn"]["recorded"], 1, "{out}");
    assert_eq!(
        sent1_logs(&h)[0]["events"][0]["recipient"],
        "bob+tag@example.com"
    );
}

#[test]
fn a_retry_works_out_anew_what_is_to_be_recorded() {
    // the first write is refused, and meanwhile another report recorded bob: the retry records
    // only eve
    let h = dsn_host("mb1", false);
    h.tx_refusals.borrow_mut().push("version.changed".into());
    *h.tx_refusal_then.borrow_mut() = Some((
        "sent1".into(),
        "/parts/1/attributes".into(),
        json!({ "outcome": "sent", "bouncedRecipients": ["bob@example.com"] }),
    ));
    let report = dsn_report(
        &[("bob@example.com", "failed"), ("eve@example.com", "failed")],
        "Tue, 24 Nov 2026 10:00:00 +0100",
    );
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(
        (
            out["dsn"]["recorded"].clone(),
            out["dsn"]["already"].clone()
        ),
        (json!(1), json!(1)),
        "{out}"
    );
    let logs = sent1_logs(&h);
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0]["events"].as_array().unwrap().len(), 1);
    assert_eq!(logs[0]["events"][0]["recipient"], "eve@example.com");
}

#[test]
fn a_report_is_left_unread_after_a_long_import_or_a_long_search() {
    // the import took longer than 4 s: only imported, the failed recipients counted
    let mut h = dsn_host("mb1", false);
    h.tick_ms = 5_000;
    let report = dsn_report(
        &[("bob@example.com", "failed")],
        "Tue, 24 Nov 2026 10:00:00 +0100",
    );
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(out["dsn"]["matched"], 0, "{out}");
    assert_eq!(out["dsn"]["skipped"], 1, "{out}");
    assert_eq!(out["dsn"]["firstFailure"]["error"], "mail.dsn_time");
    assert_eq!(out["dsn"]["firstFailure"]["mail"], Value::Null);
    assert!(sent1_logs(&h).is_empty());
    // ten pages of other mails with the id: given up, named, no mail
    let h = dsn_host("mb1", false);
    let q = "messageId = 'orig-1@example.org' and (outcome = 'sent' or sendStatus = 'sent')";
    {
        let mut f = h.found.borrow_mut();
        f.clear();
        for p in (1..10).rev() {
            f.push((
                format!("{q} after=p{p}"),
                json!({ "items": [ { "id": format!("x{p}") } ], "next": format!("p{}", p + 1) }),
            ));
        }
        f.push((
            q.into(),
            json!({ "items": [ { "id": "x0" } ], "next": "p1" }),
        ));
    }
    let out = import(&h, &json!({ "mailbox": "mb1", "base64": b64(&report) })).unwrap();
    assert_eq!(
        out["dsn"]["firstFailure"]["error"], "mail.dsn_search_limit",
        "{out}"
    );
    assert_eq!(out["dsn"]["skipped"], 1);
}

/// Every string in an answer, for looking for ids in it.
fn strings_of(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings_of(x, out)),
        Value::Object(o) => o.iter().for_each(|(k, x)| {
            out.push(k.clone());
            strings_of(x, out)
        }),
        _ => {}
    }
}

fn names_none_of(out: &Value, ids: &[&str]) {
    let mut all = vec![];
    strings_of(out, &mut all);
    for s in all {
        for id in ids {
            assert!(!s.contains(id), "{id} named in {out}");
        }
    }
}

#[test]
fn a_stock_run_names_no_object_the_caller_cannot_read() {
    // the caller reads mailbox A and its mail; B's mailbox and mails it does not
    let hidden = ["mbB1", "mbB2", "mailB1", "mailB2"];
    let mut h = Fake::with_uploads(&[]);
    // the caller manages a mailbox (the rights decide per object; reading decides what is named)
    h.may = true;
    h.hidden = hidden.iter().map(|s| s.to_string()).collect();
    add_view(
        &h,
        "mbA",
        json!({ "id": "mbA", "parts": [ { "type": MAILBOX, "attributes": { "name": "A" } } ] }),
    );
    h.mailboxes = vec![json!({ "id": "mbA" })];
    {
        let mut f = h.found.borrow_mut();
        // prepareStock, phase `mailboxes`: A and B on the first page, B alone on the second
        f.push((
            "@reachedOverImap after=mbB1".into(),
            json!({ "items": [ { "id": "mbB2" } ], "next": "mbB2" }),
        ));
        f.push((
            "@reachedOverImap after=mbB2".into(),
            json!({ "items": [], "next": null }),
        ));
        f.push((
            "@reachedOverImap".into(),
            json!({ "items": [ { "id": "mbA" }, { "id": "mbB1" } ], "next": "mbB1" }),
        ));
        // freezeStock: B's mails on pages of their own
        f.push((
            "@readyToFreeze after=mailB1".into(),
            json!({ "items": [ { "id": "mailB2" } ], "next": "mailB2" }),
        ));
        f.push((
            "@readyToFreeze after=mailB2".into(),
            json!({ "items": [], "next": null }),
        ));
        f.push((
            "@readyToFreeze".into(),
            json!({ "items": [ { "id": "mailB1" } ], "next": "mailB1" }),
        ));
        // upgradeStock: the queue of earlier versions
        f.push((
            "sendStatus in ('queued', 'failed', 'cancelled') after=mailB1".into(),
            json!({ "items": [ { "id": "mailB2" } ], "next": "mailB2" }),
        ));
        f.push((
            "sendStatus in ('queued', 'failed', 'cancelled') after=mailB2".into(),
            json!({ "items": [], "next": null }),
        ));
        f.push((
            "sendStatus in ('queued', 'failed', 'cancelled')".into(),
            json!({ "items": [ { "id": "mailB1" } ], "next": "mailB1" }),
        ));
    }
    for id in ["mbB1", "mbB2"] {
        add_view(
            &h,
            id,
            json!({ "id": id, "rooms": ["rB"], "parts": [ { "type": MAILBOX, "attributes": { "name": "B" } } ], "references": { "room": ["rB"] } }),
        );
    }
    for (id, mb) in [("mailB1", "mbB1"), ("mailB2", "mbB2")] {
        add_view(
            &h,
            id,
            stock_mail(
                id,
                json!({ "sendStatus": "failed" }),
                json!({ "mailbox": [mb] }),
            ),
        );
    }
    // each run to its end, every answer looked through
    let run = |op: &dyn Fn(&Value) -> Result<Value, String>, cursor: &str| {
        let mut params = json!({});
        let mut calls = 0;
        loop {
            let out = op(&params).unwrap();
            names_none_of(&out, &hidden);
            calls += 1;
            assert!(calls < 30, "the run does not end: {out}");
            match out.get(cursor).and_then(Value::as_str) {
                Some(n) => params = json!({ "after": n }),
                None => return calls,
            }
        }
    };
    let prepared = run(&|p| prepare_stock(&h, p), "next");
    assert!(prepared > 11, "every phase and both pages of B: {prepared}");
    // the sealed cursors went back to the module and on to the kernel as they were
    let qs = h.queries.borrow().clone();
    assert!(
        qs.iter()
            .any(|(_, q)| q["where"] == "@reachedOverImap" && q["after"] == "mbB2"),
        "{qs:?}"
    );
    assert_eq!(run(&|p| freeze_stock(&h, p), "next"), 3);
    assert!(
        h.queries
            .borrow()
            .iter()
            .any(|(_, q)| q["where"] == "@readyToFreeze" && q["after"] == "mailB2")
    );
    assert_eq!(run(&|p| upgrade_stock(&h, p), "next"), 3);
    // one key for the tenant, made as the carrier in the module room
    let keys: Vec<Value> = sys_ops(&h)
        .into_iter()
        .filter(|o| o["op"] == "create" && o["types"].get(crate::cursor::CURSOR_KEY).is_some())
        .collect();
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert_eq!(keys[0]["room"], "room-mail");
    // a sealed cursor of one run is no cursor of another, and a changed one is refused
    let out = prepare_stock(&h, &json!({ "after": "mailboxes:" })).unwrap();
    let sealed = out["next"].as_str().unwrap().to_string();
    assert!(sealed.starts_with("s1."), "{out}");
    assert_eq!(
        err_id(&freeze_stock(&h, &json!({ "after": sealed })).unwrap_err()),
        "mail.bad_params"
    );
    let mut changed = sealed.clone();
    changed.push('A');
    assert_eq!(
        err_id(&prepare_stock(&h, &json!({ "after": changed })).unwrap_err()),
        "mail.bad_params"
    );
    // an error of a run names no object the caller cannot read
    let e = crate::cursor::error_for_caller(
        &h,
        error(
            "object.not_found",
            "no such object",
            json!({ "id": "mbB1", "param": "after" }),
        ),
    );
    assert!(!e.contains("mbB1") && e.contains("after"), "{e}");
    // a plain cursor is taken only when it names no object or one the caller reads: one naming
    // B's mailbox, or a made-up id to look between B's objects, is refused before anything is read
    let queried = h.queries.borrow().len();
    for (run, after) in [
        ("prepare", json!({ "after": "mailboxes:mbB1" })),
        (
            "prepare",
            json!({ "after": "mailboxes:7f000000-0000-4000-8000-000000000000" }),
        ),
        ("freeze", json!({ "after": "mailB1" })),
        (
            "freeze",
            json!({ "count": true, "after": "80000000-0000-4000-8000-000000000000" }),
        ),
        ("upgrade", json!({ "after": "mailB2" })),
        ("upgrade", json!({ "inboxAfter": "tnef:mailB2" })),
    ] {
        let r = match run {
            "prepare" => prepare_stock(&h, &after),
            "freeze" => freeze_stock(&h, &after),
            _ => upgrade_stock(&h, &after),
        };
        assert_eq!(err_id(&r.unwrap_err()), "mail.bad_params", "{after}");
    }
    assert!(
        h.queries.borrow()[queried..]
            .iter()
            .all(|(t, q)| q.get("after").is_none() || t.contains("Mailbox")),
        "nothing paged from a refused cursor"
    );
    // one the caller reads, and a phase alone, are taken
    prepare_stock(&h, &json!({ "after": "mailboxes:mbA" })).unwrap();
    prepare_stock(&h, &json!({ "after": "rooms:" })).unwrap();
    // a sealed cursor of the parameter after is no inboxAfter
    let out = upgrade_stock(&h, &json!({ "after": "mailB1" }));
    assert!(out.is_err());
    let sealed_after = {
        let out = freeze_stock(&h, &json!({})).unwrap();
        out["next"].as_str().unwrap().to_string()
    };
    assert_eq!(
        err_id(&upgrade_stock(&h, &json!({ "inboxAfter": sealed_after })).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn documents_and_rooms_are_named_only_to_a_caller_who_reads_them() {
    // alignLeft: the documents the caller reads, the others counted
    let mut h = moving_mailbox_host(
        json!({ "id": "mbA", "moved": 3, "skippedCount": 0, "align": ["d1", "d2"] }),
    );
    h.tick_ms = 10_000;
    add_view(&h, "d1", json!({ "id": "d1" }));
    h.hidden = vec!["d2".into()];
    let out = prepare_stock(&h, &json!({ "after": "channel:" })).unwrap();
    assert_eq!(out["alignLeft"], json!(["d1"]), "{out}");
    assert_eq!(out["alignLeftOthers"], 1, "{out}");
    // a count of freezeStock names the rooms of mails the caller reads only
    let mut h = rooms_host();
    h.mailboxes = vec![json!({ "id": "mbA" })];
    let mut s1 = stock_mail("s1", json!({}), json!({}));
    s1["rooms"] = json!(["rA"]);
    let mut s2 = stock_mail("s2", json!({}), json!({ "mailbox": ["mbB"] }));
    s2["rooms"] = json!(["rSecret"]);
    add_view(&h, "s1", s1.clone());
    h.hidden = vec!["s2".into()];
    h.grants
        .push(("mbB".into(), "write@mail:Mailbox".into(), false));
    h.found.borrow_mut().push((
        "@readyToFreeze".into(),
        json!({ "items": [s1, s2], "next": "s2" }),
    ));
    let out = freeze_stock(&h, &json!({ "count": true })).unwrap();
    names_none_of(&out, &["rSecret", "s2"]);
    assert_eq!(out["byRoom"]["others"]["skipped"], 1, "{out}");
    assert_eq!(out["byRoom"]["rA"]["frozen"], 1, "{out}");
}

/// The only write of `setup`: the tenant's key of the sealed cursors, once; a second `setup` makes
/// none.
fn assert_only_the_cursor_key(h: &Fake) {
    let ops = sys_ops(h);
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert!(
        ops[0]["types"].get(crate::cursor::CURSOR_KEY).is_some(),
        "{ops:?}"
    );
    assert_eq!(ops[0]["room"], "room-mail");
    setup(h, &json!({})).unwrap();
    assert_eq!(sys_ops(h).len(), 1);
}

#[test]
fn an_error_of_a_run_names_nothing_the_caller_cannot_read_anywhere_in_it() {
    let mut h = Fake::new();
    h.hidden = vec!["mbB".into()];
    add_view(&h, "mbB", json!({ "id": "mbB" }));
    add_view(&h, "mbA", json!({ "id": "mbA" }));
    let e = crate::cursor::error_for_caller(
        &h,
        error(
            "x.failed",
            "mailbox mbB failed",
            json!({ "objects": ["mbA", "mbB", "0b7e0000-0000-4000-8000-000000000000"], "at": { "id": "mbB", "cursor": "rooms:mbB" }, "param": "after", "mailbox": "mbA" }),
        ),
    );
    assert!(!e.contains("mbB") && !e.contains("0b7e0000"), "{e}");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["params"]["objects"], json!(["mbA"]));
    assert_eq!(v["params"]["mailbox"], "mbA");
    assert_eq!(v["params"]["param"], "after");
    assert_eq!(
        v["description"],
        "the run stopped at an object you cannot read"
    );
    // nothing to leave out: the error as it was
    let plain = error("x.failed", "as it was", json!({ "param": "after" }));
    assert_eq!(crate::cursor::error_for_caller(&h, plain.clone()), plain);
}

#[test]
fn setup_never_fails_on_the_key_of_the_sealed_cursors() {
    // the transaction that would make the key is refused: setup answers all the same
    let h = rooms_host();
    h.tx_refusals.borrow_mut().push("rights.denied".into());
    let out = setup(&h, &json!({})).unwrap();
    assert_eq!(
        out["cursorKey"],
        json!({ "error": "rights.denied" }),
        "{out}"
    );
    assert_eq!(out["more"], false);
    assert!(crate::cursor::keys(&h).unwrap().is_empty());
    // the random source fails: the same
    let h = rooms_host();
    let out = crate::work::setup_with(&h, &json!({}), |h| {
        crate::cursor::ensure_key_with(h, |_| Err("no entropy".into()))
    })
    .unwrap();
    assert_eq!(
        out["cursorKey"],
        json!({ "error": "mail.no_random" }),
        "{out}"
    );
    // a run that has to seal then makes it, or names why it cannot
    let e = crate::cursor::key_with(&h, |_| Err("no entropy".into())).unwrap_err();
    assert_eq!(err_id(&e), "mail.no_random");
    assert_eq!(crate::status("mail.no_random"), 503);
    let mut u = rooms_host();
    u.cursor_keys_unreadable = true;
    let e = crate::cursor::key_with(&u, |k| {
        k.fill(1);
        Ok(())
    })
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.no_cursor_key");
    assert_eq!(crate::status("mail.no_cursor_key"), 503);
    // a setup that made the key answers as before
    let h = rooms_host();
    let out = setup(&h, &json!({})).unwrap();
    assert!(out.get("cursorKey").is_none(), "{out}");
    assert_eq!(crate::cursor::keys(&h).unwrap().len(), 1);
}

#[test]
fn a_cursor_sealed_with_either_of_two_keys_opens() {
    // two calls at the very start each made a key: the first by id seals from then on, and a
    // cursor sealed with the other still opens
    let mut h = rooms_host();
    h.hidden = vec!["mailX".into()];
    crate::cursor::ensure_key_with(&h, |k| {
        k.fill(1);
        Ok(())
    })
    .unwrap();
    let whole = crate::cursor::whole;
    let first = crate::cursor::hand_out(&h, "freezeStock", "after", Some("mailX"), whole).unwrap();
    h.system_orders.borrow_mut().push(json!([
        { "op": "create", "ref": "a", "room": "room-mail", "types": { crate::cursor::CURSOR_KEY: { "key": "02".repeat(32) } } }
    ]));
    assert_eq!(crate::cursor::keys(&h).unwrap().len(), 2);
    let second = crate::cursor::hand_out(&h, "freezeStock", "after", Some("mailX"), whole).unwrap();
    assert_ne!(
        first, second,
        "the new seal is made with the key first by id"
    );
    for c in [&first, &second] {
        assert_eq!(
            crate::cursor::open(&h, "freezeStock", "after", c.as_str(), whole)
                .unwrap()
                .as_deref(),
            Some("mailX")
        );
    }
}

#[test]
fn a_kernel_error_names_no_object_the_caller_cannot_read_in_any_form() {
    let mut h = Fake::new();
    let (a, b, c) = (
        "0a000000-0000-4000-8000-00000000000a",
        "0b000000-0000-4000-8000-00000000000b",
        "0c000000-0000-4000-8000-00000000000c",
    );
    add_view(&h, a, json!({ "id": a }));
    for x in [b, c] {
        add_view(&h, x, json!({ "id": x }));
    }
    h.hidden = vec![b.into(), c.into()];
    // as the kernel answers a delete that a live reference holds back
    let e = json!({
        "error_id": "object.referenced", "status": 409,
        "description": format!("object {b} is referenced by {c} (and by {a})"),
        "hint": format!("release the reference of {c} first"),
        "params": { "id": b, "blockers": [ { "id": c, "type": "tasks:Task", "end": "concerns" }, { "id": a, "type": "mail:Mail" } ],
            "byObject": { b: ["concerns"], a: ["mail"] }, "cursor": format!("rooms:{b}") }
    })
    .to_string();
    let out = crate::cursor::error_for_caller(&h, e);
    assert!(!out.contains(b) && !out.contains(c), "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        v["description"],
        "the run stopped at an object you cannot read"
    );
    assert_eq!(v["hint"], "release the reference of (hidden) first");
    assert_eq!(
        v["params"]["blockers"][1]["id"], a,
        "a readable object stays: {out}"
    );
    assert_eq!(v["params"]["byObject"][a], json!(["mail"]));
    assert_eq!(v["error_id"], "object.referenced");
    // only the description names one: it is replaced as well
    let e = json!({ "error_id": "x.y", "status": 400, "description": format!("cannot read {b}"), "params": {} }).to_string();
    let out = crate::cursor::error_for_caller(&h, e);
    assert!(!out.contains(b), "{out}");
}

#[test]
fn a_mailbox_administrator_freezes_the_mails_of_its_mailbox_without_reading_them() {
    // the profile mailboxAdmin reads no mails: the mailbox decides, the carrier freezes
    let mut h = stock_host();
    h.hidden = vec!["s1".into(), "s2".into()];
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(
        out["skippedFor"]["notWritable"], 2,
        "only the mails of mbX: {out}"
    );
    let frozen: Vec<String> = sys_ops(&h)
        .iter()
        .filter(|o| o["op"] == "freeze")
        .filter_map(|o| o["id"].as_str().map(String::from))
        .collect();
    assert!(
        frozen.contains(&"s1".to_string()) && frozen.contains(&"s2".to_string()),
        "{frozen:?}"
    );
    // the count says the same (it asks once per set of rooms: mbX's mails lie in its room)
    for id in ["s5", "s7"] {
        set_at(&h, id, "/rooms", json!(["rX"]));
    }
    let out = freeze_stock(&h, &json!({ "count": true })).unwrap();
    assert_eq!(out["skippedFor"]["notWritable"], 2, "{out}");
    // a hidden mail of the run that the kernel refuses is counted, not named
    let h = stock_host();
    let mut h = h;
    h.hidden = vec!["s1".into()];
    h.tx_refusals.borrow_mut().push("lock.held".into());
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["skippedFor"]["cannotFreeze"], 1, "{out}");
    assert_eq!(
        out["firstFailure"],
        json!({ "mail": null, "error": "lock.held" }),
        "{out}"
    );
    names_none_of(&out, &["s1"]);
}

#[test]
fn freeze_ready_names_no_mail_its_carrier_cannot_read() {
    // the schedule runs as the carrier: a refused mail it cannot read is counted, not named
    let mut h = stock_host();
    h.system = true;
    h.hidden = vec!["s1".into()];
    h.tx_refusals.borrow_mut().push("lock.held".into());
    let out = crate::inbox::freeze_ready(&h, &json!({})).unwrap();
    assert_eq!(out["failed"], 1, "{out}");
    assert_eq!(
        out["firstFailure"],
        json!({ "mail": null, "error": "lock.held" }),
        "{out}"
    );
    names_none_of(&out, &["s1"]);
    // a readable one is named
    let mut h = stock_host();
    h.system = true;
    h.tx_refusals.borrow_mut().push("lock.held".into());
    let out = crate::inbox::freeze_ready(&h, &json!({})).unwrap();
    assert_eq!(out["firstFailure"]["mail"], "s1", "{out}");
}

#[test]
fn freeze_stock_with_hidden_mails_in_every_case() {
    // a hidden mail without a mailbox: the caller must read and write the mail itself
    let mut h = stock_host();
    set_at(&h, "s1", "/references/mailbox", json!([]));
    h.hidden = vec!["s1".into()];
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(out["skippedFor"]["notWritable"], 3, "s1, s5, s7: {out}");
    assert!(
        !sys_ops(&h)
            .iter()
            .any(|o| o["op"] == "freeze" && o["id"] == "s1")
    );
    // a hidden mail with deposits: they are cleared up as for any mail, and none is named
    let mut h = stock_host();
    h.hidden = vec!["s4".into(), "d1".into(), "d2".into()];
    let out = freeze_stock(&h, &json!({})).unwrap();
    assert_eq!(
        out["deposits"],
        json!({ "deleted": 1, "failed": 1, "referenced": 0 }),
        "{out}"
    );
    names_none_of(&out, &["s4", "d1", "d2"]);
    // a dry run that would be refused at a hidden mail's deposit names neither
    let mut h = stock_host();
    h.hidden = vec!["s4".into(), "d1".into(), "d2".into()];
    h.refuse_ids.borrow_mut().push("d1".into());
    let out = freeze_stock(&h, &json!({ "dryRun": true })).unwrap();
    assert_eq!(
        out["firstFailure"],
        json!({ "mail": null, "error": "mail.would_be_refused" }),
        "{out}"
    );
    names_none_of(&out, &["s4", "d1", "d2"]);
    assert!(h.system_orders.borrow().is_empty());
    // a count names no room of hidden mails: they count under others, frozen all the same
    let mut h = stock_host();
    h.hidden = vec!["s1".into(), "s2".into()];
    for id in ["s5", "s7"] {
        set_at(&h, id, "/rooms", json!(["rX"]));
    }
    h.hidden.push("s5".into());
    let out = freeze_stock(&h, &json!({ "count": true })).unwrap();
    // s1 and s2 freeze under others; s5 (mbX, not writable) is skipped there
    assert_eq!(out["byRoom"]["others"]["frozen"], 2, "{out}");
    assert_eq!(out["byRoom"]["others"]["skipped"], 1, "{out}");
    // rX and rA are named for s7 and s3, which the caller reads
    names_none_of(&out, &["s1", "s2", "s5"]);
    // a hidden mail without a mailbox in a set of rooms with writable ones is asked on its own:
    // not writable, while the others of its set still freeze
    let mut h = stock_host();
    set_at(&h, "s2", "/references/mailbox", json!([]));
    h.hidden = vec!["s2".into()];
    let out = freeze_stock(&h, &json!({ "count": true })).unwrap();
    assert_eq!(
        out["byRoom"]["others"],
        json!({ "frozen": 0, "open": 0, "skipped": 1 }),
        "{out}"
    );
    assert_eq!(out["skippedFor"]["notWritable"], 3, "s2, s5, s7: {out}");
    assert!(
        out["byRoom"]["rA"]["frozen"].as_u64().unwrap() >= 3,
        "{out}"
    );
}

#[test]
fn a_clone_leaves_out_what_belongs_to_the_original() {
    // the kernel's clone markers: the references and facets a clone must not take over
    let types = include_str!("../../../i3cm/types/mail.ts");
    for line in [
        "@noClone letterheadEdition?:",
        "@noClone campaignRef?:",
        "@noClone replaces?:",
        // a clone is a new message with its own Message-ID and date, and without send state
        "@indexed @noClone messageId?:",
        "@indexed @noClone sentAt?:",
        "@noClone dateAsWritten?:",
        "@noClone queuedAt?:",
        "@noClone retryAfter?:",
        "@noClone sendAttempts?:",
        "@noClone sendError?:",
        "@noClone smtpResponse?:",
        "@noClone letterheadName?:",
        "@indexed @noClone campaign?:",
        "@indexed @noClone campaignKey?:",
        "@indexed @noClone campaignSlot?:",
        "@noClone prerendered?:",
        "@noClone inWindow?:",
        "@indexed @noClone queueMailbox?:",
        "@indexed @noClone waitsFor?:",
    ] {
        assert!(types.contains(line), "{line}");
    }
    // a required value is never marked (the kernel warns), and the draft state comes over
    for line in [
        "@indexed receivedAt!:",
        "  @indexed sendStatus?:",
        "  archive?:",
        "  sentCopy?:",
    ] {
        assert!(types.contains(line), "{line}");
    }
    assert!(!types.contains("@noClone receivedAt"));
    for class in ["SendLog", "Imported"] {
        assert!(
            types.contains(&format!(
                "@ns(\"mail\") @noClone @requires(Mail)\nexport class {class} {{"
            )),
            "{class}"
        );
    }
    // objects of their own about the original are never cloned; a cloned channel has no mailbox
    for class in [
        "CursorKey",
        "DeliveryEvent",
        "Recheck",
        "ArchivePdf",
        "Deposit",
        "ArchiveTask",
        "Source",
        "Campaign",
    ] {
        let at = types
            .find(&format!("export class {class} "))
            .unwrap_or_else(|| panic!("{class}"));
        let line = types[..at].lines().last().unwrap_or_default();
        assert!(line.contains("@notClonable"), "{class}: {line}");
    }
    assert!(types.contains("@ns(\"mail\") @requires(Channel) @noClone"));
    // a cloned template series has no letterhead mark: every facet on a type of another module
    // is left out of a clone
    assert!(
        types.contains("@ns(\"mail\") @requires(Template) @noClone\nexport class LetterheadSeries")
    );
    for line in types
        .lines()
        .filter(|l| l.starts_with("@ns(\"mail\") @requires("))
    {
        let own = line.contains("@requires(Mail)") || line.contains("@requires(MailAttachment)");
        assert!(own || line.contains("@noClone"), "{line}");
    }
    // the orders never freeze and so are never cloned; no marker on a part reference
    assert!(!types.contains("@noClone @partOf") && !types.contains("@partOf @noClone"));
}

#[test]
fn a_count_names_only_the_rooms_the_caller_sees() {
    // s3 lies in rA, which the caller reads, and in rB, which it does not: counted under rA alone
    let mut h = stock_host();
    set_at(&h, "s3", "/rooms", json!(["rA", "rB"]));
    h.hidden_rooms = vec!["rB".into()];
    let out = freeze_stock(&h, &json!({ "count": true })).unwrap();
    let rooms = out["byRoom"].as_object().unwrap();
    assert!(rooms.keys().all(|k| !k.contains("rB")), "{out}");
    let base = freeze_stock(&stock_host(), &json!({ "count": true })).unwrap();
    assert_eq!(out["frozen"], base["frozen"], "{out}");
    assert_eq!(
        out["byRoom"]["rA"]["frozen"], base["byRoom"]["rA"]["frozen"],
        "{out}"
    );
    // a mail whose rooms the caller sees none of counts under others
    let mut h = stock_host();
    set_at(&h, "s1", "/rooms", json!(["rB"]));
    h.hidden_rooms = vec!["rB".into()];
    let out = freeze_stock(&h, &json!({ "count": true })).unwrap();
    assert!(
        out["byRoom"]
            .as_object()
            .unwrap()
            .keys()
            .all(|k| !k.contains("rB")),
        "{out}"
    );
    assert_eq!(out["byRoom"]["others"]["frozen"], 1, "{out}");
    // a mail gone meanwhile counts as not writable, and the count goes on
    let mut h = stock_host();
    h.system_hidden = vec!["s1".into()];
    let out = freeze_stock(&h, &json!({ "count": true })).unwrap();
    assert_eq!(
        out["byRoom"]["others"]["skipped"],
        base["byRoom"]["others"]["skipped"].as_u64().unwrap_or(0) + 1,
        "{out}"
    );
    assert_eq!(
        out["skippedFor"]["notWritable"],
        base["skippedFor"]["notWritable"].as_u64().unwrap() + 1,
        "{out}"
    );
}

#[test]
fn a_clone_is_settled_in_the_room_of_its_mailbox_and_received_now() {
    // the kernel makes the mail first and runs its hooks before its attachment exists
    let h = rooms_host();
    add_view(
        &h,
        "c1",
        json!({ "id": "c1", "rooms": ["mail", "rC"], "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "receivedAt": "2020-01-01T00:00:00Z", "documentDate": "2020-01-01" } } ], "references": { "mailbox": ["mbA"] } }),
    );
    let hook = json!({ "on": "create", "phase": "after", "id": "c1", "clonedFrom": "d1" });
    let out = crate::settle_clone(&h, &hook).unwrap();
    assert_eq!(out["id"], "c1", "{out}");
    let ops = sys_ops(&h);
    let now = crate::archive::stamp(h.now());
    // dated to the clone, also over values the clone operation gave
    assert!(
        ops.iter().any(|o| o["op"] == "update"
            && o["id"] == "c1"
            && o["types"][MAIL]["receivedAt"] == json!(now)
            && o["types"][MAIL]["documentDate"] == json!(crate::parse::day(h.now()))),
        "{ops:?}"
    );
    // into the mailbox's room, out of the module room; the room the clone operation chose stays,
    // as at a create
    assert!(
        ops.iter()
            .any(|o| o["op"] == "place" && o["id"] == "c1" && o["room"] == "rA"),
        "{ops:?}"
    );
    assert!(
        !ops.iter().any(|o| o["op"] == "remove" && o["room"] == "rC"),
        "{ops:?}"
    );
    // then the attachment is made, in the rooms the clone had when it began: its hook puts it
    // into the rooms of its mail as they are now
    set_at(&h, "c1", "/rooms", json!(["rA", "rC"]));
    add_view(
        &h,
        "a1",
        json!({ "id": "a1", "rooms": ["mail", "rC"], "parts": [ { "type": ATTACHMENT, "attributes": { "inline": false } } ], "references": { "mail": ["c1"] } }),
    );
    let before = sys_ops(&h).len();
    let out = crate::settle_clone(
        &h,
        &json!({ "on": "create", "phase": "after", "id": "a1", "clonedFrom": "a0" }),
    )
    .unwrap();
    assert_eq!(out["placed"], 1, "{out}");
    let ops = sys_ops(&h)[before..].to_vec();
    assert_eq!(
        ops,
        vec![json!({ "op": "place", "id": "a1", "room": "rA" })],
        "{ops:?}"
    );
    // in place already: nothing
    set_at(&h, "a1", "/rooms", json!(["mail", "rA", "rC"]));
    let n = h.system_orders.borrow().len();
    assert_eq!(
        crate::settle_clone(
            &h,
            &json!({ "on": "create", "phase": "after", "id": "a1", "clonedFrom": "a0" })
        )
        .unwrap(),
        json!({})
    );
    assert_eq!(h.system_orders.borrow().len(), n);
    // not a clone: nothing
    let h = rooms_host();
    add_view(
        &h,
        "c1",
        json!({ "id": "c1", "rooms": ["mail"], "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "mailbox": ["mbA"] } }),
    );
    let plain = json!({ "on": "create", "phase": "after", "id": "c1" });
    assert_eq!(crate::settle_clone(&h, &plain).unwrap(), json!({}));
    assert!(h.system_orders.borrow().is_empty());
    // a nested mail of a clone gets the times and the rooms of its carrier, and is only placed
    let h = rooms_host();
    add_view(
        &h,
        "c1",
        json!({ "id": "c1", "rooms": ["rA"], "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "mailbox": ["mbA"] } }),
    );
    add_view(
        &h,
        "n1",
        json!({ "id": "n1", "rooms": ["mail"], "parts": [ { "type": MAIL, "attributes": {} } ], "references": { "mailbox": ["mbA"], "carrier": ["c1"] } }),
    );
    crate::settle_clone(
        &h,
        &json!({ "on": "create", "phase": "after", "id": "n1", "clonedFrom": "n0" }),
    )
    .unwrap();
    let ops = sys_ops(&h);
    assert!(
        ops.iter().any(|o| o["op"] == "update" && o["id"] == "n1"),
        "{ops:?}"
    );
    assert!(
        ops.contains(&json!({ "op": "place", "id": "n1", "room": "rA" })),
        "{ops:?}"
    );
    assert!(ops.iter().all(|o| o["op"] != "remove"), "{ops:?}");
}

#[test]
fn a_clone_is_refused_for_mails_as_they_are_stored() {
    let h = Fake::new();
    let content = json!({ "sha256": "ab".repeat(32), "mediaType": "message/rfc822" });
    // a received mail: its original and the import record
    add_view(
        &h,
        "r1",
        json!({ "id": "r1", "room": "r1", "content": content, "parts": [ { "type": MAIL, "attributes": { "subject": "in", "messageId": "a@example.com", "receivedAt": "2026-01-01T00:00:00Z" } }, { "type": crate::inbox::IMPORTED, "attributes": { "importedAt": "2026-01-01T00:00:00Z" } } ], "references": { "mailbox": ["mb1"] } }),
    );
    // a sent mail: the built message and its send log, sendStatus gone
    add_view(
        &h,
        "s1",
        json!({ "id": "s1", "room": "r1", "content": content, "parts": [ { "type": MAIL, "attributes": { "subject": "out", "messageId": "b@example.com" } }, { "type": "mail:SendLog", "attributes": { "outcome": "sent", "entries": [ { "attempt": 1, "at": "2026-01-01T00:00:00Z", "result": "sent" } ] } } ], "references": { "mailbox": ["mb1"], "letterheadEdition": ["ed1"] } }),
    );
    // a mail of a campaign, rendered elsewhere and queued
    add_view(
        &h,
        "k1",
        json!({ "id": "k1", "room": "r1", "content": content, "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "prerendered": true, "campaign": "m1", "campaignKey": "row1", "campaignSlot": "m1|row1", "queueMailbox": "mb1" } } ], "references": { "mailbox": ["mb1"], "campaignRef": ["camp1"] } }),
    );
    // a finished original given to compose
    add_view(
        &h,
        "o1",
        json!({ "id": "o1", "room": "r1", "content": content, "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "messageId": "c@example.com", "archive": true, "sentCopy": true } } ], "references": { "mailbox": ["mb1"] } }),
    );
    for (src, why) in [
        ("r1", "received"),
        ("s1", "sent"),
        ("k1", "campaign"),
        ("o1", "original"),
    ] {
        let e = check_mail(&h, &clone_hook(src, MAIL, json!({}))).unwrap_err();
        let v: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(
            (v["error_id"].clone(), v["params"]["reason"].clone()),
            (json!("mail.not_clonable"), json!(why)),
            "{src}: {e}"
        );
    }
}

#[test]
fn an_attachment_clone_with_an_unreadable_source_is_refused() {
    let mut h = Fake::new();
    h.get_fails
        .push(("system:a1".into(), "kernel.internal".into()));
    let hook = json!({ "on": "create", "phase": "before", "id": "clone1", "clonedFrom": "a1",
        "op": { "op": "create", "room": "r1", "types": { ATTACHMENT: {} } } });
    let e = crate::check_attachment(&h, &hook).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(
        (v["error_id"].clone(), v["params"]["reason"].clone()),
        (json!("mail.not_clonable"), json!("unreadable")),
        "{e}"
    );
    // a source the kernel does not know is left to the kernel
    let mut h = Fake::new();
    h.system_hidden = vec!["a1".into()];
    assert!(crate::check_attachment(&h, &hook).is_ok());
}

#[test]
fn a_mail_has_an_original_when_it_was_stored_finished() {
    use crate::guard::{Guard, guard_view, has_original};
    let content = json!({ "sha256": "ab".repeat(32), "mediaType": "message/rfc822" });
    // `compose` with `original` and `sendRendered`: marked stored finished
    let finished = json!({ "id": "o1", "content": content, "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "prerendered": true, "queueMailbox": "mb1", "archive": true, "sentCopy": false } } ], "references": { "mailbox": ["mb1"] } });
    assert!(has_original(&finished));
    assert_eq!(guard_view(&finished), Guard::Campaign, "kept until sent");
    // a draft of the stock the module built, with its message and `queueMailbox` (its sending
    // failed or was withdrawn): no original, still editable, built again
    for outcome in ["failed", "withdrawn"] {
        let built = json!({ "id": "d1", "content": content, "texts": [crate::TEXT_MD], "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "folder": "Sent", "queueMailbox": "mb1" } }, { "type": "mail:SendLog", "attributes": { "outcome": outcome } } ], "references": { "mailbox": ["mb1"] } });
        assert!(!has_original(&built), "{outcome}");
        assert_eq!(guard_view(&built), Guard::None, "{outcome}");
    }
    // a draft not built yet
    let draft = json!({ "id": "d2", "parts": [ { "type": MAIL, "attributes": { "sendStatus": "draft", "queueMailbox": "mb1" } } ] });
    assert!(!has_original(&draft));
    // the flags decide archive and the sent copy; missing at a mail stored finished: none
    assert!(!crate::inbox::archive_wanted(
        &json!({ "id": "l1", "content": content, "parts": [ { "type": MAIL, "attributes": { "prerendered": true } } ] })
    ));
    assert!(crate::inbox::archive_wanted(
        &json!({ "id": "l2", "content": content, "parts": [ { "type": MAIL, "attributes": { "prerendered": true, "archive": true } } ] })
    ));
    assert!(crate::inbox::archive_wanted(
        &json!({ "id": "r1", "content": content, "parts": [ { "type": MAIL, "attributes": {} } ] })
    ));
    // only the paths that store a mail finished write the mark
    for (name, src, writes) in [
        ("original.rs", include_str!("original.rs"), true),
        ("rendered.rs", include_str!("rendered.rs"), true),
        ("send.rs", include_str!("send.rs"), false),
        ("order.rs", include_str!("order.rs"), false),
    ] {
        assert_eq!(src.contains("\"prerendered\".into()"), writes, "{name}");
    }
}

#[test]
fn compose_with_original_answers_as_before_and_builds_nothing() {
    let eml = finished_eml("", true, true);
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    let mut p = original_params(eml.as_bytes());
    p["campaign"] = json!("c1");
    p["key"] = json!("row-1");
    let out = compose(&h, &p).unwrap();
    let mut keys: Vec<&str> = out
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        vec![
            "attachments",
            "contentHash",
            "dateAdded",
            "embedded",
            "mail",
            "messageId",
            "sendStatus",
            "state"
        ],
        "{out}"
    );
    assert_eq!(
        (out["sendStatus"].clone(), out["state"].clone()),
        (json!("draft"), json!("draft"))
    );
    let ops = sys_ops(&h);
    let m = &create(&ops, "m")["types"][MAIL];
    // no letterhead output: nothing is built, no edition linked, no name recorded
    assert!(m.get("letterheadName").is_none(), "{m}");
    assert!(
        !ops.iter()
            .any(|o| o["reference"] == LINK_LETTERHEAD_EDITION || o["end"] == "letterheadEdition"),
        "{ops:?}"
    );
    assert!(
        !h.calls.borrow().iter().any(|c| c.0.starts_with("tpl:")),
        "no template call"
    );
    // with a campaign both flags default to no; the stored mail has its original
    assert_eq!(
        (m["archive"].clone(), m["sentCopy"].clone()),
        (json!(false), json!(false))
    );
    assert_eq!(m["prerendered"], true, "stored finished");
    // the same errors: a missing key, a header mismatch
    let mut no_key = p.clone();
    no_key.as_object_mut().unwrap().remove("key");
    let h = original_host(eml.as_bytes());
    mailing_of(&h, "approved", "acct-person");
    assert_eq!(
        err_id(&compose(&h, &no_key).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn upgrade_stock_gives_prerendered_mails_their_flags() {
    let host = || {
        let mut h = sending_host();
        h.mailboxes = vec![json!({ "id": "mb1", "room": "r1" })];
        h.grants
            .push(("mb1".into(), "write@mail:Mailbox".into(), true));
        let mail = |id: &str, a: Value| json!({ "id": id, "_version": 3, "parts": [ { "type": MAIL, "attributes": a } ], "references": { "mailbox": ["mb1"] } });
        add_view(
            &h,
            "p1",
            mail("p1", json!({ "prerendered": true, "archive": true })),
        );
        add_view(&h, "p2", mail("p2", json!({ "prerendered": true })));
        add_view(
            &h,
            "p3",
            mail(
                "p3",
                json!({ "prerendered": true, "archive": true, "sentCopy": true }),
            ),
        );
        add_view(&h, "d1", mail("d1", json!({ "queueMailbox": "mb1" })));
        h.found.borrow_mut().push((
            "prerendered = true and (archive.empty() or sentCopy.empty())".into(),
            json!({ "items": [ { "id": "p1" }, { "id": "p2" }, { "id": "p3" }, { "id": "d1" } ], "next": null }),
        ));
        h
    };
    let h = host();
    let out = upgrade_stock(&h, &json!({})).unwrap();
    assert_eq!(
        out["flags"],
        json!({ "done": 2, "passed": 1, "next": null }),
        "{out}"
    );
    let orders = h.system_orders.borrow().clone();
    let update = |id: &str| {
        orders.iter().find(|o| o["ops"][0]["id"] == id).map(|o| {
            (
                o["expectVersions"][id].clone(),
                o["ops"][0]["types"][MAIL].clone(),
            )
        })
    };
    // only the missing flags, as no: a flag set stays
    assert_eq!(update("p1"), Some((json!(3), json!({ "sentCopy": false }))));
    assert_eq!(
        update("p2"),
        Some((json!(3), json!({ "archive": false, "sentCopy": false })))
    );
    assert_eq!(update("p3"), None, "both set: untouched");
    assert_eq!(update("d1"), None, "not stored finished: passed over");
    // the budget spent before the first mail: busy, nothing done, the next call begins there
    let mut h = host();
    h.tick_ms = 60_000;
    let out = upgrade_stock(&h, &json!({})).unwrap();
    assert_eq!(out["flags"]["done"], 0, "{out}");
    assert_eq!(out["busy"], true, "{out}");
    assert_eq!(out["flags"]["next"], json!(null), "{out}");
}
