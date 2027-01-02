//! The one-time re-check of mails read from a stripped copy (the original without the bodies of
//! its large parts, which earlier importers sent with the large parts uploaded separately): the
//! cutting drone reads the real original once and reports whether that gives what was stored.
//!
//! An open mail carries the order `mail:RecheckOrder` (attached by `import`, or by the phase
//! `recheck` of `prepareStock` for an open mail of earlier versions) and freezes after it. A frozen
//! mail takes no new part, so its re-check is an object of its own, `mail:Recheck`, beside the mail:
//! it points to the mail (`mail`, the datum end at the re-check) and lies in the mail's rooms; the
//! phase `recheck` of `prepareStock` makes it, or the first `recheckJob` on the frozen mail.
//!
//! * `recheckJob {id}` hands out the job: the mail's original and what was stored of it.
//! * `recheckMail {id, sha256, idempotencyKey, key?, matches}` takes the drone's report (idempotent
//!   on `idempotencyKey` for a re-check object; `key`, the mail key the drone read, is information
//!   only): `matches` closes the re-check; a difference stores the same original again as a new
//!   uncut mail (as `import` stores one for the cutting drone) that `replaces` the old one.
//! * Failed attempts the drone reports to the kernel (`fail` on `mail:RecheckOrder` or
//!   `mail:Recheck`), which counts them.
//!
//! Every write is the module's own, as carrier `system`, after checking that the caller may write
//! the re-check (profile `cutter`, which holds that right only to lock it); each report expects
//! the re-check unchanged since it was read.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};

use crate::freeze::refs;
use crate::import::part;
use crate::inbox::RECHECK_ORDER;
use crate::stored::{self, Stored};
use crate::uncut::{Uncut, uncut_ops};
use crate::{
    DOCUMENT, Host, LINK_RECHECK_MAIL, LINK_RECHECK_REPLACEMENT, LINK_REPLACES, MAIL, RECHECK,
    TEXT_HTML, TEXT_TXT, clean, error,
};

/// The name of the job `recheckJob` hands out.
pub const WORKER: &str = "mail-recheck";

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

fn str_param(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn attr<'a>(view: &'a Value, k: &str) -> Option<&'a Value> {
    part(view, RECHECK).and_then(|a| a.get(k))
}

