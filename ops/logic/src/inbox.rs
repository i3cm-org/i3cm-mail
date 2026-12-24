//! Freezing last (since 0.16): a received or sent mail stays open until its work is done, and the
//! module's schedule freezes it then.
//!
//! * A received mail carries `mail:Imported` from its import: where it was first found, and
//!   `incomplete` once an administrator discarded the failure of its inbox work.
//! * Its inbox work are orders the kernel counts (processing types with `@retries`):
//!   `mail:CutRecord` (the cutting drone), `mail:TnefOrder` at TNEF attachments (the unpacking
//!   worker), `mail:RecheckOrder` (the re-check of a mail read from a stripped copy). When none is
//!   left, the mail gets its `mail:ArchiveOrder` (unless `archive` is `false`), as a sent mail does
//!   when the drone reports it sent.
//! * `onOrderDetached` (hook after the detach of these orders): the module's own reports detach
//!   them as its carrier and need nothing more; when the kernel detaches one, an administrator
//!   discarded its failure: the inbox work marks the mail `incomplete` (and lets it go on to its
//!   archive order), the archive order sets `archive` to `false`.
//! * `freezeReady` (schedule) freezes a page of the mails of the filter `readyToFreeze` as the
//!   carrier, each in an order of its own.
//! * `recordDeliveryEvent` records a bounce or complaint in the send log of an open mail, and as a
//!   `mail:DeliveryEvent` of its own once the mail is frozen.

use serde_json::{Map, Value, json};

use crate::freeze::{is_frozen, refs};
use crate::import::part;
use crate::send::{attr_list, attr_str, bad, stamp, str_param};
use crate::{Host, MAIL, MAILBOX, error};

/// Where a received mail was first found; its mark `incomplete`.
pub const IMPORTED: &str = "mail:Imported";
/// The order to unpack a TNEF attachment.
pub const TNEF_ORDER: &str = "mail:TnefOrder";
/// The order to make the archive PDF of an open mail.
pub const ARCHIVE_ORDER: &str = "mail:ArchiveOrder";
/// The order to re-check an open mail stored from a stripped copy.
pub const RECHECK_ORDER: &str = "mail:RecheckOrder";
/// A bounce or complaint for a frozen mail.
pub const DELIVERY_EVENT: &str = "mail:DeliveryEvent";
pub const LINK_EVENT_MAIL: &str = "mail:DeliveryEvent.mail";

/// Days a sent mail waits for bounces when its mailbox names none (`bounceWait`).
pub const BOUNCE_WAIT_DEFAULT: i64 = 30;
pub const BOUNCE_WAIT_MAX: i64 = 365;

/// Mails `freezeReady` freezes per run.
pub const FREEZE_PAGE: usize = 50;

/// The order that records where a received mail `mail` (an id or a local name) came from.
pub fn imported_op(
    host: &dyn Host,
    mail: &str,
    via: &str,
    account: Option<&str>,
    path: Option<&str>,
) -> Value {
    let mut v = Map::new();
    v.insert("importedVia".into(), json!(via));
    v.insert("importedAt".into(), json!(stamp(host.now())));
    if let Some(a) = account.filter(|a| !a.is_empty()) {
        v.insert("importedAccount".into(), json!(a));
    }
    if let Some(p) = path.filter(|p| !p.is_empty()) {
        v.insert("importedPath".into(), json!(p));
    }
    json!({ "op": "attach", "id": mail, "type": IMPORTED, "values": v })
}

/// Whether a mail carries `mail:Imported` (a received mail since 0.16).
pub fn is_imported(view: &Value) -> bool {
    part(view, IMPORTED).is_some()
}

/// The attach operation of an order `t` with `since` now.
pub fn order_op(host: &dyn Host, id: &str, t: &str) -> Value {
    json!({ "op": "attach", "id": id, "type": t, "values": { "since": stamp(host.now()) } })
}

/// Whether the mail's archive PDF is still to be made: `archive` is not `false`, it is a top mail
/// with its original, not of a mailing, carries no archive order, and has no archive PDF (of its
/// own, `archiveCopies`, or of an earlier version, `archivePdf`).
pub fn archive_wanted(view: &Value) -> bool {
    let a = part(view, MAIL).cloned().unwrap_or_default();
    let flag = a.get("archive").and_then(Value::as_bool) != Some(false);
    let rendered = a.get("prerendered").and_then(Value::as_bool) == Some(true)
        || attr_str(&a, "campaign").is_some();
    let original = view.get("content").is_some_and(Value::is_object);
    flag && !rendered
        && original
        && !is_frozen(view)
        && refs(view, "carrier").is_empty()
        && part(view, ARCHIVE_ORDER).is_none()
        && refs(view, "archiveCopies").is_empty()
        && refs(view, "archivePdf").is_empty()
}

