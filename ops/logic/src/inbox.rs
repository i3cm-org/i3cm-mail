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
//!   carrier, each in an order of its own (paging through `freezeCandidate`, the rest checked per
//!   mail).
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

/// Whether the mail's archive PDF is still to be made: `archive` is `true` (missing: the mail is
/// not of a mailing nor stored finished, `prerendered`), it is a top mail with its original, carries no archive order, and has no archive PDF (of its
/// own, `archiveCopies`, or of an earlier version, `archivePdf`).
pub fn archive_wanted(view: &Value) -> bool {
    let a = part(view, MAIL).cloned().unwrap_or_default();
    // without the flag: a mail stored finished or of a mailing gets none (as `sentCopy`)
    let rendered = crate::guard::marked_finished(&a) || attr_str(&a, "campaign").is_some();
    // `archive` set decides (`compose` with a finished original sets it); missing: every mail but
    // one of a mailing or rendered elsewhere
    let flag = a
        .get("archive")
        .and_then(Value::as_bool)
        .unwrap_or(!rendered);
    let original = view.get("content").is_some_and(Value::is_object);
    flag && original
        && !is_frozen(view)
        && refs(view, "carrier").is_empty()
        && part(view, ARCHIVE_ORDER).is_none()
        && refs(view, "archiveCopies").is_empty()
        && refs(view, "archivePdf").is_empty()
}

