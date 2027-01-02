//! Freezing (since 0.16 last, see `inbox`): the module's schedule `freezeReady` freezes the mails
//! of the filter `readyToFreeze`, and `freezeStock` does the same for a mailbox administrator, in
//! pages. Both page through the cheaper filter `freezeCandidate` and check the rest per mail
//! (`freeze_due`). Only the top mail (no `carrier`) is named; its attachments, nested mails and deposit are
//! parts and freeze with it. Freezing is always written as the carrier `system`.
//!
//! * Every folder freezes (`Trash`, `Drafts` and `Junk` too, an empty or unknown one as well): the
//!   folder is a free attribute and exempts nothing.
//! * A mail whose archive PDF is wanted and not made is never frozen: it gets its archive order
//!   instead, and freezes once the PDF is stored.
//! * Before it freezes, a mail ends the links a frozen mail would hold for good (its letterhead,
//!   its campaign).

use serde_json::{Map, Value, json};

use crate::import::part;
use crate::work;
use crate::{Host, MAIL, MAILBOX, error};

/// The right the carrier needs to freeze a mail, asked on its own type: asking `freeze` on the
/// whole object would also answer no for the orders (`@noFreeze`) still attached to it, which
/// are detached before the freeze.
pub const FREEZE_MAIL: &str = "freeze@mail:Mail";
/// The value of `waitsFor` while a mail waits for the TNEF worker.
pub const WAITS_TNEF: &str = "tnef";
/// How many levels `top_mail` climbs and `attachments_of` descends.
const MAX_LEVELS: usize = 8;

/// Localized or prefixed names of the drafts and trash folders that earlier versions stored as they
/// came, lower case, with the name the module knows. `prepareStock` renames them, matched ignoring
/// case and surrounding spaces, among the open received mails of the filter `localFolder`.
pub const LOCAL_FOLDERS: [(&str, &str); 10] = [
    ("entwürfe", "Drafts"),
    ("inbox.entwürfe", "Drafts"),
    ("inbox/entwürfe", "Drafts"),
    ("inbox.drafts", "Drafts"),
    ("inbox/drafts", "Drafts"),
    ("papierkorb", "Trash"),
    ("inbox.papierkorb", "Trash"),
    ("inbox/papierkorb", "Trash"),
    ("inbox.trash", "Trash"),
    ("inbox/trash", "Trash"),
];

/// The name the module knows for a localized or prefixed drafts or trash folder.
pub fn known_folder(folder: &str) -> Option<&'static str> {
    let f = folder.trim().to_lowercase();
    LOCAL_FOLDERS.iter().find(|(l, _)| *l == f).map(|(_, k)| *k)
}

/// The name `prepareStock` gives the folder of a mail (its view): `known_folder` of its `folder`,
/// and none for a mail with `folderUse`: the importer named the folder's use, and its name is the
/// real one (`Papierkorb`, `INBOX.Entwürfe`) and stays.
pub fn renamed_folder(view: &Value) -> Option<&'static str> {
    if mail_attr(view, "folderUse").is_some() {
        return None;
    }
    mail_attr(view, "folder").and_then(known_folder)
}

/// The one target of an end of cardinality one: `Ok(None)` for none, `Err(Ambiguous)` for more
/// than one. The required kernel refuses a second target at each link; kernels before
/// 0.13.0-beta.5 let the end hold one until the order ended. As a defence beside the kernel's
/// check, what the module does on the strength of one target never picks one of two.
pub(crate) fn one_ref(view: &Value, end: &str) -> Result<Option<String>, Ambiguous> {
    let mut r = refs(view, end);
    r.dedup();
    match r.len() {
        0 => Ok(None),
        1 => Ok(r.pop()),
        _ => Err(Ambiguous),
    }
}

/// More than one target at an end of cardinality one (see `one_ref`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ambiguous;

/// `mail.ambiguous_mailbox` (409): the object `id` points to more than one target at `end` (an end
/// of cardinality one, in the middle of an order); nothing is done until the order has ended.
pub(crate) fn ambiguous(id: &str, end: &str) -> String {
    error(
        "mail.ambiguous_mailbox",
        "the object points to more than one target at an end that holds one",
        json!({ "id": id, "end": end, "hint": "end the order or transaction that links the second target, then call again" }),
    )
}

pub(crate) fn refs(view: &Value, end: &str) -> Vec<String> {
    view.get("references")
        .and_then(|r| r.get(end))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn mail_attr<'a>(view: &'a Value, k: &str) -> Option<&'a str> {
    part(view, MAIL)
        .and_then(|a| a.get(k))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Whether a mail view is frozen, as the kernel's object view says.
pub fn is_frozen(view: &Value) -> bool {
    view.get("frozen").and_then(Value::as_bool) == Some(true)
}

/// The top mail of a mail (itself when it has no `carrier`), read as the carrier: `(id, view)`.
pub fn top_mail(host: &dyn Host, mail: &str) -> Result<(String, Value), String> {
    let mut id = mail.to_string();
    let mut view = host.get_as_system(&id)?;
    for _ in 0..MAX_LEVELS {
        match refs(&view, "carrier").into_iter().next() {
            Some(c) => {
                view = host.get_as_system(&c)?;
                id = c;
            }
            None => break,
        }
    }
    Ok((id, view))
}