/// The operations when the inbox work of a received top mail (its view `view`, read as the
/// carrier) is done: its archive order, when wanted and the mail does not lie in `Trash` or
/// `Drafts`, which never freeze. `others`: whether other inbox work of the mail stays (a TNEF
/// attachment still waiting, its cut record, its re-check); then nothing.
pub fn inbox_done_ops(host: &dyn Host, top: &str, view: &Value, others: bool) -> Vec<Value> {
    let open = crate::freeze::folder_stays_open(crate::freeze::mail_attr(view, "folder"));
    if others || open || !archive_wanted(view) {
        return vec![];
    }
    vec![order_op(host, top, ARCHIVE_ORDER)]
}

/// Whether inbox work other than the TNEF attachments `except` hangs at the top mail: its cut
/// record, its re-check order, or another attachment waiting for the TNEF worker.
pub fn inbox_pending(
    host: &dyn Host,
    top: &str,
    view: &Value,
    except: &[&str],
) -> Result<bool, String> {
    if crate::uncut::is_uncut(view) || part(view, RECHECK_ORDER).is_some() {
        return Ok(true);
    }
    Ok(crate::freeze::waiting_tnef(host, top)?
        .iter()
        .any(|(a, _)| !except.contains(&a.as_str())))
}

/// `onOrderDetached` (hook after `delete` of `mail:TnefOrder`, `mail:ArchiveOrder`,
/// `mail:RecheckOrder` and `mail:CutRecord`, which detaching runs). The module detaches them as
/// its carrier with the reports of its workers, and settles the mail in the same order; only a
/// detach by the kernel (an administrator discarded the order's failure in the failure list) is
/// handled here, as the carrier: the inbox work (cut, TNEF, re-check) marks the received top mail
/// `incomplete` in its `mail:Imported` (and gives it its archive order once no inbox work is left);
/// the archive order sets `archive` of the mail to `false`, so it freezes without its PDF.
pub fn on_order_detached(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("phase").and_then(Value::as_str) != Some("after")
        || !crate::order::is_kernel(host)
    {
        return Ok(json!({}));
    }
    let detach = params
        .get("op")
        .and_then(|o| o.get("op"))
        .and_then(Value::as_str)
        == Some("detach");
    let (Some(id), Some(t)) = (
        params.get("id").and_then(Value::as_str).filter(|_| detach),
        params.get("type").and_then(Value::as_str),
    ) else {
        return Ok(json!({}));
    };
    // an object deleted meanwhile needs nothing
    let Ok(view) = host.get_as_system(id) else {
        return Ok(json!({}));
    };
    if t == ARCHIVE_ORDER {
        if part(&view, MAIL).is_none() || is_frozen(&view) {
            return Ok(json!({}));
        }
        host.order_as_system(
            &json!([ { "op": "update", "id": id, "types": { MAIL: { "archive": false } } } ]),
        )?;
        return Ok(json!({ "archive": false }));
    }
    let reason = match t {
        TNEF_ORDER => "tnef",
        RECHECK_ORDER => "recheck",
        crate::CUT_RECORD => "cut",
        _ => return Ok(json!({})),
    };
    // the TNEF order lies at an attachment: its top mail is marked
    let mail = if t == TNEF_ORDER {
        match refs(&view, "mail").into_iter().next() {
            Some(m) => m,
            None => return Ok(json!({})),
        }
    } else {
        id.to_string()
    };
    let (top, tv) = crate::freeze::top_mail(host, &mail)?;
    if is_frozen(&tv) {
        return Ok(json!({}));
    }
    let mut ops = vec![];
    let mut values = json!({ "incomplete": true, "incompleteReason": reason });
    if is_imported(&tv) {
        ops.push(json!({ "op": "update", "id": top, "types": { IMPORTED: values } }));
    } else {
        values["importedVia"] = json!("stock");
        values["importedAt"] = json!(stamp(host.now()));
        ops.push(json!({ "op": "attach", "id": top, "type": IMPORTED, "values": values }));
    }
    let others = inbox_pending(host, &top, &tv, &[id])?;
    ops.extend(inbox_done_ops(host, &top, &tv, others));
    host.order_as_system(&Value::Array(ops))?;
    Ok(json!({ "incomplete": top }))
}