/// The operations when the inbox work of a received top mail (its view `view`, read as the
/// carrier) is done: its archive order, when wanted (in every folder: a mail in `Trash` or
/// `Drafts` freezes like any other). `others`: whether other inbox work of the mail stays (a TNEF
/// attachment still waiting, its cut record, its re-check); then nothing.
pub fn inbox_done_ops(host: &dyn Host, top: &str, view: &Value, others: bool) -> Vec<Value> {
    if others || !archive_wanted(view) {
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

/// What `settle_for_freeze` did with a mail of `readyToFreeze`.
pub enum Ready {
    /// nothing to do: frozen, gone, or work still hangs at it
    Skip,
    /// its archive PDF is wanted and not made: these operations attach its archive order instead
    /// of freezing it (a mail is never frozen without the archive PDF it wants)
    Order(Vec<Value>),
    /// these operations freeze it
    Freeze(Vec<Value>),
}

/// What to do with a candidate of `readyToFreeze` (its view `view`, read as the carrier).
pub fn settle_for_freeze(host: &dyn Host, id: &str, view: &Value) -> Result<Ready, String> {
    if is_frozen(view) || !refs(view, "carrier").is_empty() || work_left(host, id, view)? {
        return Ok(Ready::Skip);
    }
    if archive_wanted(view) {
        return Ok(Ready::Order(vec![order_op(host, id, ARCHIVE_ORDER)]));
    }
    Ok(Ready::Freeze(freeze_ops(id, view)))
}

/// What `freezeReady` did with one candidate it read.
enum One {
    /// not due, gone, work left, or held open by a part (`object.no_freeze`)
    Passed,
    Frozen,
    /// its archive order attached instead
    Ordered,
    /// refused by the kernel: passed over, counted
    Failed(String),
    /// write-protected, or a part of it is (`room.protected`): passed over, counted, not logged
    Protected,
    /// the kernel has no room for another transaction: the run ends here
    Busy,
}

/// One candidate of `freezeReady`, read as the carrier and frozen (or given its archive order) in
/// a transaction of its own when due.
fn freeze_one(
    host: &dyn Host,
    id: &str,
    now: chrono::DateTime<chrono::Utc>,
    budget: &crate::work::Budget,
) -> Result<One, String> {
    let Ok(sv) = host.get_as_system(id) else {
        return Ok(One::Passed);
    };
    if !crate::freeze::freeze_due(&sv, now) {
        return Ok(One::Passed);
    }
    // write-protected (kernel 0.13.0-beta.7, `protectedBy`): neither frozen nor given its archive
    // order until the protection is lifted; a later round finds it again
    if crate::protect::protected_by(&sv).is_some() {
        return Ok(One::Protected);
    }
    let (ops, freezes) = match settle_for_freeze(host, id, &sv)? {
        Ready::Skip => return Ok(One::Passed),
        Ready::Order(ops) => (ops, false),
        Ready::Freeze(ops) => (ops, true),
    };
    // in a transaction of its own: a refusal passes over this mail only
    Ok(match crate::tx::alone(host, &Value::Array(ops), budget) {
        Err(e) if crate::tx::busy(&e) => One::Busy,
        // held open by a part (`_freezable` false): passed over, as the filter did
        Err(e) if crate::freeze::not_freezable(&e) => One::Passed,
        // a part lies in a protected area by a placement of its own (the kernel refuses to
        // freeze the whole, kernel 0.13.0-beta.7)
        Err(e) if crate::protect::is_protected(&e) => One::Protected,
        Err(e) => One::Failed(e),
        Ok(_) if freezes => One::Frozen,
        Ok(_) => One::Ordered,
    })
}

/// Whether the kernel refused a query for its parameters (a stored `after` it does not take): an
/// error of the query itself (`query.bad_after`, `query.bad_filter`, …, status 400). A busy
/// kernel, a timeout or a failure of the store is none of them.
pub(crate) fn position_refused(e: &str) -> bool {
    crate::mailbox::error_id(e).is_some_and(|id| id.starts_with("query."))
}

/// `freezeReady` (schedule, every 10 minutes, as the carrier; nobody else may run it,
/// `mail.module_only`): freezes up to `FREEZE_PAGE` mails of the filter `readyToFreeze`, each in a
/// transaction of its own (`tx::alone`), paging through `freezeCandidate` and passing over the
/// candidates `freeze::freeze_due` finds not due. A mail the kernel refuses (a type of another module the
/// carrier may not freeze, an attachment in a room where it may not, a lock another holds, a hook)
/// is passed over (`failed`, the first named in `firstFailure` as `{mail, error}`) and the run goes
/// on; the next run tries it again. When the kernel has no room for another transaction
/// (`tx.too_many`, `server.busy`) the run ends there (`more`). It pages on through the filter (pages of
/// `FREEZE_PAGE`) until that many are frozen or got their archive order (every write counts), the filter ends or the time budget is spent, so that
/// mails that keep failing at the head of the filter do not stall the ones behind them. A mail
/// whose archive PDF is wanted and not made gets its archive order instead (`archiveOrders`).
///
/// A run goes on where the last one stopped: the id of the last candidate it looked at is kept at
/// the tenant's `mail:CursorKey` (`cursor::FREEZE_AFTER`). A run that began there and reaches the
/// end of the filter goes on from its start, up to the first candidate it has already looked at;
/// one that reaches the end from the start forgets the position. So candidates not due (sent mails
/// in their wait for bounces, mails with work left) cannot hold back the ones behind them for
/// longer than one round. A stored position the kernel does not take sends the run to the start; a
/// position that cannot be kept is written to the log, and the run's answer stands.
///
/// A mail that is write-protected (`protectedBy`, kernel 0.13.0-beta.7), or whose freeze the
/// kernel refuses with `room.protected` (a part of it lies in a protected area by a placement of
/// its own), is passed over and counted in `protected`, without a line in the log: the cursor moves
/// on, and a later round freezes it once the protection is lifted.
///
/// Answers `{frozen, archiveOrders, failed, protected, firstFailure, more}` (`more`: stopped by the
/// budget or the count with candidates left); refusals are also written to the module's log
/// (stderr).
pub fn freeze_ready(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(error(
            "mail.module_only",
            "mails are frozen by the module's schedule",
            json!({ "hint": "a mailbox administrator may run freezeStock" }),
        ));
    }
    let budget = crate::work::Budget::start(host);
    let (mut frozen, mut ordered, mut failed, mut protected) = (0, 0, 0, 0);
    let mut first: Option<Value> = None;
    // where the last run stopped; a position that cannot be read: the start
    let stored = crate::cursor::freeze_position(host).unwrap_or_else(|e| {
        eprintln!("mail: freezeReady cannot read where it stopped ({e})");
        None
    });
    let mut after = stored.clone();
    // where the next run goes on
    let mut position = stored.clone();
    // begun at a stored position: past the end the run goes on from the start, up to the first
    // candidate it has already seen
    let mut may_wrap = stored.is_some();
    let mut wrapped = false;
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut pages = 0usize;
    let mut more = false;
    'pages: loop {
        // a page of candidates passed over costs time as well: a further page only while the
        // budget lasts
        if pages > 0 && budget.spent(host) {
            more = true;
            break;
        }
        let mut q = json!({ "where": crate::freeze::STOCK_WHERE, "limit": FREEZE_PAGE });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let page = match host.query_as_system(MAIL, &q) {
            Ok(p) => p,
            // a stored position the kernel refuses (`query.bad_after`, or another refusal of the
            // query's parameters): from the start. Any other failure (the kernel busy, a timeout)
            // fails the run and keeps the position for the next one
            Err(e) if pages == 0 && after.is_some() && position_refused(&e) => {
                eprintln!("mail: freezeReady starts again from the beginning ({e})");
                after = None;
                position = None;
                may_wrap = false;
                continue;
            }
            Err(e) => return Err(e),
        };
        pages += 1;
        let (items, next) = crate::import::items(&page);
        let now = host.now();
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            if wrapped {
                // round once: back at a candidate this run has looked at
                if seen.contains(id) {
                    break 'pages;
                }
            } else {
                seen.insert(id.to_string());
            }
            // a candidate not due, told from the page (whole objects), is passed over unread
            if item.get("parts").is_some() && !crate::freeze::freeze_due(&item, now) {
                position = Some(id.to_string());
                continue;
            }
            // every write counts: a frozen mail and an archive order alike
            if frozen + ordered >= FREEZE_PAGE || budget.spent(host) {
                more = true;
                break 'pages;
            }
            match freeze_one(host, id, now, &budget)? {
                One::Busy => {
                    more = true;
                    break 'pages;
                }
                One::Passed => {}
                One::Protected => protected += 1,
                One::Frozen => frozen += 1,
                One::Ordered => ordered += 1,
                One::Failed(e) => {
                    failed += 1;
                    eprintln!("mail: freezeReady passed over mail {id} ({e})");
                    first
                        .get_or_insert_with(|| crate::mailbox::failure_entry(host, "mail", id, &e));
                }
            }
            position = Some(id.to_string());
        }
        match next {
            // a cursor that does not move on ends the run (with candidates left)
            Some(n) if after.as_deref() == Some(n.as_str()) => {
                position = Some(n);
                more = true;
                break;
            }
            Some(n) => {
                position = Some(n.clone());
                after = Some(n);
            }
            // the end, begun at a stored position: on from the start
            None if may_wrap => {
                may_wrap = false;
                wrapped = true;
                after = None;
            }
            // the end: the next run begins at the start
            None => {
                position = None;
                break;
            }
        }
    }
    if position != stored
        && let Err(e) = crate::cursor::store_freeze_position(host, position.as_deref(), &budget)
    {
        eprintln!("mail: freezeReady cannot keep where it stopped ({e})");
    }
    Ok(
        json!({ "frozen": frozen, "archiveOrders": ordered, "failed": failed, "protected": protected,
            "firstFailure": first, "more": more }),
    )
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