fn attr_str<'a>(view: &'a Value, k: &str) -> Option<&'a str> {
    attr(view, k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn sha_of(view: &Value) -> Option<String> {
    view.get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

/// The operations that create an open re-check `r` for `mail` (an id, or the local name of a mail
/// created in the same order) in `room`, placed in `also` as well.
pub fn create_ops(mail: &str, room: &str, also: Option<&str>, r: &str) -> Vec<Value> {
    let mut ops = vec![
        json!({ "op": "create", "ref": r, "room": room, "types": { RECHECK: { "status": "open" } } }),
        json!({ "op": "link", "reference": LINK_RECHECK_MAIL, "from": r, "to": mail }),
    ];
    if let Some(a) = also.filter(|a| *a != room) {
        ops.push(json!({ "op": "place", "id": r, "room": a }));
    }
    ops
}

/// The rooms a re-check of a stored mail lies in: the room new objects of the mail are created in
/// (`mail-private` for a mail of a mailbox connection, else the mail's room), and the room of its
/// mailbox when that differs.
fn rooms_for(host: &dyn Host, view: &Value) -> Option<(String, Option<String>)> {
    let create = crate::freeze::room_of_mail(host, view)?;
    let work = crate::work::work_ids(host);
    let also = crate::work::home_room(host, view).filter(|h| *h != create && !work.contains(h));
    Some((create, also))
}

/// Whether a mail of the scan of the phase `recheck` (`@recheckScan`, all top mails) may need a
/// re-check, told from what the page names of it: an original over the size module code reads
/// (`import::MAX_ORIGINAL`, the condition of `recheckStock`), not sent (no `sendStatus`), no part
/// and no replacement of another, no re-check yet (frozen: the reference `recheck`; open: the part
/// `mail:RecheckOrder`) and not uncut (those cost nothing to pass over,
/// so the scan reads on past them). A mail whose size the page does not name counts as one (its
/// view is read and judged again); a mail without an original never does.
pub(crate) fn scan_candidate(item: &Value) -> bool {
    if !refs(item, "recheck").is_empty()
        || (item.get("parts").is_some() && crate::uncut::is_uncut(item))
        || part(item, RECHECK_ORDER).is_some()
    {
        return false;
    }
    if let Some(c) = item.get("content") {
        if c.is_null() {
            return false;
        }
        if let Some(n) = c.get("size").and_then(Value::as_u64)
            && n <= crate::import::MAX_ORIGINAL as u64
        {
            return false;
        }
    }
    if crate::freeze::mail_attr(item, "sendStatus").is_some() {
        return false;
    }
    refs(item, "carrier").is_empty() && refs(item, "replaces").is_empty()
}

/// Phase `recheck` of `prepareStock`: the operations that give a stored mail its open re-check
/// (`r` its local name), or none when the mail needs none: it has a re-check already, is a nested
/// mail, waits for the cutting drone, or replaces another mail.
pub fn stock_ops(
    host: &dyn Host,
    id: &str,
    view: &Value,
    r: &str,
) -> Result<Option<Vec<Value>>, String> {
    if !refs(view, "recheck").is_empty()
        || !refs(view, "carrier").is_empty()
        || !refs(view, "replaces").is_empty()
        || crate::uncut::is_uncut(view)
    {
        return Ok(None);
    }
    // an open mail gets the order instead (it freezes after its re-check)
    if !crate::freeze::is_frozen(view) {
        if part(view, RECHECK_ORDER).is_some() {
            return Ok(None);
        }
        return Ok(Some(vec![crate::inbox::order_op(host, id, RECHECK_ORDER)]));
    }
    let (room, also) = rooms_for(host, view).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the mail has no room",
            json!({ "id": id, "hint": "report this to the operator of the instance" }),
        )
    })?;
    Ok(Some(create_ops(id, &room, also.as_deref(), r)))
}

/// A re-check with its mail, read as the carrier: a `mail:Recheck` of a frozen mail, or (`order`)
/// an open mail carrying `mail:RecheckOrder` (then `id` is the mail).
struct Check {
    id: String,
    view: Value,
    mail: String,
    mail_view: Value,
    order: bool,
}

fn not_waiting(id: &str) -> String {
    error(
        "mail.not_waiting",
        "no re-check waits for this report",
        json!({ "id": id, "hint": "nothing to report: the re-check is done, or it was never handed out" }),
    )
}

fn id_param(params: &Value) -> Result<String, String> {
    str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the re-check) is required",
            "give the id of a mail:Recheck from readyToRecheck",
        )
    })
}

/// The re-check `id` with its mail, after checking that the caller may write it (the cutting
/// drone, which locks it by that right; `mail.not_cutter`). Read as the carrier, so the answer
/// does not depend on what the caller reads; `mail.not_waiting` when it is no re-check.
fn check_of(host: &dyn Host, id: &str) -> Result<Check, String> {
    let view = host.get_as_system(id).map_err(|_| not_waiting(id))?;
    if part(&view, MAIL).is_some() && part(&view, RECHECK_ORDER).is_some() {
        if !host.may(id, &format!("write@{RECHECK_ORDER}"))? {
            return Err(refused(host, id, RECHECK_ORDER));
        }
        return Ok(Check {
            id: id.to_string(),
            view: view.clone(),
            mail: id.to_string(),
            mail_view: view,
            order: true,
        });
    }
    if part(&view, RECHECK).is_none() {
        return Err(not_waiting(id));
    }
    if !host.may(id, &format!("write@{RECHECK}"))? {
        return Err(refused(host, id, RECHECK));
    }
    let mail = refs(&view, "mail")
        .into_iter()
        .next()
        .ok_or_else(|| not_waiting(id))?;
    let mail_view = host.get_as_system(&mail).map_err(|_| not_waiting(id))?;
    Ok(Check {
        id: id.to_string(),
        view,
        mail,
        mail_view,
        order: false,
    })
}

