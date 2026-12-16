//! Freezing: a received mail is frozen in the order of `import`, a sent one when the drone reports
//! it sent, a mail that waited for the TNEF worker when the last of its TNEF attachments is
//! reported, and mails stored by earlier versions by `freezeStock`. Only the top mail (no
//! `carrier`) is named; its attachments, nested mails and deposit are parts and freeze with it.
//! Freezing is always written as the carrier `system`, in the same operation as the change that
//! causes it (the kernel freezes at the end of the order).
//!
//! * The folder comes first: a mail delivered in `Trash` or `Drafts` (compared without case and
//!   surrounding space) never freezes and never waits for TNEF. Every other folder, also an empty
//!   or unknown one, freezes (`Junk` too).
//! * A received mail with a TNEF attachment that the worker has not finished (`needsTnef`) waits:
//!   `waitsFor = "tnef"`, its waiting attachments lie in `mail-work/tnef`, and it freezes with the
//!   worker's last report.
//! * With the freeze, a top mail with its original gets an archive task (`mail:ArchiveTask`) when it
//!   has no archive PDF yet, or only one stored by an earlier version while it waited for TNEF.

use serde_json::{Map, Value, json};

use crate::import::part;
use crate::work::{self, WORK_ARCHIVE, WORK_TNEF};
use crate::{ARCHIVE_TASK, DOCUMENT, Host, LINK_TASK_SOURCE, MAIL, MAILBOX, error};

/// Folders whose mails never freeze, lower case.
pub const OPEN_FOLDERS: [&str; 2] = ["trash", "drafts"];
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

/// Whether a mail in `folder` stays open for good (`Trash`, `Drafts`).
pub fn folder_stays_open(folder: Option<&str>) -> bool {
    folder
        .map(|f| f.trim().to_ascii_lowercase())
        .is_some_and(|f| OPEN_FOLDERS.contains(&f.as_str()))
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

/// Whether a top mail gets an archive task when it freezes: it has its original (`contentHash`
/// and content), is not a mail of a mailing (`prerendered`), has no task, and has no archive PDF,
/// or only one stored by an earlier version (`archivePdf`) while it `waited` for TNEF parts the
/// old PDF does not know.
pub fn needs_task(view: &Value, waited: bool) -> bool {
    let a = part(view, MAIL).cloned().unwrap_or_default();
    // `contentHash` belongs to the document part (`dms:Document`), as the kernel's view shows it
    let hash = |t: &str| {
        part(view, t)
            .and_then(|p| p.get("contentHash"))
            .and_then(Value::as_str)
            .is_some()
    };
    let original =
        (hash(MAIL) || hash(DOCUMENT)) && view.get("content").is_some_and(Value::is_object);
    let prerendered = a.get("prerendered").and_then(Value::as_bool) == Some(true);
    original
        && !prerendered
        && refs(view, "carrier").is_empty()
        && refs(view, "archiveTask").is_empty()
        && refs(view, "archiveCopies").is_empty()
        && (refs(view, "archivePdf").is_empty() || waited)
}

/// The operations that create an archive task `r` for `mail` in `room` and put it into the work
/// room of the archiving worker.
pub fn task_create(host: &dyn Host, mail: &str, room: &str, r: &str) -> Result<Vec<Value>, String> {
    let archive = work::room_id(host, WORK_ARCHIVE)?;
    Ok(vec![
        json!({ "op": "create", "ref": r, "room": room, "types": { ARCHIVE_TASK: { "status": "open" } } }),
        json!({ "op": "link", "reference": LINK_TASK_SOURCE, "from": r, "to": mail }),
        json!({ "op": "place", "id": r, "room": archive }),
    ])
}

/// `task_create` for a stored mail when `needs_task` says so (nothing otherwise).
pub fn task_ops(
    host: &dyn Host,
    mail: &str,
    view: &Value,
    waited: bool,
    r: &str,
) -> Result<Vec<Value>, String> {
    if !needs_task(view, waited) {
        return Ok(vec![]);
    }
    let room = room_of_mail(host, view).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the mail has no room",
            json!({ "id": mail, "hint": "give the id of a mail in a room of the module" }),
        )
    })?;
    task_create(host, mail, &room, r)
}

/// The operation that ends the link of a mail to its letterhead, when it has one. A frozen mail
/// would hold the link for good, and the letterhead could then never be deleted; the mail keeps
/// the name `send` recorded in `letterheadName`.
pub fn letterhead_ops(mail: &str, view: &Value) -> Vec<Value> {
    if refs(view, "letterhead").is_empty() {
        return vec![];
    }
    vec![
        json!({ "op": "unlink", "id": mail, "end": "letterhead", "reference": crate::LINK_LETTERHEAD }),
    ]
}