/// The operations that freeze a top mail ready to freeze: links a frozen mail would hold for good
/// end first (its letterhead, its campaign; the mailing's id stays in `campaign`).
pub fn freeze_ops(mail: &str, view: &Value) -> Vec<Value> {
    let mut ops = crate::freeze::letterhead_ops(mail, view);
    ops.extend(crate::campaign::unlink_ops(mail, view));
    ops.push(crate::freeze::freeze_op(mail));
    ops
}

/// Whether work still hangs at an open top mail (its view `view`, read as the carrier) that its
/// freeze would cut off: its send order, its archive order, inbox work (`inbox_pending`). The
/// filter `readyToFreeze` leaves out what the mail itself carries (`_freezable`); this also looks
/// at its attachments.
pub fn work_left(host: &dyn Host, top: &str, view: &Value) -> Result<bool, String> {
    Ok(crate::order::has_order(view)
        || part(view, ARCHIVE_ORDER).is_some()
        || inbox_pending(host, top, view, &[])?)
}

/// `freezeReady` (schedule, every 10 minutes, as the carrier; nobody else may run it,
/// `mail.module_only`): freezes the first `FREEZE_PAGE` mails of the filter `readyToFreeze`, each
/// in an order of its own, so that one the kernel refuses (a type of another module the carrier
/// may not freeze, a block, a lock) does not hold back the others. Answers `{frozen, failed,
/// firstFailure}`.
pub fn freeze_ready(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(error(
            "mail.module_only",
            "mails are frozen by the module's schedule",
            json!({ "hint": "a mailbox administrator may run freezeStock" }),
        ));
    }
    let page = host.query_as_system(
        MAIL,
        &json!({ "where": "@readyToFreeze", "limit": FREEZE_PAGE }),
    )?;
    let (mut frozen, mut failed) = (0, 0);
    let mut first: Option<Value> = None;
    for item in crate::import::items(&page).0 {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Ok(sv) = host.get_as_system(id) else {
            continue;
        };
        if is_frozen(&sv) || work_left(host, id, &sv)? {
            continue;
        }
        match host.order_as_system(&Value::Array(freeze_ops(id, &sv))) {
            Ok(_) => frozen += 1,
            Err(e) => {
                failed += 1;
                if first.is_none() {
                    first = Some(json!({ "mail": id, "error": crate::mailbox::error_id(&e) }));
                }
            }
        }
    }
    Ok(json!({ "frozen": frozen, "failed": failed, "firstFailure": first }))
}

/// The end of the wait for bounces of a mail sent now from `mailbox` (its view; missing: the
/// default of 30 days).
pub fn bounce_until(host: &dyn Host, mailbox: Option<&Value>) -> String {
    let days = mailbox
        .and_then(|m| part(m, MAILBOX))
        .and_then(|a| a.get("bounceWait"))
        .and_then(Value::as_i64)
        .filter(|d| (1..=BOUNCE_WAIT_MAX).contains(d))
        .unwrap_or(BOUNCE_WAIT_DEFAULT);
    stamp(host.now() + chrono::Duration::days(days))
}