/// The attachments of a mail and of its nested mails, read as the carrier: `(id, view)`.
pub fn attachments_of(host: &dyn Host, mail: &str) -> Result<Vec<(String, Value)>, String> {
    let mut out: Vec<(String, Value)> = vec![];
    let mut level = vec![mail.to_string()];
    for _ in 0..MAX_LEVELS {
        let mut next = vec![];
        for m in &level {
            let Ok(v) = host.get_as_system(m) else {
                continue;
            };
            for a in refs(&v, "attachments") {
                if out.iter().any(|(x, _)| *x == a) {
                    continue;
                }
                if let Ok(av) = host.get_as_system(&a) {
                    out.push((a, av));
                }
            }
            next.extend(refs(&v, "embedded"));
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    Ok(out)
}

/// The attachments of a mail and its nested mails that wait for the TNEF worker (`needsTnef`).
pub fn waiting_tnef(host: &dyn Host, mail: &str) -> Result<Vec<(String, Value)>, String> {
    Ok(attachments_of(host, mail)?
        .into_iter()
        .filter(|(_, v)| crate::tnef::waits(v))
        .collect())
}

/// The room a new object of the mail is created in (its archive task, archive PDF, source): the
/// module room `mail-private` for a mail of a mailbox connection, the room of the mail otherwise.
pub fn room_of_mail(host: &dyn Host, view: &Value) -> Option<String> {
    if let Ok(private) = work::room_id(host, work::PRIVATE_ROOM)
        && work::lies_in(view, &private)
    {
        return Some(private);
    }
    work::home_room(host, view)
}

/// The operations that end the links of a mail to its letterhead (`letterhead` of an earlier
/// version, `letterheadSeries`), when it has them. A frozen mail would hold the link for good, and
/// the letterhead could then never be deleted; the mail keeps the name `send` recorded in
/// `letterheadName`, and `letterheadEdition`, the frozen edition it was built in.
pub fn letterhead_ops(mail: &str, view: &Value) -> Vec<Value> {
    let mut ops = vec![];
    if !refs(view, "letterhead").is_empty() {
        ops.push(json!({ "op": "unlink", "id": mail, "end": "letterhead", "reference": crate::LINK_LETTERHEAD }));
    }
    if !refs(view, "letterheadSeries").is_empty() {
        ops.push(json!({ "op": "unlink", "id": mail, "end": "letterheadSeries", "reference": crate::LINK_LETTERHEAD_SERIES }));
    }
    ops
}

/// The operation that freezes a top mail with its parts.
pub fn freeze_op(mail: &str) -> Value {
    json!({ "op": "freeze", "id": mail })
}

/// The references of the module whose holder end is `@partOf` (none is `@mutual`), with the type
/// of their target: linking or unlinking them writes the target too, so the kernel also asks
/// `write@<target type>` on it.
pub(crate) const PART_OF_REFERENCES: [(&str, &str); 5] = [
    (crate::LINK_ATTACHMENT, MAIL),
    (crate::LINK_CARRIER, MAIL),
    (crate::LINK_ARCHIVE, MAIL),
    (crate::LINK_DEPOSIT, MAIL),
    ("mail:LetterheadFile.letterhead", crate::LETTERHEAD),
];

/// The first object of `ops` (the order of one item) that the carrier may not write as the order
/// would, with the right that failed (`(id, art)`), asked before writing (`may_as_system`). Runs
/// over many items write each item in a transaction of its own (`tx::alone`), where a refusal
/// skips only that item; this check is what a dry run (`freezeStock {dryRun: true}`) asks instead.
/// It approximates what the kernel asks and covers the operations the module writes. Asked per
/// op: `delete` for a delete; `write@<type>` for each type an update gives; `create@<type>` for an
/// attach (on the object) and for a create (at its room, per type); `delete@<type>` for a detach;
/// `remove` on the object for a remove or a move (the kernel also asks at the rooms involved,
/// which the interface cannot ask for ahead, so a move or remove may still be refused); `freeze`
/// for a freeze (the kernel asks it for the whole with its parts); for a link `write@<holder type>`
/// on the end that holds the reference (`from`), and for a reference in `PART_OF_REFERENCES` also
/// `write@<target type>` on the other end (`to`; for other references that end is a lookup and
/// needs only read, which the module has where it found the object). Linking an existing object
/// as a part (`PART_OF_REFERENCES`) also makes it lie in the rooms of its whole, which the kernel
/// checks as reading and placing it there: neither is asked here, so such a link may still be
/// refused. An unlink by end names the end of `id`: at the holder's end (the field of the
/// reference) it asks `write@<holder type>` on `id` and, for a `@partOf` reference,
/// `write@<target type>` on each object the end points to; at the other end it asks, for a
/// `@partOf` reference, `write@<target type>` on `id`, and `write@<holder type>` on each object
/// at that end (the holders). With `target` only that object is asked, not every one at the end.
/// The objects at an end are read as the carrier; when that read fails the check reports the
/// right on `id` as refused, so an item it cannot judge counts as one that would be refused. Any
/// other op on an existing object asks `write` (all its types), which approximates the right of
/// that op. Objects the same order creates are not asked. Locks are not asked.
pub(crate) fn refused_by_carrier(
    host: &dyn Host,
    ops: &[Value],
) -> Result<Option<(String, String)>, String> {
    let created: Vec<&str> = ops
        .iter()
        .filter(|o| o["op"] == "create")
        .filter_map(|o| o["ref"].as_str())
        .collect();
    let types_of = |op: &Value, art: &str| -> Vec<String> {
        op["types"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(t, _)| format!("{art}@{t}"))
            .collect()
    };
    // `ns:Type.end` names the reference by its holder type
    let holder = |op: &Value| -> String {
        op["reference"]
            .as_str()
            .and_then(|r| r.rsplit_once('.'))
            .map(|(t, _)| format!("write@{t}"))
            .unwrap_or_else(|| "write".into())
    };
    // the target type of a `@partOf` reference
    let part_of = |op: &Value| -> Option<&'static str> {
        let r = op["reference"].as_str()?;
        PART_OF_REFERENCES
            .iter()
            .find(|(n, _)| *n == r)
            .map(|(_, t)| *t)
    };
    let one = |op: &Value, art: &str| -> Vec<String> {
        op["type"]
            .as_str()
            .map(|t| format!("{art}@{t}"))
            .into_iter()
            .collect()
    };
    for op in ops {
        let at = |k: &str| op[k].as_str().filter(|i| !created.contains(i));
        let (id, arts): (Option<&str>, Vec<String>) = match op["op"].as_str() {
            Some("delete") => (at("id"), vec!["delete".into()]),
            Some("update") => (at("id"), types_of(op, "write")),
            Some("attach") => (at("id"), one(op, "create")),
            Some("detach") => (at("id"), one(op, "delete")),
            Some("create") => (at("room"), types_of(op, "create")),
            // approximated: the rooms a move or remove touches are not asked
            Some("remove" | "move") => (at("id"), vec!["remove".into()]),
            Some("freeze") => (at("id"), vec!["freeze".into()]),
            Some("link") => (at("from"), vec![holder(op)]),
            // an unlink by link id names no object; one by end is asked below
            Some("unlink") => (None, vec![]),
            // approximated: `write` on all types stands for the right of any other op
            _ => (at("id"), vec!["write".into()]),
        };
        let mut checks: Vec<(String, String)> = match id {
            Some(i) => arts.into_iter().map(|a| (i.to_string(), a)).collect(),
            None => vec![],
        };
        // a `@partOf` reference writes its target too
        let target_art = part_of(op).map(|t| format!("write@{t}"));
        if op["op"] == "link"
            && let (Some(art), Some(to)) = (&target_art, at("to"))
        {
            checks.push((to.to_string(), art.clone()));
        }
        // an unlink by end: the end named is the holder's (the field of the reference) or the
        // other one
        if op["op"] == "unlink"
            && let (Some(i), Some(end)) = (at("id"), op["end"].as_str())
        {
            let field = op["reference"]
                .as_str()
                .and_then(|r| r.rsplit_once('.'))
                .map(|(_, f)| f);
            let holder_side = field == Some(end);
            // what the end of `i` points to (only `target`, when the unlink names it), where its
            // rights count: at the holder's end of a lookup reference none
            let need_others = !holder_side || target_art.is_some();
            let others: Vec<String> = match op["target"].as_str() {
                _ if !need_others => vec![],
                Some(t) => vec![t.to_string()],
                None => match host.get_as_system(i) {
                    Ok(v) => refs(&v, end),
                    Err(_) => {
                        let art = if holder_side {
                            holder(op)
                        } else {
                            target_art.clone().unwrap_or_else(|| "write".into())
                        };
                        return Ok(Some((i.to_string(), art)));
                    }
                },
            };
            let others = others
                .into_iter()
                .filter(|o| !created.contains(&o.as_str()));
            if holder_side {
                checks.push((i.to_string(), holder(op)));
                if let Some(art) = &target_art {
                    checks.extend(others.map(|o| (o, art.clone())));
                }
            } else {
                if let Some(art) = &target_art {
                    checks.push((i.to_string(), art.clone()));
                }
                checks.extend(others.map(|o| (o, holder(op))));
            }
        }
        for (id, a) in checks {
            if !host.may_as_system(&id, &a)? {
                return Ok(Some((id, a)));
            }
        }
    }
    Ok(None)
}

/// The refusal of `import` into a room where the carrier may not freeze.
pub fn cannot_freeze(id: &str) -> String {
    error(
        "mail.cannot_freeze",
        "the module may not freeze mails in this room",
        json!({ "id": id, "hint": "import into a mailbox, or into a room below the module room mail" }),
    )
}

/// The warning of a report that would freeze a mail the carrier may not freeze: the report is
/// recorded and the mail stays open, so that a drone or worker never repeats its work (a mail sent
/// twice) because of a right the operator has to fix.
pub fn freeze_warning(id: &str) -> Value {
    json!({ "error_id": "mail.cannot_freeze", "params": { "id": id, "detail": "the module may not freeze mails in this room; the mail stays open" } })
}

/// The attributes a version expectation needs: `{id: _version}` for each view that names one.
pub fn versions(list: &[(&str, &Value)]) -> Map<String, Value> {
    let mut m = Map::new();
    for (id, v) in list {
        if let Some(n) = v.get("_version").and_then(Value::as_i64) {
            m.insert((*id).to_string(), json!(n));
        }
    }
    m
}

/// Most mails `freezeStock` looks at per call, and its default. Each mail costs about five reads of
/// the carrier (the mail, its attachments, its deposits, rights) before the one order of the page;
/// 100 keeps a call well inside the kernel's 10 s per order.
pub const STOCK_MAX: usize = 100;
pub const STOCK_DEFAULT: usize = 50;
/// Mailboxes `manages_mailboxes` looks at per query page, and pages at most: at most 1000 right
/// checks before `rights.denied`, well inside the kernel's 10 s. A caller who manages none of the
/// first 1000 readable mailboxes is refused; the check per mail decides for the rest.
const MAILBOX_PAGE: usize = 500;
const MAILBOX_PAGES: usize = 2;
const MAILBOX_CHECKS: usize = MAILBOX_PAGE * MAILBOX_PAGES;
/// The candidates of `freezeStock` and `freezeReady`: `readyToFreeze` without its conditions over
/// the attached types `mail:Imported` and `mail:SendLog`, which `freeze_due` checks per mail, and
/// without `_freezable`. The kernel tests an attribute of an attached type with a subquery per
/// mail, and `_freezable` with a recursive query over the parts per mail; on a tenant with a
/// hundred thousand mails either takes minutes. The candidates' filter uses only the mail's own
/// data. What `_freezable` said is told per mail: `freeze_due` passes over a mail held open by a
/// work type of this module on the mail itself (an order, its cut record) or by an open failure;
/// a part held open deeper (another module's work on an attachment) makes the kernel refuse the
/// freeze with `object.no_freeze` (`NOT_FREEZABLE`), and the mail is passed over as well.
pub const STOCK_WHERE: &str = "@freezeCandidate";

/// The kernel's refusal of a freeze while a type marked `@noFreeze` holds the object or a part open.
pub const NOT_FREEZABLE: &str = "object.no_freeze";

/// Whether the kernel refused a freeze because something still holds the mail open: such a
/// candidate is passed over as if the filter had left it out (`_freezable`).
pub fn not_freezable(e: &str) -> bool {
    crate::mailbox::error_id(e).as_deref() == Some(NOT_FREEZABLE)
}

/// The work types of this module the kernel attaches to a mail itself, each marked `@noFreeze`:
/// while one is attached the mail is not `_freezable`.
const HOLDING: [&str; 4] = [
    crate::order::SEND_ORDER,
    crate::inbox::ARCHIVE_ORDER,
    crate::inbox::RECHECK_ORDER,
    crate::CUT_RECORD,
];

/// Whether a type part of the mail's view holds it open (`_freezable` false on the mail itself):
/// a work type of this module (`HOLDING`), or a failure (a type named `…Failure`, attached to the
/// mail by the kernel for failed work) without its `resolution`.
fn held_open(view: &Value) -> bool {
    let Some(parts) = view.get("parts").and_then(Value::as_array) else {
        return false;
    };
    parts.iter().any(|p| {
        let t = p.get("type").and_then(Value::as_str).unwrap_or_default();
        HOLDING.contains(&t)
            || (t.ends_with("Failure")
                && p.get("attributes")
                    .and_then(|a| a.get("resolution"))
                    .is_none_or(Value::is_null))
    })
}

/// The conditions of `readyToFreeze` that `freezeCandidate` leaves to module code, on a mail's
/// view at `now`: nothing of the mail itself holds it open (`held_open`), and received
/// (`importedAt`), or sent with a closed send log (`outcome` `sent`, and `bounceUntil` missing or
/// passed, or `bouncedAll`), or sent by an earlier version (`sendStatus` `sent`) without an
/// outcome. A mail of the candidates that fails it is passed over.
pub fn freeze_due(view: &Value, now: chrono::DateTime<chrono::Utc>) -> bool {
    if held_open(view) {
        return false;
    }
    let given = |v: Option<&Value>| v.is_some_and(|v| !v.is_null());
    if given(part(view, crate::inbox::IMPORTED).and_then(|a| a.get("importedAt"))) {
        return true;
    }
    let log = part(view, crate::order::SEND_LOG);
    let outcome = log.and_then(|a| a.get("outcome")).filter(|v| !v.is_null());
    if outcome.and_then(Value::as_str) == Some("sent") {
        let log = log.expect("an outcome lies in the send log");
        let over = match log.get("bounceUntil").filter(|v| !v.is_null()) {
            None => true,
            Some(v) => v
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|t| t <= now),
        };
        return over || log.get("bouncedAll").and_then(Value::as_bool) == Some(true);
    }
    outcome.is_none() && mail_attr(view, "sendStatus") == Some("sent")
}
/// The parameters `freezeStock` knows.
const STOCK_PARAMS: [&str; 4] = ["limit", "after", "dryRun", "count"];
/// Mails `freezeStock` counts per call with `count: true`, and pages of mailboxes it reads for
/// their rooms: a count takes one query page with the mails' references and asks the rights once per
/// set of rooms and mailbox.
pub const COUNT_MAX: usize = 500;
pub const COUNT_DEFAULT: usize = 200;

fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

/// Whether the caller may freeze the mail `id` (its view `view`) in a stock run: it may write the
/// mailbox the mail belongs to (asked once per mailbox, kept in `writable`), or, for a mail
/// without one, read and write the mail itself.
fn manages_mail(
    host: &dyn Host,
    id: &str,
    view: &Value,
    writable: &mut Map<String, Value>,
) -> Result<bool, String> {
    // a mail that points to two mailboxes (in the middle of an order) is skipped
    let Ok(mb) = one_ref(view, "mailbox") else {
        return Ok(false);
    };
    match mb {
        Some(mb) => match writable.get(&mb) {
            Some(v) => Ok(v.as_bool() == Some(true)),
            None => {
                let m = host.may(&mb, &format!("write@{MAILBOX}"))?;
                writable.insert(mb, json!(m));
                Ok(m)
            }
        },
        // a mail without a mailbox: the caller must read and write it
        None => Ok(host.get(id).is_ok() && host.may(id, &format!("write@{MAIL}"))?),
    }
}

/// Whether a stock run over mailboxes (`freezeStock`, `upgradeStock`) has nothing to do because the
/// tenant has no mailbox and no mail at all (asked as the carrier), for a caller who may create
/// mailboxes in the module room (profile `mailboxAdmin`): then the run answers at once with nothing
/// done and nothing left, instead of refusing a caller who manages no mailbox because there is
/// none. Mails without a mailbox (imported into a room) are a stock of their own: with any mail
/// the run refuses such a caller as before, never answering done without looking.
pub(crate) fn no_mailboxes_for_admin(host: &dyn Host) -> Result<bool, String> {
    let page = host.query_as_system(MAILBOX, &json!({ "limit": 1 }))?;
    if !crate::import::items(&page).0.is_empty() {
        return Ok(false);
    }
    let page = host.query_as_system(MAIL, &json!({ "limit": 1 }))?;
    if !crate::import::items(&page).0.is_empty() {
        return Ok(false);
    }
    let Ok(room) = work::room_id(host, work::MODULE_ROOM) else {
        return Ok(false);
    };
    host.may(&room, crate::mailbox::MAY_CREATE_MAILBOX)
}