/// The operation that freezes a top mail with its parts.
pub fn freeze_op(mail: &str) -> Value {
    json!({ "op": "freeze", "id": mail })
}

/// The operations that end the waiting of a top mail and freeze it: `waitsFor` cleared, an
/// archive task when one is needed (the mail waited when `waitsFor` was set), `freeze`.
pub fn end_wait_ops(host: &dyn Host, top: &str, view: &Value) -> Result<Vec<Value>, String> {
    let waited = mail_attr(view, "waitsFor").is_some();
    let mut ops = vec![];
    if waited {
        ops.push(json!({ "op": "update", "id": top, "types": { MAIL: { "waitsFor": null } } }));
    }
    ops.extend(task_ops(host, top, view, waited, "task")?);
    ops.push(freeze_op(top));
    Ok(ops)
}

/// The operations that let a received top mail wait for the TNEF worker: `waitsFor` and its waiting
/// attachments placed in `mail-work/tnef` (those that lie there already are left).
pub fn wait_ops(
    host: &dyn Host,
    top: &str,
    view: &Value,
    waiting: &[(String, Value)],
) -> Result<Vec<Value>, String> {
    let tnef = work::room_id(host, WORK_TNEF)?;
    let mut ops = vec![];
    if mail_attr(view, "waitsFor") != Some(WAITS_TNEF) {
        ops.push(
            json!({ "op": "update", "id": top, "types": { MAIL: { "waitsFor": WAITS_TNEF } } }),
        );
    }
    for (a, av) in waiting {
        if !work::lies_in(av, &tnef) {
            ops.push(json!({ "op": "place", "id": a, "room": tnef }));
        }
    }
    Ok(ops)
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
/// The candidates of `freezeStock`: top mails with their original, received or sent, not frozen and
/// not waiting for TNEF parts (those freeze with the worker's report).
/// (the named filter `stockToFreeze`: `carrier.empty()` follows a reference, which a query of module
/// code may do only through a named filter alone)
pub const STOCK_WHERE: &str = "@stockToFreeze";
/// The parameters `freezeStock` knows.
const STOCK_PARAMS: [&str; 4] = ["limit", "after", "dryRun", "count"];
/// Mails `freezeStock` counts per call with `count: true`, and pages of mailboxes it reads for
/// their rooms: a count reads nothing per mail, so a call takes one query page.
pub const COUNT_MAX: usize = 500;
const COUNT_MAILBOX_PAGES: usize = 4;

fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

/// Whether the caller manages mailboxes: it may write one of the mailboxes it reads (looking at
/// up to `MAILBOX_CHECKS` of them).
fn manages_mailboxes(host: &dyn Host) -> Result<bool, String> {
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

/// `freezeStock {limit?, after?, dryRun?}`: freezes mails stored before freezing existed, in pages
/// of top mails ordered by id (`limit`, default 50, at most 100; a larger one counts as 100;
/// `after` the `next` of the previous answer). Candidates are received or sent mails with their
/// original that are not frozen and do not wait for TNEF parts. Per mail, in this order: deposits
/// in `preview` or `confirmed` are deleted, `queued` ones become `failed` (and leave the depositing
/// drone's work room); a received mail with a TNEF attachment the worker has not finished gets
/// `waitsFor` and waits (its attachments into `mail-work/tnef`), not frozen; a sent mail's
/// unfinished TNEF attachments become `skipped`; the archive task is made when needed; a link to a
/// letterhead is ended; the mail is frozen. Left alone: mails in `Trash` or `Drafts` (`open`), and mails the caller does not read,
/// whose mailbox it may not write, or whose room cannot be told, and mails in a room where the
/// module's carrier may not freeze (`skipped`, by reason in `skippedFor`). The caller must manage
/// a mailbox (`rights.denied` otherwise); everything is written as the carrier in one order. With
/// `dryRun: true` nothing is written and the counts say what a run would do. Unknown parameters
/// are `mail.bad_params`. Answers `{frozen, waiting, open, skipped, deposits: {deleted, failed},
/// next, dryRun}`; call again with `after` = `next` until `next` is null. Running it again
/// freezes nothing twice.
pub fn freeze_stock(host: &dyn Host, params: &Value) -> Result<Value, String> {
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
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::String(_)) => None,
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
        (COUNT_MAX, COUNT_MAX)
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
                    "leave it out for 50 (500 with count); more than 100 (500) counts as that",
                )
            })?
            .min(max as u64) as usize,
    };
    if !manages_mailboxes(host)? {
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
    let tnef_room = work::room_id(host, WORK_TNEF)?;
    let mut writable: Map<String, Value> = Map::new();
    let (mut frozen, mut waiting, mut open, mut skipped) = (0, 0, 0, 0);
    // why mails were skipped: not readable or their mailbox not writable by the caller, or in a
    // room where the module's carrier may not freeze
    let (mut not_writable, mut cannot) = (0, 0);
    let (mut deleted, mut failed) = (0, 0);
    let mut ops: Vec<Value> = vec![];
    for (n, item) in page.iter().enumerate() {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if last.is_some() && budget.spent(host) {
            stopped = true;
            break;
        }
        last = Some(id.to_string());
        let sv = host.get_as_system(id)?;
        if is_frozen(&sv) || !refs(&sv, "carrier").is_empty() || part(&sv, MAIL).is_none() {
            continue;
        }
        if host.get(id).is_err() {
            skipped += 1;
            not_writable += 1;
            continue;
        }
        let may = match refs(&sv, "mailbox").into_iter().next() {
            Some(mb) => match writable.get(&mb) {
                Some(v) => v.as_bool() == Some(true),
                None => {
                    let m = host.may(&mb, &format!("write@{MAILBOX}"))?;
                    writable.insert(mb, json!(m));
                    m
                }
            },
            None => host.may(id, &format!("write@{MAIL}"))?,
        };
        if !may || room_of_mail(host, &sv).is_none() {
            skipped += 1;
            not_writable += 1;
            continue;
        }
        // a localized drafts or trash folder that `prepareStock` did not rename (a spelling its
        // filter does not name) stays open as well
        if folder_stays_open(mail_attr(&sv, "folder"))
            || mail_attr(&sv, "folder").and_then(known_folder).is_some()
        {
            open += 1;
            continue;
        }
        let status = mail_attr(&sv, "sendStatus");
        if !matches!(status, None | Some("sent")) {
            continue;
        }
        // a mail in a room the carrier may not freeze in is skipped, not the whole page
        if !host.may_as_system(id, "freeze")? {
            skipped += 1;
            cannot += 1;
            continue;
        }
        for d in refs(&sv, "deposit") {
            let Ok(dv) = host.get_as_system(&d) else {
                continue;
            };
            let st = part(&dv, crate::DEPOSIT)
                .and_then(|a| a.get("depositStatus"))
                .and_then(Value::as_str);
            match st {
                Some("preview" | "confirmed") => {
                    ops.push(json!({ "op": "delete", "id": d }));
                    deleted += 1;
                }
                Some("queued") => {
                    ops.push(json!({ "op": "update", "id": d, "types": { crate::DEPOSIT: { "depositStatus": "failed", "retryAfter": null } } }));
                    if work::lies_in(&dv, &deposit_room) {
                        ops.push(json!({ "op": "remove", "id": d, "room": deposit_room }));
                    }
                    failed += 1;
                }
                _ => {}
            }
        }
        let unfinished = waiting_tnef(host, id)?;
        if status.is_none() && !unfinished.is_empty() {
            ops.extend(wait_ops(host, id, &sv, &unfinished)?);
            waiting += 1;
            continue;
        }
        for (a, av) in &unfinished {
            ops.push(json!({ "op": "update", "id": a, "types": { crate::ATTACHMENT: { "tnefStatus": "skipped", "tnefNote": crate::send::SENT_TNEF_NOTE, "tnefRetryAfter": null } } }));
            if work::lies_in(av, &tnef_room) {
                ops.push(json!({ "op": "remove", "id": a, "room": tnef_room }));
            }
        }
        ops.extend(task_ops(host, id, &sv, false, &format!("task{n}"))?);
        // a mail sent by an earlier version may still point to its letterhead
        ops.extend(letterhead_ops(id, &sv));
        ops.push(freeze_op(id));
        frozen += 1;
    }
    if !dry && !ops.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    }
    let next = if stopped { last } else { next };
    Ok(json!({
        "frozen": frozen,
        "waiting": waiting,
        "open": open,
        "skipped": skipped,
        "skippedFor": { "notWritable": not_writable, "cannotFreeze": cannot },
        "deposits": { "deleted": deleted, "failed": failed },
        "next": next,
        "dryRun": dry,
    }))
}