/// `recordDeliveryEvent {mail, kind, recipient?, at?, source?, report?}`: a bounce or complaint for
/// a sent mail (`kind` `bounce` or `complaint`; `source` where it came from, for example `dsn` or
/// the reporting module; `report` the id of the object that reported it). The caller must read
/// the mail and be allowed to store mails in its room (`create@mail:Mail`, profile `importer`) or
/// hold the marker of the mailing module there (`create@mail:CampaignWrite`); else
/// `mail.not_a_mail`. A mail not sent is `mail.not_sent`. While the mail is open the event goes
/// into its send log (`events`; a bounce sets `lastBounceAt`, and `bouncedAll` once every envelope
/// recipient bounced, which closes the log); when it is frozen, or the kernel refuses the entry
/// because it froze meanwhile (`object.frozen`), the event becomes a `mail:DeliveryEvent` pointing
/// to it, in the same call. Answers `{mail, recorded: "sendLog" | "event", event?}`.
pub fn record_delivery_event(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mail = str_param(params, "mail").ok_or_else(|| {
        bad(
            "mail",
            "mail (the sent mail) is required",
            "give the id of the mail the event is for",
        )
    })?;
    let kind = match str_param(params, "kind").as_deref() {
        Some(k @ ("bounce" | "complaint")) => k.to_string(),
        _ => {
            return Err(bad(
                "kind",
                "kind must be bounce or complaint",
                "give bounce or complaint",
            ));
        }
    };
    let not_a_mail = || {
        error(
            "mail.not_a_mail",
            "the mail cannot be read, or you may not report on it",
            json!({ "id": mail, "hint": "give the id of a sent mail in a mailbox you import into" }),
        )
    };
    let caller = host.get(&mail).map_err(|_| not_a_mail())?;
    if part(&caller, MAIL).is_none() {
        return Err(not_a_mail());
    }
    if !(host.may(&mail, "create@mail:Mail")? || host.may(&mail, "create@mail:CampaignWrite")?) {
        return Err(not_a_mail());
    }
    let sv = host.get_as_system(&mail)?;
    if !crate::order::is_sent(&sv) {
        return Err(error(
            "mail.not_sent",
            "the mail was not sent",
            json!({ "id": mail, "hint": "delivery events are recorded for sent mails only" }),
        ));
    }
    let at = match str_param(params, "at") {
        None => stamp(host.now()),
        Some(s) => stamp(
            chrono::DateTime::parse_from_rfc3339(&s)
                .map_err(|_| {
                    bad(
                        "at",
                        "at is not an RFC 3339 time",
                        "for example 2026-12-24T19:00:00Z",
                    )
                })?
                .with_timezone(&chrono::Utc),
        ),
    };
    let short =
        |k: &str| str_param(params, k).map(|s| crate::clean::cut_bytes(&s, 1000).to_string());
    let recipient = short("recipient").map(|r| r.to_lowercase());
    let mut event = Map::new();
    event.insert("kind".into(), json!(kind));
    event.insert("at".into(), json!(at));
    for (k, v) in [
        ("recipient", recipient.clone()),
        ("source", short("source")),
        ("report", short("report")),
    ] {
        if let Some(v) = v {
            event.insert(k.into(), json!(v));
        }
    }
    if !is_frozen(&sv) {
        let log = crate::order::log_of(&sv).cloned().unwrap_or_default();
        let mut events: Vec<Value> = log
            .get("events")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        events.push(Value::Object(event.clone()));
        let mut values = Map::new();
        values.insert("events".into(), Value::Array(events.clone()));
        if kind == "bounce" {
            values.insert("lastBounceAt".into(), json!(at));
            let rcpt = attr_list(&part(&sv, MAIL).cloned().unwrap_or_default(), "recipients");
            let bounced: Vec<String> = events
                .iter()
                .filter(|e| e.get("kind").and_then(Value::as_str) == Some("bounce"))
                .filter_map(|e| e.get("recipient").and_then(Value::as_str))
                .map(str::to_lowercase)
                .collect();
            if !rcpt.is_empty() && rcpt.iter().all(|r| bounced.contains(&r.to_lowercase())) {
                values.insert("bouncedAll".into(), json!(true));
            }
        }
        let op = if crate::order::log_of(&sv).is_some() {
            json!({ "op": "update", "id": mail, "types": { crate::order::SEND_LOG: values } })
        } else {
            json!({ "op": "attach", "id": mail, "type": crate::order::SEND_LOG, "values": values })
        };
        match host.order_as_system(&json!([op])) {
            Ok(_) => return Ok(json!({ "mail": mail, "recorded": "sendLog" })),
            Err(e) if crate::mailbox::error_id(&e).as_deref() == Some("object.frozen") => {}
            Err(e) => return Err(e),
        }
    }
    let room = crate::freeze::room_of_mail(host, &sv).ok_or_else(not_a_mail)?;
    let created = host.order_as_system(&json!([
        { "op": "create", "ref": "ev", "room": room, "types": { DELIVERY_EVENT: event } },
        { "op": "link", "reference": LINK_EVENT_MAIL, "from": "ev", "to": mail },
    ]))?;
    Ok(json!({ "mail": mail, "recorded": "event", "event": created.get("ev") }))
}

/// Items `upgrade_inbox` turns per kind and call.
pub const UPGRADE_PAGE: usize = 20;