/// `not_cutter`, or the kernel's `room.protected` when a room of `id` is protected against writing
/// (`protect::refusal`; `type_` the type the write was asked for).
fn refused(host: &dyn Host, id: &str, type_: &str) -> String {
    crate::protect::or_refused(host, id, &format!("write@{type_}"), not_cutter(id))
}

fn not_cutter(id: &str) -> String {
    error(
        "mail.not_cutter",
        "the re-check does not wait for a report from you",
        json!({ "id": id, "hint": "report only re-checks taken from readyToRecheck or needsRecheckStock, as the cutting drone" }),
    )
}

/// The re-check of a frozen mail `id` that has none yet: made open as the carrier (as the run
/// `recheck` of `prepareStock` makes them), for a caller who may lock re-checks at the mail.
fn make_stock(host: &dyn Host, id: &str) -> Result<Option<String>, String> {
    let Ok(view) = host.get_as_system(id) else {
        return Ok(None);
    };
    if part(&view, MAIL).is_none() || !crate::freeze::is_frozen(&view) {
        return Ok(None);
    }
    if let Some(r) = refs(&view, "recheck").into_iter().next() {
        return Ok(Some(r));
    }
    if !host.may(id, &format!("write@{RECHECK}"))? {
        return Err(refused(host, id, RECHECK));
    }
    let Some(ops) = stock_ops(host, id, &view, "rc")? else {
        return Ok(None);
    };
    Ok(host
        .order_as_system(&Value::Array(ops))?
        .get("rc")
        .and_then(Value::as_str)
        .map(String::from))
}