fn bump(e: &mut Value, k: &str) {
    e[k] = json!(e[k].as_u64().unwrap_or(0) + 1);
}

/// The rooms of the mailboxes, each with its mailbox, read as the carrier (at most
/// `COUNT_MAILBOX_PAGES` pages of 500).
fn mailbox_rooms(host: &dyn Host) -> Result<(Map<String, Value>, bool), String> {
    let mut rooms = Map::new();
    let mut after: Option<String> = None;
    for _ in 0..COUNT_MAILBOX_PAGES {
        let mut q = json!({ "limit": 500, "references": true });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let (page, next) = crate::import::items(&host.query_as_system(MAILBOX, &q)?);
        for m in page {
            if let Some(id) = m.get("id").and_then(Value::as_str) {
                for r in refs(&m, "room") {
                    rooms.insert(r, json!(id));
                }
            }
        }
        match next {
            Some(n) => after = Some(n),
            None => return Ok((rooms, true)),
        }
    }
    Ok((rooms, false))
}

/// `freezeStock {count: true, limit?, after?}`: counts what a run would do from the query page
/// alone, without reading a mail: its mailbox is the one whose room it lies in, the rights are
/// checked once per mailbox and once per set of rooms. Mails waiting for TNEF parts count as
/// `frozen` (a run would let them wait); deposits are not counted. A mail in a room of no
/// mailbox (`none`: of a mailbox past the first 2000, with `allMailboxes: false`, or of a mailbox
/// connection only in `mail-private`) needs `write` on the mail itself. Answers `{frozen, open,
/// skipped, skippedFor, byMailbox: {<mailbox or "none">: {frozen, open, skipped}}, allMailboxes,
/// next, dryRun: true, count: true}`.
fn count_stock(host: &dyn Host, limit: usize, after: Option<String>) -> Result<Value, String> {
    let mut q = json!({ "where": STOCK_WHERE, "limit": limit.min(COUNT_MAX) });
    if let Some(a) = &after {
        q["after"] = json!(a);
    }
    let budget = work::Budget::start(host);
    let (page, next) = crate::import::items(&host.query_as_system(MAIL, &q)?);
    let (rooms, all_mailboxes) = mailbox_rooms(host)?;
    let private = work::room_id(host, work::PRIVATE_ROOM).ok();
    let work_rooms = work::work_ids(host);
    let (mut writable, mut by_rooms) = (Map::new(), Map::new());
    let (mut frozen, mut open, mut skipped, mut not_writable, mut cannot) = (0, 0, 0, 0, 0);
    let mut by_mailbox: Map<String, Value> = Map::new();
    let mut last: Option<String> = None;
    let mut stopped = false;
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if last.is_some() && budget.spent(host) {
            stopped = true;
            break;
        }
        last = Some(id.to_string());
        // the kernel's query answers whole objects; an item without them is read
        let read;
        let item = if item.get("parts").is_some() && item.get("rooms").is_some() {
            item
        } else {
            read = host.get_as_system(id)?;
            &read
        };
        // a mail lying in work rooms only has no room of its own: skipped, as a run does
        let item_rooms: Vec<String> = work::rooms_of(item)
            .into_iter()
            .filter(|r| !work_rooms.contains(r))
            .collect();
        let mailbox = item_rooms
            .iter()
            .filter(|r| Some(r.as_str()) != private.as_deref())
            .find_map(|r| rooms.get(r).and_then(Value::as_str).map(String::from));
        let key = mailbox.clone().unwrap_or_else(|| "none".into());
        let entry = by_mailbox
            .entry(key)
            .or_insert_with(|| json!({ "frozen": 0, "open": 0, "skipped": 0 }));
        // the caller's reading and the carrier's freezing follow the rooms: once per set of rooms
        let mut set = item_rooms.clone();
        set.sort();
        let set = set.join(",");
        if !by_rooms.contains_key(&set) {
            let reads = host.get(id).is_ok();
            let freezes = host.may_as_system(id, "freeze")?;
            by_rooms.insert(set.clone(), json!([reads, freezes]));
        }
        let (reads, freezes) = (
            by_rooms[&set][0].as_bool() == Some(true),
            by_rooms[&set][1].as_bool() == Some(true),
        );
        let may = match &mailbox {
            Some(mb) => match writable.get(mb) {
                Some(v) => v == &json!(true),
                None => {
                    let m = host.may(mb, &format!("write@{MAILBOX}"))?;
                    writable.insert(mb.clone(), json!(m));
                    m
                }
            },
            None => host.may(id, &format!("write@{MAIL}"))?,
        };
        if !reads || !may || item_rooms.is_empty() {
            skipped += 1;
            not_writable += 1;
            bump(entry, "skipped");
            continue;
        }
        if folder_stays_open(mail_attr(item, "folder"))
            || mail_attr(item, "folder").and_then(known_folder).is_some()
        {
            open += 1;
            bump(entry, "open");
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
        "open": open,
        "skipped": skipped,
        "skippedFor": { "notWritable": not_writable, "cannotFreeze": cannot },
        "byMailbox": by_mailbox,
        "allMailboxes": all_mailboxes,
        "next": next,
        "dryRun": true,
        "count": true,
    }))
}