/// The inbox and archive work of earlier versions turned into orders, one page of each kind, as
/// the carrier, each item in an order of its own (one the kernel refuses, for example a task a
/// worker of an earlier version holds, is counted in `failed` and tried again next time): every
/// archive task becomes an open `mail:ArchivePdf` of its frozen mail (`state` `open`, `source`
/// the mail) and is deleted, or, for a mail still open, a `mail:ArchiveOrder`; every open mail
/// waiting for TNEF parts (`waitsFor`) gets a `mail:TnefOrder` at each TNEF attachment still to
/// unpack (out of the work room `mail-work/tnef`, tries cleared) and loses `waitsFor`; every open
/// received mail without `mail:Imported` gets it (`importedVia` `stock`), and its archive order
/// when it has no other inbox work. The counters of earlier versions do not go along: the kernel
/// counts anew. Answers `{archiveTasks, tnef, imported, failed, more}` (`more`: a page was full).
pub fn upgrade_inbox(host: &dyn Host) -> Result<Value, String> {
    let page = |t: &str, w: &str| -> Result<Vec<Value>, String> {
        Ok(crate::import::items(
            &host.query_as_system(t, &json!({ "where": w, "limit": UPGRADE_PAGE }))?,
        )
        .0)
    };
    let ids = |items: &[Value]| -> Vec<String> {
        items
            .iter()
            .filter_map(|i| i.get("id").and_then(Value::as_str).map(String::from))
            .collect()
    };
    let (mut tasks, mut tnef, mut imported, mut failed) = (0, 0, 0, 0);
    let mut try_order = |ops: Vec<Value>, n: &mut usize| {
        if ops.is_empty() {
            return;
        }
        match host.order_as_system(&Value::Array(ops)) {
            Ok(_) => *n += 1,
            Err(_) => failed += 1,
        }
    };
    let task_items = page(crate::ARCHIVE_TASK, "status.exists()")?;
    for t in ids(&task_items) {
        let Ok(tv) = host.get_as_system(&t) else {
            continue;
        };
        let mut ops = vec![];
        if let Some(mail) = refs(&tv, "source").into_iter().next()
            && let Ok(mv) = host.get_as_system(&mail)
        {
            if is_frozen(&mv) {
                if let Some(room) = crate::freeze::room_of_mail(host, &mv) {
                    ops.push(json!({ "op": "create", "ref": "p", "room": room, "types": { crate::ARCHIVE: { "state": "open" } } }));
                    ops.push(json!({ "op": "link", "reference": crate::LINK_ARCHIVE_SOURCE, "from": "p", "to": mail }));
                }
            } else if archive_wanted(&mv) {
                ops.push(order_op(host, &mail, ARCHIVE_ORDER));
            }
        }
        ops.push(json!({ "op": "delete", "id": t }));
        try_order(ops, &mut tasks);
    }
    let tnef_room = crate::work::room_id(host, crate::work::WORK_TNEF).ok();
    let waiting = page(MAIL, "@tnefStock")?;
    for m in ids(&waiting) {
        let Ok(mv) = host.get_as_system(&m) else {
            continue;
        };
        let mut ops =
            vec![json!({ "op": "update", "id": m, "types": { MAIL: { "waitsFor": null } } })];
        for (a, av) in crate::freeze::attachments_of(host, &m)? {
            if !crate::tnef::stock_waits(&av) {
                continue;
            }
            ops.push(order_op(host, &a, TNEF_ORDER));
            ops.push(json!({ "op": "update", "id": a, "types": { crate::ATTACHMENT: { "tnefTries": null, "tnefRetryAfter": null, "tnefError": null } } }));
            if let Some(r) = &tnef_room
                && crate::work::lies_in(&av, r)
            {
                ops.push(json!({ "op": "remove", "id": a, "room": r }));
            }
        }
        if !is_imported(&mv) {
            ops.push(imported_op(
                host,
                &m,
                "stock",
                None,
                crate::freeze::mail_attr(&mv, "folder"),
            ));
        }
        try_order(ops, &mut tnef);
    }
    let open = page(MAIL, "@importedStock")?;
    for m in ids(&open) {
        let Ok(mv) = host.get_as_system(&m) else {
            continue;
        };
        if is_imported(&mv) || is_frozen(&mv) {
            continue;
        }
        let mut ops = vec![imported_op(
            host,
            &m,
            "stock",
            None,
            crate::freeze::mail_attr(&mv, "folder"),
        )];
        let others = inbox_pending(host, &m, &mv, &[])?;
        ops.extend(inbox_done_ops(host, &m, &mv, others));
        try_order(ops, &mut imported);
    }
    let more = [task_items.len(), waiting.len(), open.len()]
        .iter()
        .any(|n| *n >= UPGRADE_PAGE);
    Ok(
        json!({ "archiveTasks": tasks, "tnef": tnef, "imported": imported, "failed": failed, "more": more }),
    )
}