fn status(view: &Value) -> &str {
    part(view, RECHECK)
        .and_then(|a| a.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("open")
}

/// Only an open re-check takes a job or a new report: a failed one is `mail.recheck_failed`, a
/// done one `mail.not_waiting`.
fn open(c: &Check) -> Result<(), String> {
    match status(&c.view) {
        "open" => Ok(()),
        "failed" => Err(error(
            "mail.recheck_failed",
            "the re-check of this mail has failed for good",
            json!({ "id": c.id, "hint": "nothing more to report on it" }),
        )),
        _ => Err(not_waiting(&c.id)),
    }
}

/// A non-empty text attribute of a mail, from its own part or its document part.
fn mail_value(view: &Value, k: &str) -> Option<String> {
    part(view, MAIL)
        .and_then(|a| a.get(k))
        .or_else(|| part(view, DOCUMENT).and_then(|a| a.get(k)))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// What was stored of the mail, for the drone to compare with its own reading, in the form of
/// `mail_read::stored::Stored`, which the drone builds from the original with the same crate:
/// `contentHash`, `messageId`, `subject`, `from`, `to`, `sentAt` (UTC) as stored, `attachments`
/// (the mail's own attachments as the import made them: nested mails and the parts unpacked from
/// a TNEF attachment later are not counted) and `texts` (`txt` and `html` as sha256 of the stored
/// texts). `null` for anything not stored, also an empty `to`: the drone does not compare it.
fn stored(host: &dyn Host, mail: &str, view: &Value) -> Value {
    let get = |k: &str| mail_value(view, k);
    let to: Vec<String> = part(view, MAIL)
        .and_then(|a| a.get("to"))
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let sent_at = get("sentAt").map(|s| match DateTime::parse_from_rfc3339(&s) {
        Ok(t) => stored::utc(t.with_timezone(&Utc)),
        Err(_) => s,
    });
    let text = |t: &str| {
        host.text_as_system(mail, t)
            .ok()
            .and_then(|s| stored::text_sha256(Some(&s)))
    };
    // the parts of a TNEF attachment are attachments of the mail too, but no reading of the
    // original gives them
    let attachments = refs(view, "attachments")
        .iter()
        .filter(|a| {
            host.get_as_system(a)
                .map(|v| refs(&v, "fromTnef").is_empty())
                .unwrap_or(true)
        })
        .count();
    Stored {
        content_hash: get("contentHash"),
        message_id: get("messageId"),
        subject: get("subject"),
        from: get("from"),
        to: (!to.is_empty()).then_some(to),
        sent_at,
        attachments,
        txt: text(TEXT_TXT),
        html: text(TEXT_HTML),
    }
    .to_json()
}

/// The limits the stored values of a mail were read with, for the drone to read the original
/// with the same ones: `"cut"` (`parse::Limits::CUT`) for a mail the cutting drone cut, `"module"`
/// (`parse::Limits::MODULE`) for one the module read itself (`import`, also from a stripped copy).
/// Nothing on a mail whose cut ended says that the drone cut it, so the stored objects decide: a
/// mail still waiting for its cut, or one with more objects (attachments, inline parts and nested
/// mails over all levels, without parts unpacked from a TNEF attachment later) or more nested
/// mails than the module's limits allow, was cut by the drone; any other the module could have
/// read, and both limits read it alike.
fn limits_of(host: &dyn Host, view: &Value) -> &'static str {
    if crate::uncut::is_uncut(view) {
        return LIMITS_CUT;
    }
    let (mut objects, mut nested) = (0usize, 0usize);
    let mut level: Vec<Value> = vec![view.clone()];
    for _ in 0..=crate::parse::MAX_LEVEL {
        let mut next = vec![];
        for v in &level {
            objects += refs(v, "attachments")
                .iter()
                .filter(|a| {
                    host.get_as_system(a)
                        .map(|av| refs(&av, "fromTnef").is_empty())
                        .unwrap_or(true)
                })
                .count();
            for e in refs(v, "embedded") {
                objects += 1;
                nested += 1;
                if let Ok(ev) = host.get_as_system(&e) {
                    next.push(ev);
                }
            }
        }
        if objects > crate::parse::MAX_OBJECTS || nested > crate::parse::MAX_EMBEDDED {
            return LIMITS_CUT;
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    LIMITS_MODULE
}

/// The value of `limits` in the task for the module's own limits.
pub const LIMITS_MODULE: &str = "module";
/// The value of `limits` in the task for the cutting drone's limits.
pub const LIMITS_CUT: &str = "cut";

/// `recheckJob {id}` (`id` the re-check) → `{worker: "mail-recheck", task: {id, mail, tries,
/// limits, stored}, inputs: [{name: "eml", object, sha256}]}`: `object` is the mail, `sha256` the
/// hash of its original, `limits` the limits the stored values were read with (`limits_of`). It
/// reads only.
pub fn recheck_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params)?;
    let c = match check_of(host, &id) {
        Ok(c) => c,
        Err(e) => match make_stock(host, &id)? {
            Some(r) => check_of(host, &r)?,
            None => return Err(e),
        },
    };
    let id = c.id.clone();
    open(&c)?;
    let sha = sha_of(&c.mail_view).ok_or_else(|| {
        error(
            "mail.no_content",
            "the mail has no original",
            json!({ "final": true, "id": id, "mail": c.mail, "hint": "report the attempt to the kernel with final" }),
        )
    })?;
    let task = json!({ "id": id, "mail": c.mail,
        "limits": limits_of(host, &c.mail_view), "stored": stored(host, &c.mail, &c.mail_view) });
    Ok(
        json!({ "worker": WORKER, "task": task, "inputs": [ { "name": "eml", "object": c.mail, "sha256": sha } ] }),
    )
}

/// The answer of `recheckMail` from the state of the re-check.
fn answer(id: &str, view: &Value) -> Value {
    json!({ "id": id, "status": status(view), "replacement": refs(view, "replacement").into_iter().next() })
}

/// The operations that store the original of `mail` again as a new uncut mail (local name `m`), as
/// `import` stores one the cutting drone has to cut: the same original (a ticket of the carrier),
/// file name, folder, flags, time of receipt and mailbox, in the mail's rooms, with
/// `mail:CutRecord`.
fn replacement_ops(host: &dyn Host, mail: &str, view: &Value) -> Result<Vec<Value>, String> {
    let ticket = host.content_ticket_as_system(mail)?;
    let create_room = crate::cut::create_room(host, mail, view)?;
    let home = crate::work::home_room(host, view);
    let also = home.clone().filter(|h| *h != create_room);
    let a = part(view, MAIL).cloned().unwrap_or_default();
    let s = |k: &str| {
        a.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    let filename = view
        .get("content")
        .and_then(|c| c.get("filename"))
        .and_then(Value::as_str)
        .and_then(clean::filename)
        .unwrap_or_else(|| "mail.eml".to_string());
    let flags: Vec<String> = a
        .get("flags")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let received_at = s("receivedAt")
        .and_then(|t| DateTime::parse_from_rfc3339(&t).ok())
        .map(|t| t.with_timezone(&Utc));
    let (folder, message_id) = (s("folder"), s("messageId"));
    let folder_use = s("folderUse");
    // the direction of the old mail when the importer gave it or the module wrote the mail; a
    // guessed one is guessed again (the cut of the new mail looks at its header)
    let (direction, by) = (s("direction"), s("directionBy"));
    let known = match (direction.as_deref(), by.as_deref()) {
        (Some(d), Some(b)) if b != crate::direction::BY_HEURISTIC => Some((d, b)),
        _ => None,
    };
    let mailbox = refs(view, "mailbox").into_iter().next();
    let mine = crate::direction::mine_at(host, mailbox.as_deref());
    let account = mailbox
        .as_ref()
        .and_then(|mb| host.get_as_system(mb).ok())
        .and_then(|v| {
            part(&v, crate::MAILBOX)
                .and_then(|a| a.get("account"))
                .and_then(Value::as_str)
                .map(String::from)
        });
    let mut ops = uncut_ops(
        host,
        &Uncut {
            create_room: &create_room,
            room: home.as_deref().unwrap_or(&create_room),
            also: also.as_deref(),
            mailbox: mailbox.as_deref(),
            system: true,
            ticket: &ticket,
            filename: &filename,
            folder: folder.as_deref(),
            folder_use: folder_use.as_deref(),
            direction: known,
            mine: &mine,
            flags: &flags,
            received_at,
            message_id: message_id.as_deref(),
        },
    )?;
    // a received mail like the one it replaces: where it came from (the re-check)
    ops.push(crate::inbox::imported_op(
        host,
        "m",
        "recheck",
        account.as_deref(),
        folder.as_deref(),
    ));
    Ok(ops)
}

/// `recheckMail {id, sha256, idempotencyKey, key?, matches}`: the drone's report on a re-check,
/// idempotent as `cutMail` is. `sha256` must be the hash of the mail's original
/// (`mail.content_changed` otherwise); `idempotencyKey` names the report and is kept as the
/// re-check's `lastKey`: a report with the `idempotencyKey` of the last one is answered again
/// (`repeated: true`) without a second effect. `key` is the mail key the drone read from the
/// original (`contentHash` of `mail_read::stored::Stored`); it is information only, compared with
/// the stored key in the answer (`keyMatches`), while `matches` stays the drone's verdict.
/// `matches: true` closes it (`matches`, `checkedAt`); `matches: false` makes it `differs` and
/// stores the original again as a new uncut mail that `replaces` the old one (`replacement`).
/// Answers `{id, status, replacement, keyMatches}` (`keyMatches` null without `key` or a stored
/// key).
pub fn recheck_mail(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params)?;
    let c = check_of(host, &id)?;
    let ikey = str_param(params, "idempotencyKey").ok_or_else(|| {
        bad(
            "idempotencyKey",
            "idempotencyKey (the key of the report) is required",
            "give a key that names the re-check, the original and the reading, the same when the report is sent again",
        )
    })?;
    let key_matches = match (
        str_param(params, "key"),
        mail_value(&c.mail_view, "contentHash"),
    ) {
        (Some(k), Some(s)) => json!(k == s),
        _ => Value::Null,
    };
    let matches = params
        .get("matches")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            bad(
                "matches",
                "matches (true or false) is required",
                "report whether the original gives what was stored",
            )
        })?;
    let sha = str_param(params, "sha256")
        .map(|s| s.to_ascii_lowercase())
        .ok_or_else(|| {
            bad(
                "sha256",
                "sha256 (of the original the drone read) is required",
                "give the sha256 from recheckJob",
            )
        })?;
    if c.order {
        return order_report(host, &c, &ikey, &sha, matches, key_matches);
    }
    // the same report again: the answer it got, nothing more
    if attr_str(&c.view, "lastKey") == Some(ikey.as_str()) {
        let mut a = answer(&id, &c.view);
        a["repeated"] = json!(true);
        a["keyMatches"] = key_matches;
        return Ok(a);
    }
    open(&c)?;
    if sha_of(&c.mail_view).as_deref() != Some(sha.as_str()) {
        return Err(error(
            "mail.content_changed",
            "the original changed since the job was handed out",
            json!({ "id": id, "hint": "take the job again with recheckJob" }),
        ));
    }
    let now = stamp(host.now());
    let done = |status: &str| {
        json!({ "op": "update", "id": id, "types": { RECHECK: {
            "status": status, "checkedAt": now, "lastKey": ikey, "retryAfter": null } } })
    };
    if matches {
        crate::archive::order_checked(host, &c.view, &id, vec![done("matches")])?;
        return Ok(
            json!({ "id": id, "status": "matches", "replacement": null, "keyMatches": key_matches }),
        );
    }
    // the old mail is frozen and stays as it is: the new mail holds the link to it
    let mut ops = replacement_ops(host, &c.mail, &c.mail_view)?;
    ops.push(json!({ "op": "link", "reference": LINK_REPLACES, "from": "m", "to": c.mail }));
    ops.push(done("differs"));
    ops.push(json!({ "op": "link", "reference": LINK_RECHECK_REPLACEMENT, "from": id, "to": "m" }));
    let created = crate::archive::order_checked(host, &c.view, &id, ops)?;
    let new = created.get("m").and_then(Value::as_str).ok_or_else(|| {
        error(
            "mail.order_result",
            "the kernel did not report a created object",
            json!({ "ref": "m", "hint": "report this to the operator of the instance" }),
        )
    })?;
    Ok(json!({ "id": id, "status": "differs", "replacement": new, "keyMatches": key_matches }))
}