/// The delivery events a send log keeps (the newest); its counters count all.
pub const EVENTS_KEPT: usize = 200;
/// The marker right to report delivery events at a mail (profile `deliveryReporter`).
pub const DELIVERY_REPORT: &str = "create@mail:DeliveryReport";

/// `recordDeliveryEvent {mail, kind, recipient?, at?, source?, report?}`: a bounce or complaint for
/// a sent mail (`kind` `bounce` or `complaint`; `source` where it came from, for example `dsn` or
/// the reporting module; `report` the id of the object that reported it). The caller must read
/// the mail and hold the marker right `create@mail:DeliveryReport` at it (profile
/// `deliveryReporter`, which a reporting drone or module includes); else `mail.not_a_mail`. A mail
/// not sent is `mail.not_sent`. The reporting account goes into the event (`reportedBy`). While
/// the mail is open the event goes into its send log, expecting the version read (a concurrent
/// report fails with `version.changed`; call again): `events` keeps the newest 200, `bounces` and
/// `complaints` count all; a bounce sets `lastBounceAt`, adds its recipient to
/// `bouncedRecipients` when it is one of the mail's, and sets `bouncedAll` once every envelope
/// recipient bounced, which closes the log. When the mail is frozen the event becomes a
/// `mail:DeliveryEvent` pointing to it, in the room of the mail, frozen at once; a mail that froze
/// between the read and the write fails the call (`version.changed`), and a report again records
/// the event beside it; a frozen mail
/// whose room cannot be told is `mail.room_unknown`. Answers `{mail, recorded: "sendLog" |
/// "event", event?}`.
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
    if !host.may(&mail, DELIVERY_REPORT)? {
        return Err(not_a_mail());
    }
    let reporter = host.me()?;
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
    let event = Event {
        kind: &kind,
        at,
        reporter,
        recipient: short("recipient").map(|r| r.to_lowercase()),
        source: short("source"),
        report: short("report"),
        report_message_id: None,
    };
    let (order, evs) = event_order(host, &mail, &sv, std::slice::from_ref(&event))?;
    // a mail frozen meanwhile fails the call (`version.changed`): a refused order aborts the
    // request, so the caller reports again and the event goes beside the frozen mail
    let created = host.order_as_system(&order)?;
    Ok(match evs.first() {
        None => json!({ "mail": mail, "recorded": "sendLog" }),
        Some(ev) => json!({ "mail": mail, "recorded": "event", "event": created.get(ev) }),
    })
}

/// A delivery event to record at a sent mail.
pub(crate) struct Event<'a> {
    pub kind: &'a str,
    /// when it happened (RFC 3339)
    pub at: String,
    /// the account that reported it
    pub reporter: String,
    pub recipient: Option<String>,
    pub source: Option<String>,
    pub report: Option<String>,
    /// the `Message-ID` of the report the event comes from (`source` `dsn`), a trace that names
    /// no object
    pub report_message_id: Option<String>,
}