/// Whether the caller manages mailboxes: it may write one of the mailboxes it reads (looking at
/// up to `MAILBOX_CHECKS` of them).
pub(crate) fn manages_mailboxes(host: &dyn Host) -> Result<bool, String> {
    let mut after: Option<String> = None;
    let mut checks = 0;
    for _ in 0..MAILBOX_PAGES {
        let mut q = json!({ "where": "name.exists()", "limit": MAILBOX_PAGE });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let (page, next) = crate::import::items(&host.query(MAILBOX, &q)?);
        for m in page {
            if checks >= MAILBOX_CHECKS {
                return Ok(false);
            }
            checks += 1;
            // only the right counts: `protectedBy` is named to every reader, and a reader is no
            // administrator (under a protection `may` says no, and the caller is refused)
            if let Some(id) = m.get("id").and_then(Value::as_str)
                && host.may(id, &format!("write@{MAILBOX}"))?
            {
                return Ok(true);
            }
        }
        match next {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    Ok(false)
}

/// `freezeStock {limit?, after?, dryRun?}`: freezes the mails ready to freeze (the filter
/// `readyToFreeze`, as the module's schedule `freezeReady` does), in pages of top mails ordered by
/// id (`limit`, default 50, at most 100; a larger one counts as 100; `after` the `next` of the
/// previous answer): a mailbox administrator's tool for the transition. Per mail, in this order:
/// deposits in `preview` or `confirmed` are deleted (unless a live reference of another module
/// points at one, asked of the kernel first: it stays and freezes with the mail, counted in
/// `deposits.referenced`), `queued` ones become `failed`, or `unclear` when an append was begun
/// (`begun`; counted in `deposits.failed` all the same) (and leave the
/// depositing drone's work room); a link to a letterhead or a campaign is ended; the mail is
/// frozen. A mail whose archive PDF is wanted and not made gets its archive order instead
/// (`archiveOrders`); it freezes once the PDF is stored. Every folder freezes (`open` is always 0,
/// kept for callers of earlier versions). Left alone: mails whose mailbox the caller may not
/// write (a mail without one: the mail itself), or whose room cannot be told, and mails in a room
/// where the module's carrier may not freeze (`skipped`, by reason in `skippedFor`), and mails that
/// are write-protected or whose freeze the kernel refuses with `room.protected` because a part lies
/// in a protected area by a placement of its own (kernel 0.13.0-beta.7; `skippedFor.protected`,
/// frozen by a call after the protection is lifted). Reading the
/// mails is not needed: the module freezes as its carrier, the profile `mailboxAdmin` reads no
/// mails, and the answer names a mail only to a caller who reads it (`firstFailure.mail` null
/// otherwise, a cursor sealed). The caller must manage
/// a mailbox (`rights.denied` otherwise); each mail is written as the carrier in a transaction of
/// its own: a mail the kernel refuses (a part the carrier may not freeze, a lock another holds, a
/// hook) is skipped as `cannotFreeze` while the others go on, and the first one is named in
/// `firstFailure` (`{mail, error}`). When the kernel has no room for another transaction
/// (`tx.too_many`, `server.busy`) the call ends before that mail (`next`), or answers that error
/// when it is the first. With `dryRun: true` nothing is written and the counts say what a run
/// would do, the carrier's rights asked instead (`mail.would_be_refused`). Unknown parameters are
/// `mail.bad_params`. Answers `{frozen, waiting, archiveOrders, open, skipped, deposits: {deleted,
/// failed, referenced}, firstFailure, next, dryRun}` (`waiting`: mails whose send or archive order or inbox
/// work hangs); call again with `after` = `next` until `next` is null. Running it again freezes
/// nothing twice. A cursor that names a mail the caller cannot read is handed out sealed
/// (`crate::cursor`); a failure names only what the caller reads.
pub fn freeze_stock(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mut out =
        freeze_page(host, params).map_err(|e| crate::cursor::error_for_caller(host, e))?;
    let next = out.get("next").and_then(Value::as_str).map(String::from);
    out["next"] = crate::cursor::hand_out(
        host,
        FREEZE_OP,
        "after",
        next.as_deref(),
        crate::cursor::whole,
    )?;
    crate::cursor::failures_for_caller(host, &mut out);
    Ok(out)
}

/// The run `freezeStock` as its cursors name it.
const FREEZE_OP: &str = "freezeStock";

fn freeze_page(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if let Some(o) = params.as_object()
        && let Some(k) = o.keys().find(|k| !STOCK_PARAMS.contains(&k.as_str()))
    {
        return Err(bad(
            k,
            "unknown parameter",
            "freezeStock takes limit, after, dryRun and count",
        ));
    }
    let after = match params.get("after") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            crate::cursor::open(host, FREEZE_OP, "after", Some(s), crate::cursor::whole)?
        }
        Some(_) => {
            return Err(bad(
                "after",
                "after must be the next of the previous answer",
                "leave it out to start",
            ));
        }
    };
    let dry = match params.get("dryRun") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(bad(
                "dryRun",
                "dryRun must be true or false",
                "give dryRun: true to count without writing",
            ));
        }
    };
    let count = match params.get("count") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(bad(
                "count",
                "count must be true or false",
                "give count: true to count fast without writing",
            ));
        }
    };
    if count && params.get("dryRun") == Some(&Value::Bool(false)) {
        return Err(bad(
            "count",
            "count writes nothing; it cannot go with dryRun: false",
            "leave dryRun out or give dryRun: true",
        ));
    }
    let (default, max) = if count {
        (COUNT_DEFAULT, COUNT_MAX)
    } else {
        (STOCK_DEFAULT, STOCK_MAX)
    };
    let limit = match params.get("limit") {
        None | Some(Value::Null) => default,
        Some(v) => v
            .as_u64()
            .filter(|n| *n >= 1)
            .ok_or_else(|| {
                bad(
                    "limit",
                    "limit must be a whole number from 1",
                    "leave it out for 50 (200 with count); more than 100 (500 with count) counts as that",
                )
            })?
            .min(max as u64) as usize,
    };
    if !manages_mailboxes(host)? {
        // a tenant without mailboxes: nothing to freeze, for an administrator of mailboxes
        if no_mailboxes_for_admin(host)? {
            return Ok(empty_page(dry, count));
        }
        return Err(error(
            "rights.denied",
            "you may not freeze the mails of a mailbox",
            json!({ "hint": "ask for the profile mailboxAdmin" }),
        ));
    }
    if count {
        return count_stock(host, limit, after);
    }
    let mut q = json!({ "where": STOCK_WHERE, "limit": limit });
    if let Some(a) = &after {
        q["after"] = json!(a);
    }
    let budget = work::Budget::start(host);
    let (page, next) = crate::import::items(&host.query_as_system(MAIL, &q)?);
    // the last mail handled, when the time budget ends the page early
    let mut last: Option<String> = None;
    let mut stopped = false;
    let deposit_room = work::room_id(host, work::WORK_DEPOSIT)?;
    let mut writable: Map<String, Value> = Map::new();
    let (mut frozen, mut waiting, mut skipped, mut archive_orders) = (0, 0, 0, 0);
    // why mails were skipped: their mailbox not writable by the caller (a mail without one: the
    // mail), their room not to be told, or in a room where the module's carrier may not freeze
    let (mut not_writable, mut cannot, mut uncut) = (0, 0, 0);
    // mails write-protected, or a part of them (kernel 0.13.0-beta.7): they wait for the protection
    let mut protected = 0;
    let (mut deleted, mut failed) = (0, 0);
    // deposits not deleted because a live reference points at them (they freeze with their mail)
    let mut kept = 0;
    let mut first: Option<Value> = None;
    // each mail is written as the carrier in a transaction of its own (`tx::alone`): a mail whose
    // order the kernel refuses (a part the carrier may not freeze, an object it may not change, a
    // lock another holds, a hook) is skipped (`cannotFreeze`) while the others go on; a write that
    // waited for a row another order holds until the code's deadline (`module.timeout`, kernel
    // 0.13.0-beta.6) ends the run as a busy kernel does (`tx::busy`). A dry run
    // writes nothing and asks the carrier's rights instead (`refused_by_carrier`)
    let write = |ops: Vec<Value>| -> Result<Written, String> {
        if dry {
            return Ok(match refused_by_carrier(host, &ops)? {
                Some((at, art)) => Written::Refused(
                    json!({ "error_id": "mail.would_be_refused", "params": { "id": at, "art": art } })
                        .to_string(),
                ),
                None => Written::Done,
            });
        }
        Ok(match crate::tx::alone(host, &Value::Array(ops), &budget) {
            Ok(_) => Written::Done,
            Err(e) if crate::tx::busy(&e) => Written::Busy(e),
            Err(e) => Written::Refused(e),
        })
    };
    // a refused mail is counted, the first one named
    let refused = |id: &str, e: &str, first: &mut Option<Value>| {
        eprintln!("mail: freezeStock passed over mail {id} ({e})");
        first.get_or_insert_with(|| crate::mailbox::failure_entry(host, "mail", id, e));
    };
    let now = host.now();
    for item in page.iter() {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        // a candidate not due (`freeze_due`), told from the page the kernel answers with whole
        // objects, is passed over without reading it again
        if item.get("parts").is_some() && !freeze_due(item, now) {
            continue;
        }
        if last.is_some() && budget.spent(host) {
            stopped = true;
            break;
        }
        // the mail before this one: where a call goes on when the kernel is busy at this one
        let before = last.replace(id.to_string());
        let sv = host.get_as_system(id)?;
        if is_frozen(&sv)
            || !refs(&sv, "carrier").is_empty()
            || part(&sv, MAIL).is_none()
            || !freeze_due(&sv, now)
        {
            continue;
        }
        // an uncut mail freezes when the cutting drone's last report comes in
        if crate::uncut::is_uncut(&sv) {
            skipped += 1;
            uncut += 1;
            continue;
        }
        // the caller manages the mail's mailbox: reading the mail is not needed (the profile
        // `mailboxAdmin` reads no mails; the module freezes as its carrier, and the answer names a
        // mail only to a caller who reads it)
        let may = manages_mail(host, id, &sv, &mut writable)?;
        // `may` says no for a write-protected mailbox or mail as well (kernel 0.13.0-beta.7):
        // counted as protected, not as not writable
        if !may
            && (crate::protect::protected_by(&sv).is_some()
                || one_ref(&sv, "mailbox")
                    .ok()
                    .flatten()
                    .is_some_and(|mb| crate::protect::write_protected(host, &mb)))
        {
            skipped += 1;
            protected += 1;
            continue;
        }
        if !may || room_of_mail(host, &sv).is_none() {
            skipped += 1;
            not_writable += 1;
            continue;
        }
        // a write-protected mail (`protectedBy`) is skipped: neither frozen nor given its archive
        // order until the protection is lifted
        if crate::protect::protected_by(&sv).is_some() {
            skipped += 1;
            protected += 1;
            continue;
        }
        // a mail in a room the carrier may not freeze in is skipped, not the whole page (asked
        // on the mail's type: the order types still attached never freeze)
        if !host.may_as_system(id, crate::freeze::FREEZE_MAIL)? {
            skipped += 1;
            cannot += 1;
            continue;
        }
        // a mail whose work hangs (its send or archive order, a TNEF attachment, its re-check)
        // waits for it; one whose archive PDF is wanted and not made gets its archive order
        // instead of the freeze
        let freeze = match crate::inbox::settle_for_freeze(host, id, &sv)? {
            crate::inbox::Ready::Skip => {
                waiting += 1;
                continue;
            }
            crate::inbox::Ready::Order(o) => {
                match write(o)? {
                    Written::Done => archive_orders += 1,
                    Written::Refused(e) if crate::protect::is_protected(&e) => {
                        skipped += 1;
                        protected += 1;
                    }
                    Written::Refused(e) => {
                        refused(id, &e, &mut first);
                        skipped += 1;
                        cannot += 1;
                    }
                    Written::Busy(e) => match before {
                        Some(b) => {
                            last = Some(b);
                            stopped = true;
                            break;
                        }
                        None => return Err(e),
                    },
                }
                continue;
            }
            crate::inbox::Ready::Freeze(f) => f,
        };
        let mut ops: Vec<Value> = vec![];
        let (mut del, mut fail) = (0, 0);
        let deposits: Vec<(String, Value)> = refs(&sv, "deposit")
            .into_iter()
            .filter_map(|d| host.get_as_system(&d).ok().map(|v| (d, v)))
            .collect();
        // a deposit a live reference of another module points at is not deleted (the kernel would
        // refuse the mail's transaction at its end): it stays and freezes with the mail
        let unused: Vec<String> = deposits
            .iter()
            .filter(|(_, dv)| {
                matches!(
                    part(dv, crate::DEPOSIT)
                        .and_then(|a| a.get("depositStatus"))
                        .and_then(Value::as_str),
                    Some("preview" | "confirmed")
                )
            })
            .map(|(d, _)| d.clone())
            .collect();
        // asked in a dry run as well (it only reads), so the probe answers as the run would
        let (held, unanswered) = crate::release::split(&crate::release::blocked(host, &unused)?);
        // a deposit the kernel could not answer for is no reference: the mail is passed over
        if let Some((d, e)) = unanswered {
            eprintln!("mail: freezeStock passed over {id}: cannot tell what points at {d}");
            refused(id, &e, &mut first);
            skipped += 1;
            cannot += 1;
            continue;
        }
        let mut keep = 0;
        for (d, dv) in deposits {
            let st = part(&dv, crate::DEPOSIT)
                .and_then(|a| a.get("depositStatus"))
                .and_then(Value::as_str);
            match st {
                Some("preview" | "confirmed") if held.contains(&d) => {
                    keep += 1;
                }
                Some("preview" | "confirmed") => {
                    ops.push(json!({ "op": "delete", "id": d }));
                    del += 1;
                }
                Some("queued") => {
                    // an append begun and never reported may lie in the folder: unclear, not failed
                    let begun = part(&dv, crate::DEPOSIT)
                        .and_then(|a| a.get("begun"))
                        .is_some_and(Value::is_object);
                    let st = if begun { "unclear" } else { "failed" };
                    ops.push(json!({ "op": "update", "id": d, "types": { crate::DEPOSIT: { "depositStatus": st, "retryAfter": null } } }));
                    if work::lies_in(&dv, &deposit_room) {
                        ops.push(json!({ "op": "remove", "id": d, "room": deposit_room }));
                    }
                    fail += 1;
                }
                _ => {}
            }
        }
        ops.extend(freeze);
        match write(ops)? {
            Written::Done => {
                frozen += 1;
                deleted += del;
                failed += fail;
                kept += keep;
            }
            // held open by a part (`_freezable` false): passed over, as the filter did
            Written::Refused(e) if not_freezable(&e) => {}
            // a part lies in a protected area by a placement of its own: the freeze of the whole
            // is refused (kernel 0.13.0-beta.7); the mail waits for the protection to go
            Written::Refused(e) if crate::protect::is_protected(&e) => {
                skipped += 1;
                protected += 1;
            }
            Written::Refused(e) => {
                refused(id, &e, &mut first);
                skipped += 1;
                cannot += 1;
            }
            // the kernel has no room for a transaction now: the call ends before this mail
            Written::Busy(e) => match before {
                Some(b) => {
                    last = Some(b);
                    stopped = true;
                    break;
                }
                None => return Err(e),
            },
        }
    }
    let next = if stopped { last } else { next };
    Ok(json!({
        "frozen": frozen,
        "waiting": waiting,
        "archiveOrders": archive_orders,
        "open": 0,
        "skipped": skipped,
        "skippedFor": { "notWritable": not_writable, "cannotFreeze": cannot, "waiting": uncut,
            "protected": protected },
        "deposits": { "deleted": deleted, "failed": failed, "referenced": kept },
        "firstFailure": first,
        "next": next,
        "dryRun": dry,
    }))
}