/// `recheckMail` on an open mail carrying `mail:RecheckOrder`: the order is detached; a
/// difference stores the original again as a new uncut mail that `replaces` the old one (which
/// stays open and freezes later). When no inbox work of the mail is left, it gets its archive
/// order. A repeated report finds no order (`mail.not_waiting`). Expects the mail's version.
fn order_report(
    host: &dyn Host,
    c: &Check,
    ikey: &str,
    sha: &str,
    matches: bool,
    key_matches: Value,
) -> Result<Value, String> {
    let _ = ikey;
    if sha_of(&c.mail_view).as_deref() != Some(sha) {
        return Err(error(
            "mail.content_changed",
            "the original changed since the job was handed out",
            json!({ "id": c.id, "hint": "take the job again with recheckJob" }),
        ));
    }
    let mut ops = vec![json!({ "op": "detach", "id": c.mail, "type": RECHECK_ORDER })];
    let others = crate::uncut::is_uncut(&c.mail_view)
        || !crate::freeze::waiting_tnef(host, &c.mail)?.is_empty();
    ops.extend(crate::inbox::inbox_done_ops(
        host,
        &c.mail,
        &c.mail_view,
        others,
    ));
    if matches {
        crate::archive::order_checked(host, &c.view, &c.id, ops)?;
        return Ok(
            json!({ "id": c.id, "status": "matches", "replacement": null, "keyMatches": key_matches }),
        );
    }
    ops.extend(replacement_ops(host, &c.mail, &c.mail_view)?);
    ops.push(json!({ "op": "link", "reference": LINK_REPLACES, "from": "m", "to": c.mail }));
    let created = crate::archive::order_checked(host, &c.view, &c.id, ops)?;
    let new = created.get("m").and_then(Value::as_str);
    Ok(json!({ "id": c.id, "status": "differs", "replacement": new, "keyMatches": key_matches }))
}