/// The order that records `events` at the sent mail `mail` (its view `sv`, read as the carrier),
/// all in one: into its send log while it is open (expecting the version read), else a frozen
/// `mail:DeliveryEvent` each beside it in its room (`mail.room_unknown` when that cannot be told);
/// with the local names of the events in the second case.
pub(crate) fn event_order(
    host: &dyn Host,
    mail: &str,
    sv: &Value,
    events: &[Event<'_>],
) -> Result<(Value, Vec<String>), String> {
    let entry = |e: &Event<'_>| {
        let mut event = Map::new();
        event.insert("kind".into(), json!(e.kind));
        event.insert("at".into(), json!(e.at));
        event.insert("reportedBy".into(), json!(e.reporter));
        for (k, v) in [
            ("recipient", &e.recipient),
            ("source", &e.source),
            ("report", &e.report),
            ("reportMessageId", &e.report_message_id),
        ] {
            if let Some(v) = v {
                event.insert(k.into(), json!(v));
            }
        }
        event
    };
    if !is_frozen(sv) {
        let log = crate::order::log_of(sv).cloned().unwrap_or_default();
        let mut kept: Vec<Value> = log
            .get("events")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        kept.extend(events.iter().map(|e| Value::Object(entry(e))));
        if kept.len() > EVENTS_KEPT {
            kept.drain(..kept.len() - EVENTS_KEPT);
        }
        let count = |k: &str| log.get(k).and_then(Value::as_i64).unwrap_or(0);
        let bounces: Vec<&Event<'_>> = events.iter().filter(|e| e.kind == "bounce").collect();
        let complaints = events.len() - bounces.len();
        let mut values = Map::new();
        values.insert("events".into(), Value::Array(kept));
        if !bounces.is_empty() {
            values.insert(
                "bounces".into(),
                json!(count("bounces") + bounces.len() as i64),
            );
            let last = bounces
                .iter()
                .map(|e| e.at.as_str())
                .max()
                .unwrap_or_default();
            values.insert("lastBounceAt".into(), json!(last));
            let rcpt: Vec<String> =
                attr_list(&part(sv, MAIL).cloned().unwrap_or_default(), "recipients")
                    .iter()
                    .map(|r| r.to_lowercase())
                    .collect();
            let mut bounced: Vec<String> = log
                .get("bouncedRecipients")
                .and_then(Value::as_array)
                .map(|l| {
                    l.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            for e in &bounces {
                if let Some(r) = &e.recipient
                    && rcpt.contains(r)
                    && !bounced.contains(r)
                {
                    bounced.push(r.clone());
                }
            }
            if !rcpt.is_empty() && rcpt.iter().all(|r| bounced.contains(r)) {
                values.insert("bouncedAll".into(), json!(true));
            }
            values.insert("bouncedRecipients".into(), json!(bounced));
        }
        if complaints > 0 {
            values.insert(
                "complaints".into(),
                json!(count("complaints") + complaints as i64),
            );
        }
        let op = if crate::order::log_of(sv).is_some() {
            json!({ "op": "update", "id": mail, "types": { crate::order::SEND_LOG: values } })
        } else {
            json!({ "op": "attach", "id": mail, "type": crate::order::SEND_LOG, "values": values })
        };
        let order = match sv.get("_version").and_then(Value::as_i64) {
            Some(v) => json!({ "ops": [op], "expectVersions": { mail: v } }),
            None => json!([op]),
        };
        return Ok((order, vec![]));
    }
    let room = crate::freeze::room_of_mail(host, sv).ok_or_else(|| {
        error(
            "mail.room_unknown",
            "the room of the frozen mail cannot be told, so the event has no place",
            json!({ "id": mail, "hint": "the mail's mailbox lies in no room the module can tell; an administrator places the mailbox, then report again" }),
        )
    })?;
    let mut ops = vec![];
    let mut refs = vec![];
    for (i, e) in events.iter().enumerate() {
        let ev = if i == 0 {
            crate::local_name("event", mail)
        } else {
            crate::local_name(&format!("event{i}"), mail)
        };
        ops.push(json!({ "op": "create", "ref": ev, "room": room, "types": { DELIVERY_EVENT: entry(e) } }));
        ops.push(json!({ "op": "link", "reference": LINK_EVENT_MAIL, "from": ev, "to": mail }));
        ops.push(json!({ "op": "freeze", "id": ev }));
        refs.push(ev);
    }
    Ok((Value::Array(ops), refs))
}

/// Items `upgrade_inbox` reads per page.
pub const UPGRADE_PAGE: usize = 20;
/// The candidates of the phase `imported` of `upgrade_inbox`: `importedStock` without its
/// conditions over the attached types `mail:SendLog` and `mail:Imported` (`outcome`,
/// `importedAt`), which the kernel tests with a subquery per mail; `imported_stock` checks them per
/// candidate.
const IMPORTED_STOCK: &str = "@importedCandidate";

/// Whether a candidate of `IMPORTED_STOCK` is an open received mail of an earlier version: not
/// frozen, without `mail:Imported` and without an outcome in a send log.
fn imported_stock(view: &Value) -> bool {
    !is_imported(view) && !is_frozen(view) && crate::order::outcome(view).is_none()
}
/// The cuts an earlier version gave up (`cutStatus` `failed`), which `upgradeStock` reports to
/// the kernel.
const FAILED_CUTS: &str = "cutStatus = 'failed'";

/// Pages through the filter `where_` on `type_` as the carrier (pages of `UPGRADE_PAGE`, on with
/// the cursor past items that fail), from `start` (the id to go on after; `None` from the
/// beginning), calling `each` per id (with the item of the page) until the filter ends or the budget is spent. Returns `None`
/// when the filter ended, else `Some(cursor)`: the id to go on after (`None` inside when nothing
/// was passed yet).
fn walk(
    host: &dyn Host,
    budget: &crate::work::Budget,
    type_: &str,
    where_: &str,
    start: Option<String>,
    mut each: impl FnMut(&str, &Value) -> Result<Step, String>,
) -> Result<Option<Option<String>>, String> {
    let mut after = start;
    loop {
        let mut q = json!({ "where": where_, "limit": UPGRADE_PAGE });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let (items, next) = crate::import::items(&host.query_as_system(type_, &q)?);
        let mut last = after.clone();
        for (id, item) in items
            .iter()
            .filter_map(|i| Some((i.get("id").and_then(Value::as_str)?, i)))
        {
            if budget.spent(host) {
                return Ok(Some(last));
            }
            if let Step::Stop = each(id, item)? {
                return Ok(Some(last));
            }
            last = Some(id.to_string());
        }
        match next {
            // a cursor that does not move on ends the walk (with items left)
            Some(n) if after.as_deref() == Some(n.as_str()) => return Ok(Some(after)),
            Some(n) => after = Some(n),
            None => return Ok(None),
        }
    }
}

/// Whether a walk goes on after an item, or stops before it (the kernel has no room for another
/// transaction now; the next call takes the item up).
enum Step {
    Go,
    Stop,
}

/// Most mails the phase `imported` writes in one transaction. Each transaction costs about half a
/// second whatever it holds (opened, ended, its hooks), so a transaction per mail gave about
/// seven mails a call; ten in one give many times that.
pub const IMPORTED_BUNDLE: usize = 10;

/// One item `try_order` of `upgrade_inbox` writes on its own (or counts as failed).
type TryOne<'a> =
    dyn FnMut(&str, Result<Vec<Value>, String>, &mut usize) -> Result<Step, String> + 'a;

/// The phase `imported` of `upgrade_inbox`: pages through `IMPORTED_STOCK` as `walk` does, from
/// `start`, and writes the operations of up to `IMPORTED_BUNDLE` mails in one transaction
/// (`tx::alone`), counting them in `done`. A bundle the kernel refuses is written again mail by
/// mail through `try_one` (as before bundling: a refused mail counts in `failed` and is passed
/// over), while the budget lasts; when the kernel has no room for another transaction the walk
/// stops before the bundle. What was gathered when the budget is spent is still written as one
/// bundle; when that is refused only its first mail is tried alone, the others in a later call. Returns as `walk`: `None` when the
/// filter ended, else `Some(cursor)`, the id to go on after, so that a mail not written is never
/// passed by the cursor (the cursor keeps its form: one of 0.22 goes on the same).
fn walk_imported(
    host: &dyn Host,
    budget: &crate::work::Budget,
    start: Option<String>,
    done: &mut usize,
    try_one: &mut TryOne<'_>,
) -> Result<Option<Option<String>>, String> {
    // the page cursor; everything up to `upto` is handled; `seen` the last mail looked at
    let mut after = start.clone();
    let mut upto = start;
    let mut seen = upto.clone();
    let mut bundle: Vec<(String, Vec<Value>)> = vec![];
    loop {
        let mut q = json!({ "where": IMPORTED_STOCK, "limit": UPGRADE_PAGE });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let (items, next) = crate::import::items(&host.query_as_system(MAIL, &q)?);
        for (m, item) in items
            .iter()
            .filter_map(|i| Some((i.get("id").and_then(Value::as_str)?, i)))
        {
            if budget.spent(host) {
                flush_imported(
                    host,
                    budget,
                    &mut bundle,
                    &mut upto,
                    &seen,
                    done,
                    try_one,
                    false,
                )?;
                return Ok(Some(upto));
            }
            match imported_ops(host, m, item) {
                None => {}
                Some(Ok(ops)) => bundle.push((m.to_string(), ops)),
                // the operations could not be made: counted as failed, nothing to write. The
                // bundle gathered before it is written first, so that the cursor passes the mail
                // only together with it and a later call does not count the mail again
                Some(Err(e)) => {
                    if !flush_imported(
                        host,
                        budget,
                        &mut bundle,
                        &mut upto,
                        &seen,
                        done,
                        try_one,
                        true,
                    )? {
                        return Ok(Some(upto));
                    }
                    if let Step::Stop = try_one(m, Err(e), done)? {
                        flush_imported(
                            host,
                            budget,
                            &mut bundle,
                            &mut upto,
                            &seen,
                            done,
                            try_one,
                            false,
                        )?;
                        return Ok(Some(upto));
                    }
                }
            }
            seen = Some(m.to_string());
            if bundle.is_empty() {
                upto = seen.clone();
            }
            if bundle.len() >= IMPORTED_BUNDLE
                && !flush_imported(
                    host,
                    budget,
                    &mut bundle,
                    &mut upto,
                    &seen,
                    done,
                    try_one,
                    true,
                )?
            {
                return Ok(Some(upto));
            }
        }
        match next {
            // a cursor that does not move on ends the walk (with items left)
            Some(n) if after.as_deref() == Some(n.as_str()) => {
                flush_imported(
                    host,
                    budget,
                    &mut bundle,
                    &mut upto,
                    &seen,
                    done,
                    try_one,
                    true,
                )?;
                return Ok(Some(upto));
            }
            Some(n) => after = Some(n),
            None => {
                return Ok(
                    if flush_imported(
                        host,
                        budget,
                        &mut bundle,
                        &mut upto,
                        &seen,
                        done,
                        try_one,
                        true,
                    )? {
                        None
                    } else {
                        Some(upto)
                    },
                );
            }
        }
    }
}

/// The operations of the phase `imported` for candidate `m` (`item`, its object on the page):
/// `None` for a mail that is no stock (told from the page when it holds whole objects, else read
/// as the carrier) or needs nothing, else its operations or the error that kept them from being
/// made.
fn imported_ops(host: &dyn Host, m: &str, item: &Value) -> Option<Result<Vec<Value>, String>> {
    if item.get("parts").is_some() && !imported_stock(item) {
        return None;
    }
    let mv = host.get_as_system(m).ok()?;
    if !imported_stock(&mv) {
        return None;
    }
    let ops = inbox_pending(host, m, &mv, &[]).map(|others| {
        let mut ops = vec![imported_op(
            host,
            m,
            "stock",
            None,
            crate::freeze::mail_attr(&mv, "folder"),
        )];
        ops.extend(inbox_done_ops(host, m, &mv, others));
        ops
    });
    match ops {
        Ok(o) if o.is_empty() => None,
        r => Some(r),
    }
}

/// Writes the gathered `bundle` in one transaction and empties it. Answers whether the walk goes
/// on: written, `upto` moves to `seen` and the mails count in `done`; the kernel without room for
/// another transaction (`tx::busy`) stops the walk before the bundle; any other refusal writes the
/// mails one by one through `try_one` when `alone` is set and the budget lasts (a bundle of one is
/// that mail's own refusal, counted at once), and else tries only the first mail alone and stops
/// after it, so that a later call takes up the rest again.
#[allow(clippy::too_many_arguments)]
fn flush_imported(
    host: &dyn Host,
    budget: &crate::work::Budget,
    bundle: &mut Vec<(String, Vec<Value>)>,
    upto: &mut Option<String>,
    seen: &Option<String>,
    done: &mut usize,
    try_one: &mut TryOne<'_>,
    alone: bool,
) -> Result<bool, String> {
    let items = std::mem::take(bundle);
    if items.is_empty() {
        *upto = seen.clone();
        return Ok(true);
    }
    let ops: Vec<Value> = items.iter().flat_map(|(_, o)| o.iter().cloned()).collect();
    let e = match crate::tx::alone(host, &Value::Array(ops), budget) {
        Ok(_) => {
            *done += items.len();
            *upto = seen.clone();
            return Ok(true);
        }
        Err(e) if crate::tx::busy(&e) => return Ok(false),
        Err(e) => e,
    };
    if items.len() == 1 {
        let (id, _) = &items[0];
        if let Step::Stop = try_one(id, Err(e), done)? {
            return Ok(false);
        }
        *upto = seen.clone();
        return Ok(true);
    }
    if !alone {
        // the budget is spent: at least the first mail is tried alone, so that a call whose
        // budget gathering takes up whole still moves on past a mail the kernel refuses
        if let Some((id, ops)) = items.into_iter().next()
            && let Step::Go = try_one(&id, Ok(ops), done)?
        {
            *upto = Some(id);
        }
        return Ok(false);
    }
    // one of them was refused: each on its own, as before bundling
    for (id, ops) in items {
        if budget.spent(host) {
            return Ok(false);
        }
        if let Step::Stop = try_one(&id, Ok(ops), done)? {
            return Ok(false);
        }
        *upto = Some(id);
    }
    *upto = seen.clone();
    Ok(true)
}

/// The longest message of a failed attempt the kernel takes, in characters (`failure.bad_message`
/// beyond it).
const MAX_FAILURE_MESSAGE: usize = 1000;

/// The phases of `upgrade_inbox`, in order, as named in its cursor.
const PHASES: [&str; 4] = ["archiveTasks", "tnef", "imported", "cuts"];

/// The cursor of `upgrade_inbox`, `<phase>:<id>` (or `<phase>:` from the start of that phase): the
/// index of the phase and the id to go on after. One that names no phase is `mail.bad_params`
/// (`inboxAfter`), so that a caller checks it before writing anything.
pub(crate) fn cursor(after: Option<&str>) -> Result<(usize, Option<String>), String> {
    let Some(c) = after else {
        return Ok((0, None));
    };
    let (p, id) = c.split_once(':').unwrap_or((c, ""));
    let Some(i) = PHASES.iter().position(|x| *x == p) else {
        return Err(bad(
            "inboxAfter",
            "inboxAfter is not a cursor of the inbox upgrade",
            "give the inbox.next of the previous answer",
        ));
    };
    Ok((i, Some(id.to_string()).filter(|s| !s.is_empty())))
}

/// The inbox and archive work of earlier versions turned into orders, as the carrier, each item in
/// a transaction of its own (`tx::alone`: one the kernel refuses, also for a lock a worker of an
/// earlier version still holds, is counted in `failed`, passed over and tried again next time),
/// paging on through each kind until it ends, the time budget is spent or the kernel has no room
/// for another transaction (`more`):
///
/// * every archive task of a frozen mail becomes an open `mail:ArchivePdf` of the mail (`state`
///   `open`, `source` the mail) and is deleted; when the mail already has an archive PDF (open or
///   made) the task is only deleted; when the room of the mail cannot be told the task stays and
///   counts in `failed`. The archive task of a mail still open becomes its `mail:ArchiveOrder`;
/// * every open mail waiting for TNEF parts (`waitsFor`) gets a `mail:TnefOrder` at each TNEF
///   attachment still to unpack (out of the work room `mail-work/tnef`, tries cleared) and loses
///   `waitsFor`; with none left to unpack it gets its archive order when it has no other inbox work;
/// * with `imported` (only `upgradeStock`, which an administrator runs once after the upgrade):
///   every open received mail without `mail:Imported` gets it (`importedVia` `stock`), and its
///   archive order when it has no other inbox work. Mails of this version never match (an import
///   attaches it, a draft has `sendStatus` `draft`).
///
/// * with `imported`, last: every uncut mail an earlier version gave up (`cutStatus` `failed`) is
///   reported to the kernel as a final failure of its `mail:CutRecord` (`fail`, with the record's
///   `cutError` as the message), so that it shows in the failure list like the cuts of this
///   version, and its record is opened again as `retryCut` does (a new round, the state of the
///   cut cleared): retrying the failure in the failure list then hands the mail to the cutting
///   drone again. One the kernel has a failure for already (`failure.open`) only gets its record
///   opened; one whose report is refused counts in `failedCuts` (and in `failed`) and stays given
///   up for a later run (`retryCut` still opens it). Reported ones count in `cutFailures`.
///
/// The counters of earlier versions do not go along: the kernel counts anew. An item whose
/// operations cannot be made (its attachments or work cannot be read) counts in `failed` as well.
/// An archive task a live reference of another module points at (asked of the kernel first,
/// `blockers`) is left as it is and counted in `referenced`: deleting it would refuse its
/// transaction. `after` is the `next` of the previous answer (`<phase>:<id>`): the call goes on there, so items
/// that keep failing at the head of a phase do not stall the rest. An item the kernel would refuse
/// for a protection against writing (`protect::blocking`, or `room.protected` in its answer) is
/// passed over unwritten and counted in `protected`, without a line in the log; a later run finds
/// it again once the protection is lifted. Answers `{archiveTasks, tnef, imported, cutFailures,
/// failed, protected, firstFailure, failedCuts, referenced, more, next}` (`next` null once
/// everything was walked).
pub fn upgrade_inbox(
    host: &dyn Host,
    imported: bool,
    after: Option<&str>,
    budget: &crate::work::Budget,
) -> Result<Value, String> {
    let (phase0, start) = cursor(after)?;
    let start_of = |i: usize| if i == phase0 { start.clone() } else { None };
    let (mut tasks, mut tnef, mut done_imported, mut failed) = (0, 0, 0, 0);
    let mut first: Option<Value> = None;
    // one item: its operations (or the error that kept them from being made) in a transaction of
    // its own; an item the kernel refuses, or whose operations could not be made, is counted and
    // the walk goes on. When the kernel has no room for another transaction the walk stops before
    // the item (`Stop`), which the next call takes up
    // an item whose operations the kernel would refuse for a protection is passed over unwritten
    // and counted (`protected`), without a line in the log: it waits for the protection to go
    let mut protected = 0;
    let mut try_order = |id: &str, ops: Result<Vec<Value>, String>, n: &mut usize| {
        let r = match ops {
            Ok(ops) if ops.is_empty() => return Ok(Step::Go),
            Ok(ops) if crate::protect::blocking(host, &ops).is_some() => {
                protected += 1;
                return Ok(Step::Go);
            }
            Ok(ops) => crate::tx::alone(host, &Value::Array(ops), budget).map(|_| ()),
            Err(e) => Err(e),
        };
        match r {
            Ok(()) => *n += 1,
            Err(e) if crate::tx::busy(&e) => return Ok(Step::Stop),
            Err(e) if crate::protect::is_protected(&e) => protected += 1,
            Err(e) => {
                failed += 1;
                eprintln!("mail: the upgrade passed over {id} ({e})");
                if first.is_none() {
                    first = Some(crate::mailbox::failure_entry(host, "id", id, &e));
                }
            }
        }
        Ok::<Step, String>(Step::Go)
    };
    let mut no_room = 0;
    // archive tasks left because a live reference points at them
    let mut referenced = 0;
    let mut stopped: Option<(usize, Option<String>)> = None;
    if phase0 == 0 {
        let w = walk(
            host,
            budget,
            crate::ARCHIVE_TASK,
            "status.exists()",
            start_of(0),
            |t, _| {
                let Ok(tv) = host.get_as_system(t) else {
                    return Ok(Step::Go);
                };
                // a task a live reference of another module points at is not deleted (its
                // transaction would be refused at the end): it stays for a later run
                let (held, unanswered) =
                    crate::release::split(&crate::release::blocked(host, &[t.to_string()])?);
                if !held.is_empty() {
                    referenced += 1;
                    return Ok(Step::Go);
                }
                // the kernel could not tell what points at it: a failure, not a reference
                if let Some((_, e)) = unanswered {
                    return try_order(t, Err(e), &mut tasks);
                }
                let mut ops = vec![];
                if let Some(mail) = refs(&tv, "source").into_iter().next()
                    && let Ok(mv) = host.get_as_system(&mail)
                {
                    if is_frozen(&mv) {
                        let has_pdf = !refs(&mv, "archivePdf").is_empty()
                            || !refs(&mv, "archiveCopies").is_empty();
                        if !has_pdf {
                            let Some(room) = crate::freeze::room_of_mail(host, &mv) else {
                                // the task stays until the room of the mail can be told
                                no_room += 1;
                                return Ok(Step::Go);
                            };
                            // one PDF per task, named after it
                            let p = crate::local_name("pdf", t);
                            ops.push(json!({ "op": "create", "ref": p, "room": room, "types": { crate::ARCHIVE: { "state": "open" } } }));
                            ops.push(json!({ "op": "link", "reference": crate::LINK_ARCHIVE_SOURCE, "from": p, "to": mail }));
                        }
                    } else if archive_wanted(&mv) {
                        ops.push(order_op(host, &mail, ARCHIVE_ORDER));
                    }
                }
                ops.push(json!({ "op": "delete", "id": t }));
                try_order(t, Ok(ops), &mut tasks)
            },
        )?;
        stopped = w.map(|c| (0, c));
    }
    let tnef_room = crate::work::room_id(host, crate::work::WORK_TNEF).ok();
    if stopped.is_none() && phase0 <= 1 {
        let w = walk(host, budget, MAIL, "@tnefStock", start_of(1), |m, _| {
            let Ok(mv) = host.get_as_system(m) else {
                return Ok(Step::Go);
            };
            let ops = (|| -> Result<Vec<Value>, String> {
                let mut ops = vec![
                    json!({ "op": "update", "id": m, "types": { MAIL: { "waitsFor": null } } }),
                ];
                let mut ordered = false;
                for (a, av) in crate::freeze::attachments_of(host, m)? {
                    if !crate::tnef::stock_waits(&av) {
                        continue;
                    }
                    ordered = true;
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
                        m,
                        "stock",
                        None,
                        crate::freeze::mail_attr(&mv, "folder"),
                    ));
                }
                if !ordered {
                    // nothing left to unpack: the mail goes on as its other inbox work allows
                    let others = inbox_pending(host, m, &mv, &[])?;
                    ops.extend(inbox_done_ops(host, m, &mv, others));
                }
                Ok(ops)
            })();
            try_order(m, ops, &mut tnef)
        })?;
        stopped = w.map(|c| (1, c));
    }
    if imported && stopped.is_none() && phase0 <= 2 {
        let w = walk_imported(
            host,
            budget,
            start_of(2),
            &mut done_imported,
            &mut try_order,
        )?;
        stopped = w.map(|c| (2, c));
    }
    let (mut cut_failures, mut failed_cuts) = (0, 0);
    if imported && stopped.is_none() {
        let w = walk(
            host,
            budget,
            crate::CUT_RECORD,
            FAILED_CUTS,
            start_of(3),
            |m, _| {
                let Ok(mv) = host.get_as_system(m) else {
                    return Ok(Step::Go);
                };
                let cut = part(&mv, crate::CUT_RECORD);
                let attr = |k: &str| cut.and_then(|a| a.get(k));
                if attr("cutStatus").and_then(Value::as_str) != Some("failed") {
                    return Ok(Step::Go);
                }
                // reported before the record is written (the kernel refuses `fail` on an object the
                // open order wrote); a failure the kernel holds already is that report. The kernel
                // takes at most `MAX_FAILURE_MESSAGE` characters (else `failure.bad_message`)
                let message: String = attr("cutError")
                    .and_then(Value::as_str)
                    .filter(|e| !e.trim().is_empty())
                    .unwrap_or(
                        "cutting this mail was given up by an earlier version of the mail module",
                    )
                    .trim()
                    .chars()
                    .take(MAX_FAILURE_MESSAGE)
                    .collect();
                let report = json!({ "type": crate::CUT_RECORD, "message": message, "final": true,
                "tool": "mail", "toolVersion": env!("CARGO_PKG_VERSION") });
                // write-protected: `fail` answers `room.protected` (kernel 0.13.0-beta.7), and the
                // record could not be opened either; the mail waits for the protection to go
                if crate::protect::protected_by(&mv).is_some() {
                    return try_order(
                        m,
                        Err(crate::protect::protected_error(
                            crate::protect::protected_by(&mv).unwrap_or_default(),
                            "write",
                            m,
                        )),
                        &mut cut_failures,
                    );
                }
                match host.fail_as_system(m, &report) {
                    Ok(_) => {}
                    Err(e) if crate::mailbox::error_id(&e).as_deref() == Some("failure.open") => {}
                    Err(e) if crate::tx::busy(&e) => return Ok(Step::Stop),
                    // refused for a protection: counted as such by `try_order`, not as failed
                    Err(e) if crate::protect::is_protected(&e) => {
                        return try_order(m, Err(e), &mut cut_failures);
                    }
                    Err(e) => {
                        failed_cuts += 1;
                        return try_order(m, Err(e), &mut cut_failures);
                    }
                }
                // `fail` wrote the mail in an order of its own (the kernel's failure part, a new
                // version): the record is opened against the mail as it is now, read again
                let mv = match host.get_as_system(m) {
                    Ok(v) => v,
                    Err(e) => {
                        failed_cuts += 1;
                        return try_order(m, Err(e), &mut cut_failures);
                    }
                };
                let attr = |k: &str| part(&mv, crate::CUT_RECORD).and_then(|a| a.get(k));
                // opened again as `retryCut` does: the kernel's failure holds the mail until it is
                // retried or discarded
                let round = attr("cutRound").and_then(Value::as_u64).unwrap_or(0).max(1) + 1;
                let op = json!({ "op": "update", "id": m, "types": { crate::CUT_RECORD: {
                "cutStatus": null, "cutTries": null, "cutRetryAfter": null, "cutError": null,
                "cutRestarts": null, "cutGroups": null, "cutKey": null, "cutTotals": null,
                "cutRound": round } } });
                let order = match mv.get("_version").and_then(Value::as_i64) {
                    Some(v) => json!({ "ops": [op], "expectVersions": { m: v } }),
                    None => json!([op]),
                };
                let step = match crate::tx::alone(host, &order, budget) {
                    Ok(_) => {
                        cut_failures += 1;
                        Step::Go
                    }
                    Err(e) if crate::tx::busy(&e) => Step::Stop,
                    Err(e) => {
                        failed_cuts += 1;
                        try_order(m, Err(e), &mut cut_failures)?
                    }
                };
                Ok(step)
            },
        )?;
        stopped = w.map(|c| (3, c));
    }
    let more = stopped.is_some();
    let next = stopped.map(|(i, c)| format!("{}:{}", PHASES[i], c.unwrap_or_default()));
    failed += no_room;
    if failed > 0 {
        eprintln!("mail: upgrading the inbox work left {failed} item(s) for a later run");
    }
    Ok(json!({
        "archiveTasks": tasks,
        "tnef": tnef,
        "imported": done_imported,
        "cutFailures": cut_failures,
        "failed": failed,
        "protected": protected,
        "firstFailure": first,
        "failedCuts": failed_cuts,
        "referenced": referenced,
        "more": more,
        "next": next,
    }))
}