/// The answer of `freezeStock` (or its count) when there is nothing to look at: nothing done,
/// nothing left.
fn empty_page(dry: bool, count: bool) -> Value {
    if count {
        return json!({ "frozen": 0, "open": 0, "skipped": 0,
            "skippedFor": { "notWritable": 0, "cannotFreeze": 0 }, "byRoom": {}, "next": null,
            "dryRun": true, "count": true });
    }
    json!({ "frozen": 0, "waiting": 0, "archiveOrders": 0, "open": 0, "skipped": 0,
        "skippedFor": { "notWritable": 0, "cannotFreeze": 0, "waiting": 0, "protected": 0 },
        "deposits": { "deleted": 0, "failed": 0, "referenced": 0 }, "firstFailure": null,
        "next": null, "dryRun": dry })
}

/// How the write of one mail of `freezeStock` went.
enum Written {
    Done,
    /// refused by the kernel (or, in a dry run, by the carrier's rights): the error
    Refused(String),
    /// the kernel has no room for a transaction now (`tx::busy`): the error
    Busy(String),
}

fn bump(e: &mut Value, k: &str) {
    e[k] = json!(e[k].as_u64().unwrap_or(0) + 1);
}

/// `freezeStock {count: true, limit?, after?}`: counts what a run would do from the query page
/// alone (the mails with their references; a mail without them is read as the carrier): for each
/// set of rooms the mails lie in (work rooms and `mail-private` aside) and mailbox, whether the
/// caller may write that mailbox (as in a run; a mail without a mailbox is asked on its own: read
/// and write of the mail) and the carrier's freezing are asked once, at its first mail; each mail
/// is read in the caller's identity and counted under the rooms the caller sees it in. Mails whose
/// work still hangs (a TNEF order, an archive order) count as `frozen` (the count does not follow
/// their work); every folder freezes (`open` is always 0);
/// deposits are not counted. Answers `{frozen, open, skipped, skippedFor, byRoom: {<rooms>: {frozen,
/// open, skipped}}, next, dryRun: true, count: true}`; a mail the caller does not read, or whose
/// rooms it sees none of, is counted under `others` (`none` for mails in work rooms only), so no
/// room is named that the caller would not see at a mail. A mail gone meanwhile counts as not
/// writable under `others`.
fn count_stock(host: &dyn Host, limit: usize, after: Option<String>) -> Result<Value, String> {
    // with their references: the mailbox of each mail decides, as in a run
    let mut q = json!({ "where": STOCK_WHERE, "limit": limit.min(COUNT_MAX), "references": true });
    let mut writable: Map<String, Value> = Map::new();
    if let Some(a) = &after {
        q["after"] = json!(a);
    }
    let budget = work::Budget::start(host);
    let (page, next) = crate::import::items(&host.query_as_system(MAIL, &q)?);
    let now = host.now();
    let mut aside = work::work_ids(host);
    if let Ok(p) = work::room_id(host, work::PRIVATE_ROOM) {
        aside.push(p);
    }
    let mut rights: Map<String, Value> = Map::new();
    let (mut frozen, mut skipped, mut not_writable, mut cannot) = (0, 0, 0, 0);
    let mut by_room: Map<String, Value> = Map::new();
    let mut last: Option<String> = None;
    let mut stopped = false;
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        // every mail costs at least a read in the caller's identity: only while the budget lasts
        if last.is_some() && budget.spent(host) {
            stopped = true;
            break;
        }
        last = Some(id.to_string());
        // the kernel's query answers whole objects; an item without them is read; a mail gone
        // meanwhile counts as not writable, as in a run
        let read;
        let item = if item.get("parts").is_some() && item.get("rooms").is_some() {
            item
        } else {
            match host.get_as_system(id) {
                Ok(v) => {
                    read = v;
                    &read
                }
                Err(_) => {
                    let entry = by_room
                        .entry("others".to_string())
                        .or_insert_with(|| json!({ "frozen": 0, "open": 0, "skipped": 0 }));
                    skipped += 1;
                    not_writable += 1;
                    bump(entry, "skipped");
                    continue;
                }
            }
        };
        // a candidate not due is not counted (`freeze_due`)
        if !freeze_due(item, now) {
            continue;
        }
        let mut rooms: Vec<String> = work::rooms_of(item)
            .into_iter()
            .filter(|r| !aside.contains(r))
            .collect();
        rooms.sort();
        let set = rooms.join(",");
        // a mail lying in work rooms only has no room of its own: skipped, as a run does
        if rooms.is_empty() {
            let entry = by_room
                .entry("none".to_string())
                .or_insert_with(|| json!({ "frozen": 0, "open": 0, "skipped": 0 }));
            skipped += 1;
            not_writable += 1;
            bump(entry, "skipped");
            continue;
        }
        // the mailbox of the mail, from the page's references (or read as the carrier when the
        // kernel brings none); gone meanwhile: counted as not writable
        let read_refs;
        let with_refs = if item.get("references").is_some() {
            item
        } else {
            match host.get_as_system(id) {
                Ok(v) => {
                    read_refs = v;
                    &read_refs
                }
                Err(_) => {
                    let entry = by_room
                        .entry("others".to_string())
                        .or_insert_with(|| json!({ "frozen": 0, "open": 0, "skipped": 0 }));
                    skipped += 1;
                    not_writable += 1;
                    bump(entry, "skipped");
                    continue;
                }
            }
        };
        // asked once per set of rooms and mailbox; a mail without a mailbox on its own
        let key = match one_ref(with_refs, "mailbox") {
            Ok(Some(mb)) => format!("{set}|{mb}"),
            _ => format!("{set}|mail:{id}"),
        };
        if !rights.contains_key(&key) {
            // whether it freezes is decided by its mailbox, as in a run
            let may = manages_mail(host, id, with_refs, &mut writable)?;
            let freezes = host.may_as_system(id, FREEZE_MAIL)?;
            rights.insert(key.clone(), json!([may, freezes]));
        }
        // the rooms are named as the caller sees the mail: the kernel's read in its identity names
        // only the rooms it may read; a mail it does not read (or one whose rooms it sees none of)
        // counts under `others`
        let seen = host.get(id).ok().map(|v| {
            let mut r: Vec<String> = work::rooms_of(&v)
                .into_iter()
                .filter(|r| !aside.contains(r))
                .collect();
            r.sort();
            r.join(",")
        });
        let entry = by_room
            .entry(match seen {
                Some(r) if !r.is_empty() => r,
                _ => "others".into(),
            })
            .or_insert_with(|| json!({ "frozen": 0, "open": 0, "skipped": 0 }));
        let (may, freezes) = (
            rights[&key][0].as_bool() == Some(true),
            rights[&key][1].as_bool() == Some(true),
        );
        if !may {
            skipped += 1;
            not_writable += 1;
            bump(entry, "skipped");
            continue;
        }
        if !matches!(mail_attr(item, "sendStatus"), None | Some("sent")) {
            continue;
        }
        if !freezes {
            skipped += 1;
            cannot += 1;
            bump(entry, "skipped");
            continue;
        }
        frozen += 1;
        bump(entry, "frozen");
    }
    let next = if stopped { last } else { next };
    Ok(json!({
        "frozen": frozen,
        "open": 0,
        "skipped": skipped,
        "skippedFor": { "notWritable": not_writable, "cannotFreeze": cannot },
        "byRoom": by_room,
        "next": next,
        "dryRun": true,
        "count": true,
    }))
}
