//! Sending as an order on the mail (since 0.16): a mail is sent by attaching `mail:SendOrder` to
//! it, and what happened to it is kept in its `mail:SendLog`. The sending drone finds the orders by
//! the filters `needsSend` (wake-up) and `readyToSend` (the send window: the first ten orders per
//! mailbox, single mails before the mails of campaigns, then by `since`, without orders whose
//! failure is open, whose last attempt is unclear or whose campaign is paused or cancelled), locks
//! one by `write` on `mail:SendOrder` and reports on it:
//!
//! * `sendJob {id}` hands out the message and the number of the next attempt;
//! * `beginAttempt {id, attempt}` notes that the drone begins it (`started`), before it talks SMTP;
//! * `recordAttempt {id, attempt, result, …}` records the attempt in the send log: `sent` ends the
//!   order and settles the mail as sent; `retry` only records it (the drone then reports the
//!   failed attempt to the kernel, which counts, lets the order wait and attaches
//!   `mail:SendOrderFailure` after the fifth); `failed` with `final` ends the order with the
//!   outcome `failed` (see `FINAL_FAILURE_ENDS_ORDER`); `unclear` (the drone found `started` without
//!   a journal of its own) sends again at once with `resendIfUnclear`, else holds the order for a
//!   person (`resolveUnclear`).
//!
//! Every report takes `started` off. Attempts are numbered per mail, over all its orders
//! (`lastAttempt` of the send log); a report with another number than the one handed out is
//! `mail.stale_attempt` and changes nothing, the same report again answers as the first time.
//!
//! `withdrawSending` (and `cancelSend` for such a mail) detaches the order with the outcome
//! `withdrawn`. Nobody else detaches it (`checkModuleOnly`) but the kernel, in its own identity,
//! when an administrator discards its failure: the hook `onSendOrderDetached` then writes the
//! outcome `failed` (with an `unclear` entry for an attempt begun and never reported), or settles
//! the mail as sent when a late report said so. `checkSending` (transaction hook) refuses an order
//! that would end in an inconsistent state. `upgradeStock` and the schedule `convertStock` turn
//! the queued, failed and cancelled mails of earlier versions into orders and send logs.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use crate::import::part;
use crate::send::{attr_list, attr_str, bad, envelope, id_param, refs, stamp, str_param};
use crate::{Host, MAIL, MAILBOX, clean, error};

/// The order to send a mail, attached to it while it waits for the drone.
pub const SEND_ORDER: &str = "mail:SendOrder";
/// What happened to the sending of a mail, attached with its first order and kept.
pub const SEND_LOG: &str = "mail:SendLog";
/// The failure type the kernel attaches to an order after its last attempt (`@retries(5)`).
pub const SEND_FAILURE: &str = "mail:SendOrderFailure";
/// The right of the sending drone at an order: it locks the mail by it.
pub const MAY_LOCK: &str = "write@mail:SendOrder";
/// The marker the sending drone may create in its work room (`mail:Report`, profile
/// `mail-smtp:dispatcher`): asked at the room when the drone's right at the mail ended with its
/// order.
pub const REPORT_MARKER: &str = "create@mail:Report";

/// Orders of the send window per mailbox (`first` of `readyToSend`; the kernel takes one number
/// for every mailbox, so `sendWindow` of a mailbox does not narrow it).
pub const SEND_WINDOW: usize = 10;

/// Whether a final failure of the server (`recordAttempt` with `failed` and `final`, a 5xx answer)
/// ends the order in the same call, with the outcome `failed` and without a failure of the kernel.
/// The kernel lets a module detach its own processing type while no failure of it hangs; the drone
/// then does not report the failure to the kernel. With `false` such a report is only recorded in
/// the send log, and the drone reports the failure to the kernel with `final` (it then stands in
/// the failure list of the administrators until discarded, and the hook `onSendOrderDetached`
/// writes `failed`).
pub const FINAL_FAILURE_ENDS_ORDER: bool = true;

/// Outcomes that close an order: the send log names one once the order is detached.
const CLOSED: [&str; 3] = ["sent", "failed", "withdrawn"];

/// The attributes of the mail's order, when it carries one.
pub fn order_of(view: &Value) -> Option<&Map<String, Value>> {
    part(view, SEND_ORDER)
}

/// The attributes of the mail's send log, when it has one.
pub fn log_of(view: &Value) -> Option<&Map<String, Value>> {
    part(view, SEND_LOG)
}

/// Whether the mail carries an order to send it.
pub fn has_order(view: &Value) -> bool {
    order_of(view).is_some()
}

/// Whether the kernel's failure of the order hangs at the mail (not resolved yet).
pub fn failure_open(view: &Value) -> bool {
    part(view, SEND_FAILURE).is_some()
}

/// The outcome of the last order (`sent`, `failed`, `withdrawn`, `unclear`), if any.
pub fn outcome(view: &Value) -> Option<String> {
    log_of(view).and_then(|l| attr_str(l, "outcome"))
}

/// Whether the mail was sent: by its send log, or (mails of earlier versions) by `sendStatus`.
pub fn is_sent(view: &Value) -> bool {
    outcome(view).as_deref() == Some("sent")
        || part(view, MAIL)
            .and_then(|a| a.get("sendStatus"))
            .and_then(Value::as_str)
            == Some("sent")
}

/// The end of the wait for bounces of a mail sent now: `bounceWait` of its mailbox (read as the
/// carrier), else 30 days.
fn bounce_until(host: &dyn Host, sv: &Value) -> String {
    let mailbox = refs(sv, "mailbox")
        .into_iter()
        .next()
        .and_then(|m| host.get_as_system(&m).ok());
    crate::inbox::bounce_until(host, mailbox.as_ref())
}

fn last_attempt(view: &Value) -> i64 {
    log_of(view)
        .and_then(|l| l.get("lastAttempt"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn entries(view: &Value) -> Vec<Value> {
    log_of(view)
        .and_then(|l| l.get("entries"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The account the kernel writes in when it acts itself (discarding a failure, cleaning up a
/// module), the nil id.
pub const KERNEL_ACCOUNT: &str = "00000000-0000-0000-0000-000000000000";

/// Whether the kernel itself makes the current order (no account of its own).
pub fn is_kernel(host: &dyn Host) -> bool {
    host.me().is_ok_and(|m| m == KERNEL_ACCOUNT)
}

/// The attempt the drone noted as begun (`started.attempt`), if any.
fn started(view: &Value) -> Option<i64> {
    order_of(view)
        .and_then(|o| o.get("started"))
        .and_then(|s| s.get("attempt"))
        .and_then(Value::as_i64)
}

/// The sending state of a mail, derived from its order, the kernel's failure and its send log:
/// `failing` (the kernel's failure hangs), `unclear`, `sending` (an attempt begun), `waiting`, else
/// the outcome of the last order (`sent`, `failed`, `withdrawn`), else what earlier versions wrote
/// in `sendStatus` (`queued`, `sent`, `failed`, `cancelled`; `draft` counts as none).
pub fn sending_state(view: &Value) -> Option<String> {
    if let Some(o) = order_of(view) {
        let s = if failure_open(view) {
            "failing"
        } else if o.get("unclearAt").is_some_and(|v| !v.is_null()) {
            "unclear"
        } else if started(view).is_some() {
            "sending"
        } else {
            "waiting"
        };
        return Some(s.to_string());
    }
    outcome(view).or_else(|| {
        part(view, MAIL)
            .and_then(|a| attr_str(a, "sendStatus"))
            .filter(|s| s != "draft")
    })
}

/// The operations that place a mail for sending as the module's carrier: the order (attached, or
/// filled in when the caller attached it already) and its send log (attached with the first order,
/// else cleared of the last outcome). `view` is the mail as the carrier reads it. `since` is when
/// the order counts as placed (now, or `queuedAt` of a mail of earlier versions).
pub(crate) fn place_ops(
    host: &dyn Host,
    id: &str,
    view: &Value,
    lane: &str,
    since: &str,
    resend_if_unclear: bool,
) -> Vec<Value> {
    // a mail of a campaign waits behind the single mails of its mailbox
    let bulk = part(view, MAIL)
        .and_then(|a| attr_str(a, "campaign"))
        .is_some();
    place_ops_with(host, id, view, lane, since, bulk, resend_if_unclear)
}

/// `place_ops` with `bulk` given (for a mail created in the same order, which `view` does not show
/// yet: `Value::Null`).
pub(crate) fn place_ops_with(
    host: &dyn Host,
    id: &str,
    view: &Value,
    lane: &str,
    since: &str,
    bulk: bool,
    resend_if_unclear: bool,
) -> Vec<Value> {
    let order =
        json!({ "since": since, "bulk": bulk, "lane": lane, "resendIfUnclear": resend_if_unclear });
    let mut ops = vec![];
    if has_order(view) {
        let mut o = order.clone();
        o["started"] = Value::Null;
        o["startedAt"] = Value::Null;
        o["unclearAt"] = Value::Null;
        ops.push(json!({ "op": "update", "id": id, "types": { SEND_ORDER: o } }));
    } else {
        ops.push(json!({ "op": "attach", "id": id, "type": SEND_ORDER, "values": order }));
    }
    let now = stamp(host.now());
    let mut log = Map::new();
    if let Ok(me) = host.me() {
        log.insert("placedBy".into(), json!(me));
    }
    log.insert("placedAt".into(), json!(now));
    if log_of(view).is_some() {
        for k in ["outcome", "outcomeAt", "confirmedBy"] {
            log.insert(k.into(), Value::Null);
        }
        ops.push(json!({ "op": "update", "id": id, "types": { SEND_LOG: log } }));
    } else {
        ops.push(json!({ "op": "attach", "id": id, "type": SEND_LOG, "values": log }));
    }
    ops
}

/// The operation that closes the mail's send log with an outcome (attaching the log when a mail of
/// earlier versions has none), with an attempt entry added when given.
fn close_log_op(
    host: &dyn Host,
    id: &str,
    view: &Value,
    outcome: &str,
    entry: Option<&Value>,
    extra: &[(&str, Value)],
) -> Value {
    let mut log = Map::new();
    log.insert("outcome".into(), json!(outcome));
    log.insert("outcomeAt".into(), json!(stamp(host.now())));
    if let Some(e) = entry {
        add_entry(&mut log, view, e);
    }
    for (k, v) in extra {
        log.insert((*k).into(), v.clone());
    }
    if log_of(view).is_some() {
        json!({ "op": "update", "id": id, "types": { SEND_LOG: log } })
    } else {
        json!({ "op": "attach", "id": id, "type": SEND_LOG, "values": log })
    }
}

/// Puts an attempt entry into the send log values, and its number into `lastAttempt`.
fn add_entry(log: &mut Map<String, Value>, view: &Value, entry: &Value) {
    let mut list = entries(view);
    list.push(entry.clone());
    log.insert("entries".into(), Value::Array(list));
    if let Some(n) = entry.get("attempt").and_then(Value::as_i64) {
        log.insert("lastAttempt".into(), json!(n));
    }
}

fn not_waiting(id: &str, view: Option<&Value>) -> String {
    let status = view.and_then(|v| part(v, MAIL).and_then(|a| attr_str(a, "sendStatus")));
    error(
        "mail.not_waiting",
        "the mail carries no order to send it",
        json!({ "id": id, "sendStatus": status, "hint": "take mails from the filter readyToSend; a mail queued by an earlier version is sent once upgradeStock made it an order" }),
    )
}

fn not_dispatcher(id: &str) -> String {
    error(
        "mail.not_dispatcher",
        "the mail is not waiting for you",
        json!({ "id": id, "hint": "take mails from the filter readyToSend, as the sending drone (profile mail-smtp:dispatcher)" }),
    )
}

fn stale(id: &str, attempt: i64, expected: i64) -> String {
    error(
        "mail.stale_attempt",
        "the attempt is not the one the mail waits for",
        json!({ "id": id, "attempt": attempt, "expected": expected, "hint": "ask sendJob again for the current attempt" }),
    )
}

fn attempt_param(params: &Value) -> Result<i64, String> {
    params
        .get("attempt")
        .and_then(Value::as_i64)
        .filter(|n| *n >= 1)
        .ok_or_else(|| {
            bad(
                "attempt",
                "attempt must be a whole number from 1",
                "give the attempt sendJob handed out",
            )
        })
}

/// Writes `ops` as the carrier, expecting the version of the mail read before: two drones holding
/// the same mail (an expired lock) cannot both record.
fn order_expecting(host: &dyn Host, id: &str, view: &Value, ops: Vec<Value>) -> Result<(), String> {
    let ops = Value::Array(ops);
    match view.get("_version").and_then(Value::as_i64) {
        Some(v) => host.order_as_system(&json!({ "ops": ops, "expectVersions": { id: v } }))?,
        None => host.order_as_system(&ops)?,
    };
    Ok(())
}

/// The mail a drone reports on: the caller holds `write` on its order (profile
/// `mail-smtp:dispatcher`), and the mail as the carrier reads it. A mail whose order ended (sent,
/// or failed for good) no longer carries the right: then the caller's right in the work room
/// `mail-work/smtp` counts, so that a report repeated after the end is answered (`repeated`, or
/// `mail.not_waiting`) instead of refused. The work room is asked for `create@mail:Report`, the
/// marker the sending drone holds there (as `sent` of earlier versions asks), never `write`.
fn drone_mail(host: &dyn Host, id: &str) -> Result<Value, String> {
    let at_mail = host.may(id, MAY_LOCK)?;
    if !at_mail {
        // the right at the mail taken away by a protection of its room: the kernel's
        // `room.protected` reaches the drone, which reports again later
        if let Some(e) = crate::protect::refusal(host, id, MAY_LOCK) {
            return Err(e);
        }
        let room = crate::work::room_id(host, crate::work::WORK_SMTP)?;
        if !host.may(&room, REPORT_MARKER)? {
            return Err(
                crate::protect::refusal_at_work_room(host, &room, id, REPORT_MARKER)
                    .unwrap_or_else(|| not_dispatcher(id)),
            );
        }
    }
    let sv = host.get_as_system(id).map_err(|_| not_dispatcher(id))?;
    // with the right only at the work room, an order that still hangs is not the caller's
    if !at_mail && has_order(&sv) {
        return Err(not_dispatcher(id));
    }
    if part(&sv, MAIL).is_none() {
        return Err(error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": id, "hint": "give the id of a mail:Mail" }),
        ));
    }
    Ok(sv)
}

/// `sendJob {id}`: what the sending drone needs for one mail whose order it locked: `{attempt, eml,
/// messageId, rcpt, mailbox: {id, smtpServer, smtpSecurity, account, secretRef, sendFrom, rate},
/// sentCopy: {wanted, folder}, resendIfUnclear, started?, sendRate}`. `attempt` is the number of
/// the next attempt (the drone reports under it); `started` the attempt an earlier holder noted as
/// begun without reporting it (then the drone reports `unclear`, unless it holds a journal of its
/// own). `eml` is the stored message (base64), sent unchanged; `rcpt` the envelope recipients
/// (`to`, `cc` and `bcc` as fixed when the mail was placed, never the header lines); `sentCopy.wanted`
/// is the mailbox's `appendSent` and not a mail of a mailing (`folder` null: the drone finds the
/// server's sent folder). It writes only when it answers `send: false` (the mail reported sent
/// already, or an unreported attempt set unclear for a mailbox without SMTP server). The caller needs `write` on the order (else
/// `mail.not_dispatcher`); a mail without one is `mail.not_waiting`, a retired mailbox
/// `mail.mailbox_retired`, a mail of a cancelled campaign `mail.campaign_cancelled` and of a paused
/// one `mail.campaign_paused` (the drone releases its lock and reports nothing). A refusal that is
/// final for the mail (`mail.no_recipient`, `mail.no_sender`, `mail.no_smtp`) carries `params.attempt` (the next
/// attempt) and `params.final: true`: the drone reports `recordAttempt {attempt, result: "failed",
/// final: true}` under that number, without `beginAttempt` and without the kernel's `fail`; on a
/// refusal without `final` it releases its lock and reports nothing.
pub fn send_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mail whose order you locked")?;
    let sv = drone_mail(host, &id)?;
    let Some(order) = order_of(&sv) else {
        return Err(not_waiting(&id, Some(&sv)));
    };
    if !failure_open(&sv) && outcome(&sv).as_deref() == Some("sent") {
        // reported sent while its failure hung, and offered again after the failure was resolved
        // otherwise than by a discard: it is not sent twice. The order ends here as after the
        // report (order detached, the mail settled and frozen); the answer carries no message.
        // (An error would undo these writes.)
        let mut ops = vec![json!({ "op": "detach", "id": id, "type": SEND_ORDER })];
        let (more, warnings) = crate::send::settle_sent_ops(host, &id)?;
        ops.extend(more);
        order_expecting(host, &id, &sv, ops)?;
        let mut out = json!({ "mail": id, "state": "sent", "send": false,
            "hint": "the mail was reported sent already: release the lock, send nothing" });
        if !warnings.is_empty() {
            out["warnings"] = json!(warnings);
        }
        return Ok(out);
    }
    if failure_open(&sv) || order.get("unclearAt").is_some_and(|v| !v.is_null()) {
        return Err(error(
            "mail.not_waiting",
            "the order waits for a person",
            json!({ "id": id, "state": sending_state(&sv), "hint": "take mails from the filter readyToSend" }),
        ));
    }
    let attrs = part(&sv, MAIL).cloned().unwrap_or_default();
    // a refusal final for the mail names the attempt the drone reports it failed under
    let next = last_attempt(&sv) + 1;
    let mb = attr_str(order, "lane")
        .or_else(|| refs(&sv, "mailbox").into_iter().next())
        .ok_or_else(|| {
            error(
                "mail.no_sender",
                "the mail belongs to no mailbox",
                json!({ "id": id, "attempt": next, "final": true, "hint": "report recordAttempt with this attempt, result failed and final, without beginAttempt" }),
            )
        })?;
    let mbv = host.get_as_system(&mb).map_err(|_| {
        error(
            "mail.not_a_mailbox",
            "the mailbox of the mail cannot be read",
            json!({ "id": mb, "mail": id, "hint": "report this to the operator of the instance" }),
        )
    })?;
    let mb_attrs = part(&mbv, MAILBOX).cloned().unwrap_or_default();
    crate::channel::refuse_retired(host, &mb)?;
    if let Some(c) = attr_str(&attrs, "campaign")
        && let Some(k) = crate::campaign::find_campaign(host, &c, &mb)?
    {
        if k.cancelled {
            return Err(crate::campaign::cancelled_error(&c, &mb));
        }
        if k.paused {
            // the kernel counts attempts and waiting times: the drone releases its lock, and the
            // order leaves the window while the campaign is paused
            return Err(error(
                "mail.campaign_paused",
                "the campaign of the mail is paused",
                json!({ "campaign": c, "mailbox": mb, "id": id, "hint": "release the lock and report nothing: the order leaves the send window until the campaign is resumed" }),
            ));
        }
    }
    // no job without the mailbox's SMTP server (removed after the mail was queued, or queued by an
    // earlier version that did not ask): the drone has no default to fall back on, so the refusal
    // is final and the drone reports the attempt failed. An attempt an earlier holder began and
    // never reported may have gone out, though: that one is recorded unclear here, never resent,
    // and waits for a person (failing it would invite sending the mail a second time)
    if attr_str(&mb_attrs, "smtpServer").is_none()
        && let Some(s) = order.get("started").filter(|s| s.is_object())
    {
        // `beginAttempt` noted it under the next number; never count backwards
        let attempt = s
            .get("attempt")
            .and_then(Value::as_i64)
            .unwrap_or(next)
            .max(next);
        let entry = entry_of(
            host,
            &json!({ "errorId": "mail.no_smtp", "message": "begun and never reported; the mailbox has no SMTP server now" }),
            attempt,
            "unclear",
        );
        let ops = vec![
            close_log_op(host, &id, &sv, "unclear", Some(&entry), &[]),
            json!({ "op": "update", "id": id, "types": { SEND_ORDER: { "started": null, "startedAt": null, "unclearAt": stamp(host.now()) } } }),
        ];
        order_expecting(host, &id, &sv, ops)?;
        return Ok(json!({ "mail": id, "state": "unclear", "send": false,
            "hint": "the mailbox has no SMTP server and an earlier attempt was begun but never reported: release the lock, send nothing; a person decides" }));
    }
    if attr_str(&mb_attrs, "smtpServer").is_none() {
        return Err(error(
            "mail.no_smtp",
            "the mailbox has no SMTP server",
            json!({ "id": id, "mailbox": mb, "attempt": next, "final": true, "hint": "report recordAttempt with this attempt, result failed and final, without beginAttempt; set smtpServer of the mailbox and send the mail again" }),
        ));
    }
    let fixed = attr_list(&attrs, "recipients");
    let rcpt = if fixed.is_empty() {
        envelope(
            &attr_list(&attrs, "to"),
            &attr_list(&attrs, "cc"),
            &attr_list(&attrs, "bcc"),
        )
    } else {
        envelope(&fixed, &[], &[])
    };
    if rcpt.is_empty() {
        return Err(error(
            "mail.no_recipient",
            "the mail has no recipient",
            json!({ "id": id, "attempt": next, "final": true, "hint": "report recordAttempt with this attempt, result failed and final, without beginAttempt" }),
        ));
    }
    let eml = host.content(&id)?;
    let rate = mb_attrs
        .get("sendRate")
        .and_then(Value::as_i64)
        .filter(|r| *r >= 1)
        .unwrap_or(crate::send::DEFAULT_SEND_RATE);
    // `sentCopy` of the mail decides where it is set; missing: as `archive`, none for a mail
    // stored finished (`prerendered`) or of a mailing
    let rendered = crate::guard::marked_finished(&attrs) || attr_str(&attrs, "campaign").is_some();
    let copy = attrs
        .get("sentCopy")
        .and_then(Value::as_bool)
        .unwrap_or(!rendered);
    let wanted = mb_attrs.get("appendSent").and_then(Value::as_bool) == Some(true) && copy;
    let mut out = json!({
        "attempt": next,
        "eml": B64.encode(&eml),
        "messageId": attr_str(&attrs, "messageId"),
        "rcpt": rcpt,
        "mailbox": {
            "id": mb,
            "smtpServer": attr_str(&mb_attrs, "smtpServer"),
            "smtpSecurity": attr_str(&mb_attrs, "smtpSecurity"),
            "account": attr_str(&mb_attrs, "smtpAccount").or_else(|| attr_str(&mb_attrs, "account")),
            "secretRef": attr_str(&mb_attrs, "smtpCredentialRef").or_else(|| attr_str(&mb_attrs, "credentialRef")),
            "sendFrom": crate::send::sender_of(&mb_attrs),
            "rate": rate,
        },
        "sentCopy": { "wanted": wanted, "folder": null },
        // what the order will do with an unclear attempt: send again at once only once
        "resendIfUnclear": order.get("resendIfUnclear").and_then(Value::as_bool) == Some(true)
            && order.get("resentAt").is_none_or(Value::is_null),
        "sendRate": rate,
    });
    if let Some(s) = order.get("started").filter(|s| s.is_object()) {
        out["started"] = s.clone();
    }
    Ok(out)
}

/// `beginAttempt {id, attempt}`: the drone notes that it begins the attempt `sendJob` handed out,
/// before it talks to the server (`started` at the order and `begun` in the send log, as the
/// carrier). The same call again answers `repeated`; another number is `mail.stale_attempt`, as is
/// a call while another attempt is noted; an order reported sent already is `mail.not_waiting`.
/// Returns `{mail, attempt, started}`.
pub fn begin_attempt(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mail whose order you locked")?;
    let attempt = attempt_param(params)?;
    let sv = drone_mail(host, &id)?;
    if !has_order(&sv) || outcome(&sv).as_deref() == Some("sent") {
        return Err(not_waiting(&id, Some(&sv)));
    }
    let next = last_attempt(&sv) + 1;
    if started(&sv) == Some(attempt) && attempt == next {
        return Ok(
            json!({ "mail": id, "attempt": attempt, "started": order_of(&sv).and_then(|o| o.get("started")), "repeated": true }),
        );
    }
    if attempt != next || started(&sv).is_some() {
        return Err(stale(&id, attempt, next));
    }
    let s = json!({ "attempt": attempt, "at": stamp(host.now()) });
    // noted at the order (the drone's next holder sees it) and in the send log (it stays when the
    // order goes, so that a discard tells an attempt begun and never reported)
    let log_op = if log_of(&sv).is_some() {
        json!({ "op": "update", "id": id, "types": { SEND_LOG: { "begun": s } } })
    } else {
        json!({ "op": "attach", "id": id, "type": SEND_LOG, "values": { "begun": s } })
    };
    order_expecting(
        host,
        &id,
        &sv,
        vec![
            json!({ "op": "update", "id": id, "types": { SEND_ORDER: { "started": s, "startedAt": s["at"] } } }),
            log_op,
        ],
    )?;
    Ok(json!({ "mail": id, "attempt": attempt, "started": s }))
}

/// A short text of a report, on one line and cut to `max` bytes.
fn short(params: &Value, key: &str, max: usize) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty())
        .map(|s| clean::cut_bytes(&s, max).to_string())
}

/// The recipients the server refused while it took the mail (`rejected`), for the send log
/// attribute of the last attempt.
fn rejected_attr(params: &Value) -> Vec<(&'static str, Value)> {
    let list: Vec<String> = params
        .get("rejected")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(clean::line)
                .filter(|s| !s.is_empty())
                .take(100)
                .collect()
        })
        .unwrap_or_default();
    vec![("rejected", json!(list))]
}

/// The send log entry of a report.
fn entry_of(host: &dyn Host, params: &Value, attempt: i64, result: &str) -> Value {
    let mut e = json!({ "attempt": attempt, "at": stamp(host.now()), "result": result });
    if let Some(a) = short(params, "serverAnswer", 1000) {
        e["serverAnswer"] = json!(a);
    }
    if let Some(a) = short(params, "errorId", 100) {
        e["errorId"] = json!(a);
    }
    if let Some(a) = short(params, "message", 1000) {
        e["message"] = json!(a);
    }
    if let Some(c) = params
        .get("sentCopy")
        .and_then(Value::as_str)
        .filter(|c| matches!(*c, "ok" | "failed" | "skipped"))
    {
        e["sentCopy"] = json!(c);
    }
    let rejected: Vec<String> = params
        .get("rejected")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(clean::line)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if !rejected.is_empty() {
        e["rejected"] = json!(clean::cut_bytes(&rejected.join(", "), 2000));
    }
    e
}

/// The operations that make the mail sent: the send log closed `sent` (with the entry, or by whom
/// it was confirmed), the order detached, `sentAt` set and `sendStatus` of earlier versions ended,
/// then what every sent mail gets (`settle_sent_ops`). Returns the operations and the warnings.
fn sent_ops(
    host: &dyn Host,
    id: &str,
    sv: &Value,
    entry: Option<&Value>,
    confirmed_by: Option<&str>,
    at: &str,
    more: &[(&str, Value)],
) -> Result<(Vec<Value>, Vec<Value>), String> {
    let mut extra: Vec<(&str, Value)> = confirmed_by
        .map(|c| vec![("confirmedBy", json!(c))])
        .unwrap_or_default();
    extra.extend(more.iter().cloned());
    extra.push(("bounceUntil", json!(bounce_until(host, sv))));
    let mut ops = vec![
        close_log_op(host, id, sv, "sent", entry, &extra),
        json!({ "op": "detach", "id": id, "type": SEND_ORDER }),
        json!({ "op": "update", "id": id, "types": { MAIL: { "sentAt": at, "sendStatus": null } } }),
    ];
    let (more, warnings) = crate::send::settle_sent_ops(host, id)?;
    ops.extend(more);
    Ok((ops, warnings))
}

/// `at` of a report (RFC 3339), else now.
fn at_param(host: &dyn Host, params: &Value) -> Result<String, String> {
    Ok(match str_param(params, "at") {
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
    })
}

/// Reports `not_sent` in a row after the first that `recordAttempt` takes (`repeats`); the next is
/// `mail.report_to_kernel`.
pub const NOT_SENT_REPEATS: i64 = 20;

/// `recordAttempt {id, attempt, result, serverAnswer?, errorId?, message?, final?, sentCopy?,
/// rejected?, at?}`: the drone's report of one attempt, recorded in the send log as the carrier
/// (each report takes `started` off):
/// * `sent`: the outcome `sent` (`rejected` names recipients the server refused while it took
///   the mail for the others), the order detached, `sentAt` (`at`, else now), and the mail settled
///   as sent (letterhead unlinked, archive order; frozen later by the schedule);
/// * `retry`: only the entry; the drone then reports the failed attempt to the kernel (`fail`);
/// * `failed` with `final`: the outcome `failed` and the order detached in the same call, without
///   a failure of the kernel (`FINAL_FAILURE_ENDS_ORDER`); the mail stays open and can be sent
///   again; without `final` as `retry`;
/// * `not_sent` (with `errorId` `setup.*`, for example `setup.login`): the attempt ended before
///   the mail was handed over; the entry `not_sent` (it replaces a `not_sent` entry before it and
///   counts `repeats`), `started` and the send log's `begun` taken off, the number used up
///   (`lastAttempt`), no failure of the kernel (the drone does not report it with `fail`); the
///   order waits; after 20 repeats a further one is `mail.report_to_kernel` (409): the drone
///   reports the attempt as `retry` and to the kernel, which counts it;
/// * `unclear`: with `resendIfUnclear` the entry `resent` and the next attempt at once (`{resend:
///   true, attempt}`: the drone sends again under that number), once per order (`resentAt` at the
///   order): a second unclear attempt of the same order waits for a person; else the outcome
///   `unclear`, and the
///   order waits for a person (`resolveUnclear`); while it waits, `sent` for that unclear attempt
///   (the drone's journal says the server took the mail) counts the mail as sent, as
///   `resolveUnclear` with `sent` would.
///
/// `failed` with `final` needs no `beginAttempt` before it: a refusal of `sendJob` that is final for
/// the mail names the attempt to report it under.
///
/// The same report again answers as the first time (`repeated`); another attempt than the one the
/// mail waits for is `mail.stale_attempt`. Returns `{mail, attempt, result, state}`.
pub fn record_attempt(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mail whose order you locked")?;
    let attempt = attempt_param(params)?;
    let result = match str_param(params, "result").as_deref() {
        Some(r @ ("sent" | "retry" | "failed" | "unclear" | "not_sent")) => r.to_string(),
        _ => {
            return Err(bad(
                "result",
                "result must be sent, retry, failed, unclear or not_sent",
                "report the attempt as sent, retry (a temporary failure), failed (with final for a 5xx), unclear, or not_sent (it ended before the mail was handed over, errorId setup.*)",
            ));
        }
    };
    if result == "not_sent"
        && !str_param(params, "errorId").is_some_and(|e| e.starts_with("setup."))
    {
        return Err(bad(
            "errorId",
            "not_sent needs an errorId of the kind setup.*",
            "name what failed before the mail was handed over, for example setup.login; an attempt that reached the data of the mail is retry, failed or unclear",
        ));
    }
    let fin = params.get("final").and_then(Value::as_bool) == Some(true);
    let sv = drone_mail(host, &id)?;
    let last = last_attempt(&sv);
    // the drone's journal says the server took the mail of the attempt reported unclear, while the
    // order waits for a person: counted as sent, as resolveUnclear (sent) would
    let unclear = order_of(&sv)
        .and_then(|o| o.get("unclearAt"))
        .is_some_and(|v| !v.is_null());
    if unclear && result == "sent" && attempt == last && !failure_open(&sv) {
        let entry = entry_of(host, params, attempt, "sent");
        let at = at_param(host, params)?;
        let (ops, warnings) = sent_ops(
            host,
            &id,
            &sv,
            Some(&entry),
            None,
            &at,
            &rejected_attr(params),
        )?;
        order_expecting(host, &id, &sv, ops)?;
        let mut out = json!({ "mail": id, "attempt": attempt, "result": result, "state": "sent" });
        if !warnings.is_empty() {
            out["warnings"] = json!(warnings);
        }
        return Ok(out);
    }
    if attempt <= last {
        // the same report again: answered as the first time, nothing written
        let same = entries(&sv).iter().any(|e| {
            e.get("attempt").and_then(Value::as_i64) == Some(attempt)
                && match e.get("result").and_then(Value::as_str) {
                    Some("resent") => result == "unclear",
                    Some(r) => r == result,
                    None => false,
                }
        });
        if same {
            let mut out = json!({ "mail": id, "attempt": attempt, "result": result, "state": sending_state(&sv), "repeated": true });
            // an unclear attempt sent again: the same answer as the first time
            let resent = entries(&sv).iter().any(|e| {
                e.get("attempt").and_then(Value::as_i64) == Some(attempt)
                    && e.get("result").and_then(Value::as_str) == Some("resent")
            });
            if resent {
                out["resend"] = json!(true);
                out["attempt"] = json!(attempt + 1);
            }
            return Ok(out);
        }
        return Err(stale(&id, attempt, last + 1));
    }
    if !has_order(&sv) {
        return Err(not_waiting(&id, Some(&sv)));
    }
    if attempt != last + 1 {
        return Err(stale(&id, attempt, last + 1));
    }
    // an order sends again at once after an unclear attempt only once: a second unclear attempt
    // of the same order waits for a person
    let resend = order_of(&sv)
        .and_then(|o| o.get("resendIfUnclear"))
        .and_then(Value::as_bool)
        == Some(true)
        && order_of(&sv)
            .and_then(|o| o.get("resentAt"))
            .is_none_or(Value::is_null);
    let clear_started = || json!({ "op": "update", "id": id, "types": { SEND_ORDER: { "started": null, "startedAt": null } } });
    let mut out = json!({ "mail": id, "attempt": attempt, "result": result });
    let ops = match result.as_str() {
        "sent" => {
            let entry = entry_of(host, params, attempt, "sent");
            let at = at_param(host, params)?;
            if failure_open(&sv) {
                // a late report while the kernel's failure hangs: the mail went out. Recorded, but
                // the order stays until the failure is discarded (the module may not end it then),
                // and the mail is not frozen while it hangs
                out["state"] = json!("sent");
                out["warnings"] = json!([ { "error_id": "mail.failure_open", "params": { "id": id, "hint": "discard the failure in the failure list; the send log says sent" } } ]);
                let mut extra = rejected_attr(params);
                extra.push(("bounceUntil", json!(bounce_until(host, &sv))));
                vec![
                    close_log_op(host, &id, &sv, "sent", Some(&entry), &extra),
                    json!({ "op": "update", "id": id, "types": { MAIL: { "sentAt": at, "sendStatus": null } } }),
                    clear_started(),
                ]
            } else {
                let (ops, warnings) = sent_ops(
                    host,
                    &id,
                    &sv,
                    Some(&entry),
                    None,
                    &at,
                    &rejected_attr(params),
                )?;
                out["state"] = json!("sent");
                if !warnings.is_empty() {
                    out["warnings"] = json!(warnings);
                }
                ops
            }
        }
        "failed" if fin && FINAL_FAILURE_ENDS_ORDER => {
            let entry = entry_of(host, params, attempt, "failed");
            out["state"] = json!("failed");
            vec![
                close_log_op(host, &id, &sv, "failed", Some(&entry), &[]),
                json!({ "op": "detach", "id": id, "type": SEND_ORDER }),
            ]
        }
        "unclear" if resend => {
            let entry = entry_of(host, params, attempt, "resent");
            let mut log = Map::new();
            add_entry(&mut log, &sv, &entry);
            out["state"] = json!("waiting");
            out["resend"] = json!(true);
            out["attempt"] = json!(attempt + 1);
            vec![
                json!({ "op": "update", "id": id, "types": { SEND_LOG: log } }),
                json!({ "op": "update", "id": id, "types": { SEND_ORDER: { "started": null, "startedAt": null, "resentAt": stamp(host.now()) } } }),
            ]
        }
        // the attempt ended before the mail was handed over (no data sent: the login, the
        // connection): recorded, not counted by the kernel; the order waits, and the attempt the
        // drone noted as begun is taken off
        "not_sent" => {
            // the number is used up (`lastAttempt` moves on), but no kernel failure counts it; a
            // run of such reports is one entry (the newest, with `repeats`)
            let mut entry = entry_of(host, params, attempt, "not_sent");
            let mut list = entries(&sv);
            match list.last() {
                Some(l) if l.get("result").and_then(Value::as_str) == Some("not_sent") => {
                    let n = l.get("repeats").and_then(Value::as_i64).unwrap_or(0) + 1;
                    // a setup error that keeps recurring is a failed attempt after all: the
                    // kernel counts it, so the order ends in the failure list instead of waiting
                    // for ever
                    if n > NOT_SENT_REPEATS {
                        return Err(error(
                            "mail.report_to_kernel",
                            "the attempt ended before the mail was handed over too often in a row",
                            json!({ "id": id, "attempt": attempt, "repeats": n - 1, "hint": "report the attempt as retry and report the failure to the kernel (fail on mail:SendOrder); fix the setup error (login, connection) of the mailbox" }),
                        ));
                    }
                    entry["repeats"] = json!(n);
                    *list.last_mut().unwrap() = entry;
                }
                _ => list.push(entry),
            }
            let mut log = Map::new();
            log.insert("entries".into(), Value::Array(list));
            log.insert("lastAttempt".into(), json!(attempt));
            log.insert("begun".into(), Value::Null);
            out["state"] = json!("waiting");
            vec![
                json!({ "op": "update", "id": id, "types": { SEND_LOG: log } }),
                clear_started(),
            ]
        }
        "unclear" => {
            let entry = entry_of(host, params, attempt, "unclear");
            out["state"] = json!("unclear");
            vec![
                close_log_op(host, &id, &sv, "unclear", Some(&entry), &[]),
                json!({ "op": "update", "id": id, "types": { SEND_ORDER: { "started": null, "startedAt": null, "unclearAt": stamp(host.now()) } } }),
            ]
        }
        // retry, and failed without final (or while final failures go over the kernel): the
        // entry only; the drone reports the attempt to the kernel, which counts
        r => {
            let entry = entry_of(host, params, attempt, r);
            let mut log = Map::new();
            add_entry(&mut log, &sv, &entry);
            out["state"] = json!("waiting");
            vec![
                json!({ "op": "update", "id": id, "types": { SEND_LOG: log } }),
                clear_started(),
            ]
        }
    };
    order_expecting(host, &id, &sv, ops)?;
    Ok(out)
}

/// The mail a person acts on as sender: readable and writable for the caller, who may send from
/// its mailbox (`mail:SendRight` at its room, profile `sender`). Returns the mail as the carrier
/// reads it and its mailbox.
fn sender_mail(host: &dyn Host, id: &str) -> Result<(Value, String), String> {
    let view = host.get(id).map_err(|_| {
        error(
            "mail.not_a_mail",
            "the mail cannot be read",
            json!({ "id": id, "hint": "give the id of a mail you may write" }),
        )
    })?;
    if part(&view, MAIL).is_none() {
        return Err(error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": id, "hint": "give the id of a mail:Mail" }),
        ));
    }
    if !host.may(id, "write@mail:Mail")? {
        return Err(crate::protect::or_refused(
            host,
            id,
            "write@mail:Mail",
            error(
                "mail.not_a_mail",
                "the mail cannot be written",
                json!({ "id": id, "hint": "give the id of a mail you may write" }),
            ),
        ));
    }
    let mb = crate::send::mailbox_of_mail(host, id, &view)?
        .ok_or_else(|| crate::send::no_mailbox(id))?;
    if !crate::send::may_send_from(host, &mb, false)? {
        return Err(crate::protect::or_refused(
            host,
            &mb,
            crate::send::SEND_RIGHT,
            crate::send::not_sender(&mb),
        ));
    }
    let sv = host.get_as_system(id)?;
    Ok((sv, mb))
}

/// `withdrawSending {id}` (also `cancelSend` of such a mail): takes a mail's order back before
/// the drone sends it, for a caller who may write the mail and send from its mailbox
/// (`mail.not_sender`): as the carrier, the send log gets the outcome `withdrawn` and the order is
/// detached; the mail is a draft again. Refused while the drone began an attempt
/// (`mail.send_started`: its report decides) and while the kernel's failure of the order hangs
/// (`mail.failure_open`: resolve it in the failure list; a discard ends the order as `failed`). A mail the drone
/// holds fails with the kernel's `lock.held`. A mail of earlier versions that is `queued` is
/// taken out of the queue as before (`failed` with `sendError` `cancelSend`). Returns `{mail,
/// state}`.
pub fn withdraw_sending(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mail to take back")?;
    // nothing to take back is told before any question of rights (as for earlier versions)
    let first = host.get(&id).unwrap_or(Value::Null);
    if part(&first, MAIL).is_some()
        && !has_order(&first)
        && part(&first, MAIL)
            .and_then(|a| a.get("sendStatus"))
            .and_then(Value::as_str)
            != Some("queued")
    {
        return Err(error(
            "mail.not_queued",
            "the mail is not placed for sending",
            json!({ "id": id, "state": sending_state(&first), "hint": "nothing to take back" }),
        ));
    }
    let (sv, _) = sender_mail(host, &id)?;
    if !has_order(&sv) {
        if part(&sv, MAIL)
            .and_then(|a| a.get("sendStatus"))
            .and_then(Value::as_str)
            == Some("queued")
        {
            return crate::send::cancel_send_stock(host, params);
        }
        return Err(error(
            "mail.not_queued",
            "the mail is not placed for sending",
            json!({ "id": id, "state": sending_state(&sv), "hint": "nothing to take back" }),
        ));
    }
    if failure_open(&sv) {
        return Err(error(
            "mail.failure_open",
            "the sending failed and waits in the failure list",
            json!({ "id": id, "hint": "discard the failure in the failure list (context mail:send): that takes the order back" }),
        ));
    }
    if let Some(a) = started(&sv) {
        return Err(error(
            "mail.send_started",
            "the sending drone began an attempt",
            json!({ "id": id, "attempt": a, "hint": "wait for the drone's report; an attempt it cannot report becomes unclear, then decide with resolveUnclear" }),
        ));
    }
    // the last attempt was unclear: the mail may have gone out, a person decides
    if order_of(&sv)
        .and_then(|o| o.get("unclearAt"))
        .is_some_and(|v| !v.is_null())
    {
        return Err(error(
            "mail.send_unclear",
            "the last attempt was unclear: the mail may have gone out",
            json!({ "id": id, "hint": "decide with resolveUnclear (as: sent, resend or withdraw)" }),
        ));
    }
    order_expecting(
        host,
        &id,
        &sv,
        vec![
            close_log_op(host, &id, &sv, "withdrawn", None, &[]),
            json!({ "op": "detach", "id": id, "type": SEND_ORDER }),
        ],
    )?;
    Ok(json!({ "mail": id, "state": "withdrawn" }))
}

/// `resolveUnclear {id, as}`: a person decides on an order whose attempt was unclear (the drone
/// could not tell whether the server took the mail), for a caller who may write the mail and send
/// from its mailbox: `resend` offers it to the drone again, `sent` counts it as sent (the outcome
/// `sent` with `confirmedBy`, then settled like any sent mail), `withdraw` takes it back (outcome
/// `withdrawn`). `mail.not_unclear` for any other mail. Returns `{mail, state}`.
pub fn resolve_unclear(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mail whose sending is unclear")?;
    let how = match str_param(params, "as").as_deref() {
        Some(a @ ("resend" | "sent" | "withdraw")) => a.to_string(),
        _ => {
            return Err(bad(
                "as",
                "as must be resend, sent or withdraw",
                "send it again, count it as sent, or take it back",
            ));
        }
    };
    let (sv, _) = sender_mail(host, &id)?;
    let unclear = order_of(&sv)
        .and_then(|o| o.get("unclearAt"))
        .is_some_and(|v| !v.is_null());
    if !unclear {
        return Err(error(
            "mail.not_unclear",
            "the sending of the mail is not unclear",
            json!({ "id": id, "state": sending_state(&sv), "hint": "only an order whose attempt was reported unclear waits for this decision" }),
        ));
    }
    // a cancelled campaign sends nothing more: its unclear mail is counted as sent or taken back
    if how == "resend" {
        let m = part(&sv, MAIL);
        let field = |k: &str| m.and_then(|a| attr_str(a, k));
        if let (Some(c), Some(mb)) = (field("campaign"), field("queueMailbox"))
            && crate::campaign::find_campaign(host, &c, &mb)?.is_some_and(|k| k.cancelled)
        {
            return Err(error(
                "mail.campaign_cancelled",
                "the campaign is cancelled: its mails are not sent again",
                json!({ "id": id, "campaign": c, "mailbox": mb, "hint": "decide with as: sent (the mail went out) or as: withdraw" }),
            ));
        }
    }
    let mut out = json!({ "mail": id });
    let ops = match how.as_str() {
        "resend" => {
            out["state"] = json!("waiting");
            vec![
                json!({ "op": "update", "id": id, "types": { SEND_ORDER: { "unclearAt": null } } }),
                json!({ "op": "update", "id": id, "types": { SEND_LOG: { "outcome": null, "outcomeAt": null } } }),
            ]
        }
        "sent" => {
            let me = host.me().ok();
            let at = stamp(host.now());
            let (ops, warnings) = sent_ops(host, &id, &sv, None, me.as_deref(), &at, &[])?;
            out["state"] = json!("sent");
            if !warnings.is_empty() {
                out["warnings"] = json!(warnings);
            }
            ops
        }
        _ => {
            out["state"] = json!("withdrawn");
            vec![
                close_log_op(host, &id, &sv, "withdrawn", None, &[]),
                json!({ "op": "detach", "id": id, "type": SEND_ORDER }),
            ]
        }
    };
    order_expecting(host, &id, &sv, ops)?;
    Ok(out)
}

/// `placeSendOrder` (hook after `create` of `mail:SendOrder`, which attaching runs): an order a
/// sender attached directly is filled in as `send` does it (the same checks in the caller's
/// identity, the message built when the mail has none, `since`, `lane` and `bulk`, the send log);
/// an order the module placed itself, as its carrier, is left as it is.
pub fn place_send_order(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("phase").and_then(Value::as_str) != Some("after") || host.is_system()? {
        return Ok(json!({}));
    }
    let Some(id) = params.get("id").and_then(Value::as_str) else {
        return Ok(json!({}));
    };
    let sv = host.get_as_system(id)?;
    if order_of(&sv).is_some_and(|o| o.get("since").is_some_and(|s| !s.is_null())) {
        return Ok(json!({}));
    }
    let resend = order_of(&sv)
        .and_then(|o| o.get("resendIfUnclear"))
        .and_then(Value::as_bool)
        == Some(true);
    crate::send::send(host, &json!({ "id": id, "resendIfUnclear": resend }))?;
    Ok(json!({}))
}

/// `onSendOrderDetached` (hook after `delete` of `mail:SendOrder`, which detaching runs): every
/// way of ending an order leaves its outcome in the send log. The module's own ways write it
/// before they detach (and settle a sent mail in the same order); nobody else may detach an order
/// (`checkModuleOnly`) but the kernel in its own identity, when an administrator discards the
/// order's failure. For such a detach the hook writes, as the carrier: the outcome `failed` when
/// none is closed, with an `unclear` entry when an attempt was begun (`begun` of the send log) and
/// never reported; and when a late report said `sent` while the failure hung, it settles the mail
/// as sent (its archive order), which it could not be while the order hung.
pub fn on_send_order_detached(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("phase").and_then(Value::as_str) != Some("after") {
        return Ok(json!({}));
    }
    let detach = params
        .get("op")
        .and_then(|o| o.get("op"))
        .and_then(Value::as_str)
        == Some("detach");
    let Some(id) = params.get("id").and_then(Value::as_str).filter(|_| detach) else {
        return Ok(json!({}));
    };
    // a mail deleted meanwhile, or attached again in the same order, needs nothing
    let Ok(sv) = host.get_as_system(id) else {
        return Ok(json!({}));
    };
    if has_order(&sv) {
        return Ok(json!({}));
    }
    let closed = outcome(&sv);
    if closed.as_deref() == Some("sent") {
        // settled by the module's own ways in their order; only the kernel's detach is left
        if is_kernel(host) && !crate::freeze::is_frozen(&sv) {
            let (ops, _) = crate::send::settle_sent_ops(host, id)?;
            if !ops.is_empty() {
                host.order_as_system(&Value::Array(ops))?;
            }
        }
        return Ok(json!({}));
    }
    if closed.is_some_and(|o| CLOSED.contains(&o.as_str())) {
        return Ok(json!({}));
    }
    // an attempt begun and never reported: nobody knows whether the server took the mail
    let begun = log_of(&sv)
        .and_then(|l| l.get("begun"))
        .and_then(|b| b.get("attempt"))
        .and_then(Value::as_i64)
        .filter(|b| *b > last_attempt(&sv));
    let entry = begun.map(|b| {
        json!({ "attempt": b, "at": stamp(host.now()), "result": "unclear",
            "message": "the attempt was begun and not reported before the failure was discarded; the server may have taken the mail" })
    });
    host.order_as_system(&json!([close_log_op(
        host,
        id,
        &sv,
        "failed",
        entry.as_ref(),
        &[]
    )]))?;
    Ok(json!({}))
}

/// `checkSending` (transaction hook on mails that had a type attached or detached): at the end of
/// the order a mail carries no order to send it when its send log says `sent`
/// (`mail.already_sent`) or while it is queued for the drafts folder (`mail.deposit_queued`), and
/// an order detached leaves an outcome in the send log (`mail.send_log_missing`).
pub fn check_sending(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("phase").and_then(Value::as_str) != Some("transaction") {
        return Ok(json!({}));
    }
    let changed = params
        .get("changed")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let names = |c: &Value, k: &str| {
        c.get(k)
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|t| t.as_str() == Some(SEND_ORDER)))
    };
    for c in changed {
        if c.get("deleted").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let (attached, detached) = (names(&c, "attached"), names(&c, "detached"));
        if !attached && !detached {
            continue;
        }
        let Some(id) = c.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Ok(view) = host.get(id) else {
            continue;
        };
        if has_order(&view) {
            if crate::inbox::is_imported(&view) {
                return Err(error(
                    "mail.imported",
                    "a received mail is not sent",
                    json!({ "id": id, "hint": "forward it, or edit it as new (clone) to send it" }),
                ));
            }
            if outcome(&view).as_deref() == Some("sent") {
                return Err(error(
                    "mail.already_sent",
                    "the mail was sent: it takes no order to send it",
                    json!({ "id": id, "hint": "edit it as new (clone) to send it again" }),
                ));
            }
            for d in refs(&view, "deposit") {
                let queued = host
                    .get(&d)
                    .ok()
                    .and_then(|v| {
                        part(&v, crate::DEPOSIT)
                            .and_then(|a| a.get("depositStatus"))
                            .and_then(Value::as_str)
                            .map(String::from)
                    })
                    .as_deref()
                    == Some("queued");
                if queued {
                    return Err(error(
                        "mail.deposit_queued",
                        "the draft is queued for the drafts folder",
                        json!({ "id": id, "deposit": d, "hint": "wait until the drone has deposited it, or delete the deposit" }),
                    ));
                }
            }
        } else if detached && !outcome(&view).is_some_and(|o| CLOSED.contains(&o.as_str())) {
            return Err(error(
                "mail.send_log_missing",
                "an order to send the mail ended without an outcome in its send log",
                json!({ "id": id, "hint": "take the order back with withdrawSending" }),
            ));
        }
    }
    Ok(json!({}))
}

/// Mails `upgradeStock` turns per call by default, and at most.
pub const UPGRADE_DEFAULT: usize = 50;
pub const UPGRADE_MAX: usize = 100;

/// `upgradeStock {limit?, after?}`: turns what earlier versions wrote for sending into orders and
/// send logs, for a caller who may write mailboxes (`mailboxAdmin`), in pages of open mails as the
/// carrier: a `queued` mail gets its order (`since` its `queuedAt`; counted attempts do not go
/// along, the kernel counts anew), a `failed` one a send log with the outcome `failed` (`withdrawn`
/// when it was taken back with `cancelSend`), a `cancelled` one `withdrawn`; each then counts as a
/// draft again (`sendStatus` `draft`) and loses the fields of the queue. Open mails stored
/// finished (`prerendered`) get the flags `archive` and `sentCopy` they miss as `false`, what a
/// missing flag meant there; a flag set stays (`flags`, paged with `flagsAfter`). Repeatable: what it
/// finds tells what is left. Each mail is written in a transaction of its own: a mail the sending
/// drone of an earlier version holds (`lock.held`), or one changed meanwhile, is passed over
/// (`passed`) and stays for a later call; stop that drone first so that none is left. Returns
/// `{done, passed, next, inbox, flags, direction}` (`next`: call again with `after`; `inbox.next`: with
/// `inboxAfter`; `flags.next`: with `flagsAfter`; `direction.next`: with `directionAfter`). Mails
/// without a direction (stored before 0.27.0) get one (`direction`, see `upgrade_direction`):
/// frozen ones are passed over and counted in `direction.frozen`. A cursor that names an object the caller cannot read is handed out sealed
/// (`crate::cursor`); a failure names only what the caller reads.
pub fn upgrade_stock(host: &dyn Host, params: &Value) -> Result<Value, String> {
    upgrade_stock_page(host, params).map_err(|e| crate::cursor::error_for_caller(host, e))
}

fn upgrade_stock_page(host: &dyn Host, params: &Value) -> Result<Value, String> {
    crate::work::known_params(
        params,
        &[
            "limit",
            "after",
            "inboxAfter",
            "flagsAfter",
            "directionAfter",
        ],
        "upgradeStock",
    )?;
    if !crate::freeze::manages_mailboxes(host)? {
        // a tenant without any mailbox: nothing to upgrade, for an administrator of mailboxes
        if crate::freeze::no_mailboxes_for_admin(host)? {
            return Ok(empty_upgrade());
        }
        return Err(error(
            "mail.not_mailbox_admin",
            "only who manages mailboxes upgrades the stock",
            json!({ "hint": "ask for the profile mailboxAdmin" }),
        ));
    }
    let limit = match params.get("limit") {
        None | Some(Value::Null) => UPGRADE_DEFAULT,
        Some(v) => v
            .as_u64()
            .map(|n| n as usize)
            .filter(|n| (1..=UPGRADE_MAX).contains(n))
            .ok_or_else(|| {
                bad(
                    "limit",
                    "limit must be a whole number from 1 to 100",
                    "leave it out for 50",
                )
            })?,
    };
    // the cursors are checked before anything is written
    const OP: &str = "upgradeStock";
    let inbox_after = crate::cursor::open(
        host,
        OP,
        "inboxAfter",
        str_param(params, "inboxAfter").as_deref(),
        crate::cursor::after_phase,
    )?;
    crate::inbox::cursor(inbox_after.as_deref())?;
    let after = crate::cursor::open(
        host,
        OP,
        "after",
        str_param(params, "after").as_deref(),
        crate::cursor::whole,
    )?;
    // one budget for the queue and the inbox: together they must end well within the call's time
    let budget = crate::work::Budget::start(host);
    let flags_after = crate::cursor::open(
        host,
        OP,
        "flagsAfter",
        str_param(params, "flagsAfter").as_deref(),
        crate::cursor::whole,
    )?;
    let direction_after = crate::cursor::open(
        host,
        OP,
        "directionAfter",
        str_param(params, "directionAfter").as_deref(),
        crate::cursor::whole,
    )?;
    let page = upgrade_page(host, STOCK_ALL, limit, after.as_deref(), &budget)?;
    let flags = upgrade_flags(host, limit, flags_after.as_deref(), &budget)?;
    let direction = upgrade_direction(host, limit, direction_after.as_deref(), &budget)?;
    let mut inbox = crate::inbox::upgrade_inbox(host, true, inbox_after.as_deref(), &budget)?;
    let inbox_next = inbox.get("next").and_then(Value::as_str).map(String::from);
    inbox["next"] = crate::cursor::hand_out(
        host,
        OP,
        "inboxAfter",
        inbox_next.as_deref(),
        crate::cursor::after_phase,
    )?;
    let next =
        crate::cursor::hand_out(host, OP, "after", page.next.as_str(), crate::cursor::whole)?;
    let flags_next = crate::cursor::hand_out(
        host,
        OP,
        "flagsAfter",
        flags.next.as_str(),
        crate::cursor::whole,
    )?;
    let direction_next = crate::cursor::hand_out(
        host,
        OP,
        "directionAfter",
        direction.page.next.as_str(),
        crate::cursor::whole,
    )?;
    let mut out = json!({ "done": page.done, "passed": page.passed, "protected": page.protected,
        "next": next, "inbox": inbox,
        "flags": { "done": flags.done, "passed": flags.passed, "next": flags_next },
        "direction": { "done": direction.page.done, "passed": direction.page.passed,
            "protected": direction.page.protected, "frozen": direction.frozen, "next": direction_next } });
    crate::cursor::failures_for_caller(host, &mut out);
    if page.busy || flags.busy || direction.page.busy {
        out["busy"] = json!(true);
    }
    Ok(out)
}

/// The answer of `upgradeStock` in a tenant without mailboxes: nothing done, nothing left.
fn empty_upgrade() -> Value {
    json!({ "done": 0, "passed": 0, "next": null,
        "inbox": { "archiveTasks": 0, "tnef": 0, "imported": 0, "cutFailures": 0, "failed": 0, "protected": 0,
            "firstFailure": null, "failedCuts": 0, "referenced": 0, "more": false, "next": null },
        "flags": { "done": 0, "passed": 0, "next": null },
        "direction": { "done": 0, "passed": 0, "protected": 0, "frozen": 0, "next": null } })
}

/// Every open mail of the queue of earlier versions.
const STOCK_ALL: &str = "_frozen = false and sendStatus in ('queued', 'failed', 'cancelled')";
/// The mails of the queue of earlier versions no drone can hold: failed ones, and queued or
/// cancelled ones outside the send window (a drone of an earlier version locks only mails in it,
/// and a locked mail would fail the order).
const STOCK_UNHELD: &str = "_frozen = false and (sendStatus = 'failed' or (sendStatus in ('queued', 'cancelled') and inWindow = false))";

/// `upgradeSending` (lifecycle hook `upgrade`, as the carrier): only reads. An upgrade writes
/// nothing over the stock (a lock of a drone on one mail would hold the whole tenant back);
/// it answers `{pendingStock, pendingUnheld}`: whether mails of the queue of earlier versions, or
/// open mails stored finished that miss a flag (`FLAGS_STOCK`), are left at all, and whether some of them no drone can hold, which the schedule `convertStock`
/// turns. Never `more`.
pub fn upgrade_sending(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    let any = |w: &str| -> Result<bool, String> {
        let page = host.query_as_system(MAIL, &json!({ "where": w, "limit": 1 }))?;
        Ok(!crate::import::items(&page).0.is_empty())
    };
    // the flags phase of `upgradeStock` is stock work too
    Ok(
        json!({ "pendingStock": any(STOCK_ALL)? || any(FLAGS_STOCK)? || any(DIRECTION_OPEN)?, "pendingUnheld": any(STOCK_UNHELD)? }),
    )
}

/// `convertStock` (schedule, every 10 minutes, as the carrier; nobody else may run it,
/// `mail.module_only`): turns one page of 50 of the queue of earlier versions that no drone can
/// hold (`STOCK_UNHELD`: failed mails, queued or cancelled ones outside the old send window) into
/// orders and send logs, as `upgradeStock` does. Once none is left it only reads. The mails in the
/// old send window stay for `upgradeStock`, which the tenant administrator runs after stopping the
/// sending drone of the earlier version. A write-protected mail (kernel 0.13.0-beta.7) is passed
/// over and counted in `protected` as well as in `passed`, without a line in the log; a page of
/// passed mails only is followed by the next one (at most `CONVERT_PAGES`), and the mail is turned
/// by a later run once the protection is lifted. Answers `{done, passed, protected, inbox}`.
pub fn convert_stock(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(error(
            "mail.module_only",
            "the stock is converted by the module's schedule",
            json!({ "hint": "the tenant administrator runs upgradeStock" }),
        ));
    }
    let budget = crate::work::Budget::start(host);
    let mut page = upgrade_page(host, STOCK_UNHELD, UPGRADE_DEFAULT, None, &budget)?;
    // a page of mails passed over only (write-protected ones, kernel 0.13.0-beta.7, stay in the
    // filter) is followed by the next one while the budget lasts, at most `CONVERT_PAGES` pages,
    // so that protected mails at the head of the filter do not hold back the ones behind them
    let (mut done, mut passed, mut protected) = (page.done, page.passed, page.protected);
    let mut pages = 1;
    while page.done == 0
        && page.passed > 0
        && !page.busy
        && pages < CONVERT_PAGES
        && !budget.spent(host)
    {
        let Some(next) = page.next.as_str().map(String::from) else {
            break;
        };
        page = upgrade_page(host, STOCK_UNHELD, UPGRADE_DEFAULT, Some(&next), &budget)?;
        (done, passed, protected) = (
            done + page.done,
            passed + page.passed,
            protected + page.protected,
        );
        pages += 1;
    }
    let inbox = crate::inbox::upgrade_inbox(host, false, None, &budget)?;
    let mut out = json!({ "done": done, "passed": passed, "protected": protected, "inbox": inbox });
    if page.busy {
        out["busy"] = json!(true);
    }
    Ok(out)
}

/// Most pages of the queue of earlier versions one run of `convertStock` reads when the pages
/// before held only mails it passed over.
const CONVERT_PAGES: usize = 10;

/// One page of the queue of earlier versions turned into orders and send logs (`where` selects
/// the mails), each mail in a transaction of its own that expects the version read (`tx::alone`),
/// until the time `budget` (shared with the inbox upgrade) is spent: `(done, passed, next)`,
/// `next` the last mail handled when the budget, or a kernel without room for another
/// transaction, ended the page early. A mail the kernel refuses (changed meanwhile, locked by a
/// drone of an earlier version) counts in `passed` and stays for a later call; the others go on.
/// When the kernel has no room for a transaction at the first mail, the page ends there with
/// `busy` and `next` the cursor it started from (`after`), so that the next call begins with that
/// mail again.
fn upgrade_page(
    host: &dyn Host,
    where_: &str,
    limit: usize,
    after: Option<&str>,
    budget: &crate::work::Budget,
) -> Result<Page, String> {
    let mut filter = json!({ "where": where_, "limit": limit });
    if let Some(a) = after {
        filter["after"] = json!(a);
    }
    let page = host.query_as_system(MAIL, &filter)?;
    let (mut done, mut passed, mut protected) = (0, 0, 0);
    let mut last: Option<String> = None;
    let (mut stopped, mut busy) = (false, false);
    for item in page
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let Some(id) = item.get("id").and_then(Value::as_str).map(String::from) else {
            continue;
        };
        if last.is_some() && budget.spent(host) {
            stopped = true;
            break;
        }
        // the mail before this one: where the next call goes on when the kernel is busy here
        let before = last.replace(id.clone());
        let Ok(sv) = host.get_as_system(&id) else {
            passed += 1;
            continue;
        };
        let a = part(&sv, MAIL).cloned().unwrap_or_default();
        let status = attr_str(&a, "sendStatus");
        if has_order(&sv) || crate::freeze::is_frozen(&sv) {
            passed += 1;
            continue;
        }
        // write-protected (kernel 0.13.0-beta.7): passed over unwritten, without a line in the
        // log; it stays in the filter for a call after the protection is lifted
        if crate::protect::protected_by(&sv).is_some() {
            passed += 1;
            protected += 1;
            continue;
        }
        let mut mail = Map::new();
        mail.insert("sendStatus".into(), json!("draft"));
        for k in [
            "queuedAt",
            "retryAfter",
            "sendAttempts",
            "inWindow",
            "sendError",
            "smtpResponse",
        ] {
            if a.contains_key(k) {
                mail.insert(k.into(), Value::Null);
            }
        }
        let mut item_ops = vec![json!({ "op": "update", "id": id, "types": { MAIL: mail } })];
        match status.as_deref() {
            Some("queued") => {
                let Some(lane) = refs(&sv, "mailbox")
                    .into_iter()
                    .next()
                    .or_else(|| attr_str(&a, "queueMailbox"))
                else {
                    passed += 1;
                    continue;
                };
                let since = attr_str(&a, "queuedAt").unwrap_or_else(|| stamp(host.now()));
                item_ops.extend(place_ops(host, &id, &sv, &lane, &since, false));
            }
            Some("failed") => {
                let o = if attr_str(&a, "sendError").as_deref() == Some("cancelSend") {
                    "withdrawn"
                } else {
                    "failed"
                };
                item_ops.push(close_log_op(host, &id, &sv, o, None, &[]));
            }
            Some("cancelled") => {
                item_ops.push(close_log_op(host, &id, &sv, "withdrawn", None, &[]));
            }
            _ => {
                passed += 1;
                continue;
            }
        }
        // each mail in a transaction of its own, expecting the version read: a mail the kernel
        // refuses (changed meanwhile, locked by a drone of an earlier version) is passed over and
        // stays for a later call; with no room for another transaction the page ends before it
        let order = match sv.get("_version").and_then(Value::as_i64) {
            Some(v) => json!({ "ops": item_ops, "expectVersions": { &id: v } }),
            None => Value::Array(item_ops),
        };
        match crate::tx::alone(host, &order, budget) {
            Ok(_) => done += 1,
            Err(e) if crate::tx::busy(&e) => {
                eprintln!("mail: the queue upgrade stopped before mail {id} ({e})");
                busy = true;
                last = before;
                stopped = true;
                break;
            }
            Err(e) if crate::protect::is_protected(&e) => {
                passed += 1;
                protected += 1;
            }
            Err(e) => {
                eprintln!("mail: the queue upgrade passed over mail {id} ({e})");
                passed += 1;
            }
        }
    }
    let next = match (stopped, last) {
        (true, Some(l)) => json!(l),
        // stopped before the first mail: where this call began
        (true, None) => after.map_or(Value::Null, |a| json!(a)),
        _ => page.get("next").cloned().unwrap_or(Value::Null),
    };
    Ok(Page {
        done,
        passed,
        protected,
        next,
        busy,
    })
}

/// Open mails stored finished (`prerendered`) that miss a flag `archive` or `sentCopy`.
const FLAGS_STOCK: &str =
    "_frozen = false and prerendered = true and (archive.empty() or sentCopy.empty())";

/// One page of `FLAGS_STOCK`: each mail gets the flags it misses as `false` (what a missing flag
/// meant at such a mail), a flag already set stays as it is, in a transaction of its own that
/// expects the version read, as in `upgrade_page` (same budget, `passed`, `busy` and `next`).
/// Repeatable: a mail turned no longer matches the filter. A budget spent before the first mail
/// ends the page with `busy` and `next` where it began (the `after` of the call).
fn upgrade_flags(
    host: &dyn Host,
    limit: usize,
    after: Option<&str>,
    budget: &crate::work::Budget,
) -> Result<Page, String> {
    let mut filter = json!({ "where": FLAGS_STOCK, "limit": limit });
    if let Some(a) = after {
        filter["after"] = json!(a);
    }
    let page = host.query_as_system(MAIL, &filter)?;
    let (mut done, mut passed) = (0, 0);
    let mut last: Option<String> = None;
    let (mut stopped, mut busy) = (false, false);
    for item in page
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let Some(id) = item.get("id").and_then(Value::as_str).map(String::from) else {
            continue;
        };
        if budget.spent(host) {
            // spent before the first mail: nothing done, the next call begins here again
            busy |= last.is_none();
            stopped = true;
            break;
        }
        let before = last.replace(id.clone());
        let Ok(sv) = host.get_as_system(&id) else {
            passed += 1;
            continue;
        };
        let a = part(&sv, MAIL).cloned().unwrap_or_default();
        if crate::freeze::is_frozen(&sv) || !crate::guard::marked_finished(&a) {
            passed += 1;
            continue;
        }
        let mut flags = Map::new();
        for k in ["archive", "sentCopy"] {
            if a.get(k).is_none_or(Value::is_null) {
                flags.insert(k.into(), json!(false));
            }
        }
        if flags.is_empty() {
            continue;
        }
        let op = json!({ "op": "update", "id": id, "types": { MAIL: flags } });
        let order = match sv.get("_version").and_then(Value::as_i64) {
            Some(v) => json!({ "ops": [op], "expectVersions": { &id: v } }),
            None => json!([op]),
        };
        match crate::tx::alone(host, &order, budget) {
            Ok(_) => done += 1,
            Err(e) if crate::tx::busy(&e) => {
                busy = true;
                last = before;
                stopped = true;
                break;
            }
            Err(e) => {
                eprintln!("mail: the flag upgrade passed over mail {id} ({e})");
                passed += 1;
            }
        }
    }
    let next = match (stopped, last) {
        (true, Some(l)) => json!(l),
        (true, None) => after.map_or(Value::Null, |a| json!(a)),
        _ => page.get("next").cloned().unwrap_or(Value::Null),
    };
    Ok(Page {
        done,
        passed,
        protected: 0,
        next,
        busy,
    })
}

/// Mails without a direction (stored before 0.27.0), frozen ones too: they are counted, not
/// written.
const DIRECTION_STOCK: &str = "direction.empty()";
/// The open ones of `DIRECTION_STOCK`: stock work left.
const DIRECTION_OPEN: &str = "_frozen = false and direction.empty()";

/// What `upgrade_direction` did with one page: as `Page`, and the frozen mails it passed over.
struct DirectionPage {
    page: Page,
    /// frozen mails without a direction, passed over without an error (not in `passed`)
    frozen: usize,
}

/// One page of `DIRECTION_STOCK`: each mail not frozen gets `direction` and `directionBy`: `out`
/// by `module` for a mail written here (`direction::written_here_view`), else the heuristic's
/// (`direction::guess_stored`: `folderUse`, `folder`, the sender against the mailbox's
/// addresses), in a transaction of its own that expects the version read, as `upgrade_flags`
/// (same budget, `passed`, `busy` and `next`). A frozen mail is passed over and counted in
/// `frozen`; a write-protected one is counted in `passed` and `protected`, as in `upgrade_page`.
/// Repeatable: a mail given its direction no longer matches the filter.
fn upgrade_direction(
    host: &dyn Host,
    limit: usize,
    after: Option<&str>,
    budget: &crate::work::Budget,
) -> Result<DirectionPage, String> {
    let mut filter = json!({ "where": DIRECTION_STOCK, "limit": limit });
    if let Some(a) = after {
        filter["after"] = json!(a);
    }
    let page = host.query_as_system(MAIL, &filter)?;
    let (mut done, mut passed, mut protected, mut frozen) = (0, 0, 0, 0);
    let mut last: Option<String> = None;
    let (mut stopped, mut busy) = (false, false);
    let mut mines: std::collections::HashMap<String, crate::direction::Mine> = Default::default();
    for item in crate::import::items(&page).0 {
        let Some(id) = item.get("id").and_then(Value::as_str).map(String::from) else {
            continue;
        };
        if budget.spent(host) {
            busy |= last.is_none();
            stopped = true;
            break;
        }
        let before = last.replace(id.clone());
        let Ok(sv) = host.get_as_system(&id) else {
            passed += 1;
            continue;
        };
        let a = part(&sv, MAIL).cloned().unwrap_or_default();
        if crate::freeze::is_frozen(&sv) {
            frozen += 1;
            continue;
        }
        if a.get("direction").is_some_and(|d| !d.is_null()) {
            continue;
        }
        if crate::protect::protected_by(&sv).is_some() {
            passed += 1;
            protected += 1;
            continue;
        }
        let attrs = if crate::direction::written_here_view(&sv) {
            crate::direction::written_here()
        } else {
            let mb = refs(&sv, "mailbox").into_iter().next().unwrap_or_default();
            let mine = mines.entry(mb.clone()).or_insert_with(|| {
                crate::direction::mine_at(
                    host,
                    Some(&mb).filter(|m| !m.is_empty()).map(String::as_str),
                )
            });
            crate::direction::attrs(
                crate::direction::guess_stored(&a, mine),
                crate::direction::BY_HEURISTIC,
            )
        };
        let op = json!({ "op": "update", "id": id, "types": { MAIL: attrs } });
        let order = match sv.get("_version").and_then(Value::as_i64) {
            Some(v) => json!({ "ops": [op], "expectVersions": { &id: v } }),
            None => json!([op]),
        };
        match crate::tx::alone(host, &order, budget) {
            Ok(_) => done += 1,
            Err(e) if crate::tx::busy(&e) => {
                busy = true;
                last = before;
                stopped = true;
                break;
            }
            Err(e) if crate::protect::is_protected(&e) => {
                passed += 1;
                protected += 1;
            }
            Err(e) => {
                eprintln!("mail: the direction upgrade passed over mail {id} ({e})");
                passed += 1;
            }
        }
    }
    let next = match (stopped, last) {
        (true, Some(l)) => json!(l),
        (true, None) => after.map_or(Value::Null, |a| json!(a)),
        _ => page.get("next").cloned().unwrap_or(Value::Null),
    };
    Ok(DirectionPage {
        page: Page {
            done,
            passed,
            protected,
            next,
            busy,
        },
        frozen,
    })
}

/// What `upgrade_page` did with one page.
struct Page {
    done: usize,
    passed: usize,
    /// of `passed`: mails write-protected (or refused with `room.protected`)
    protected: usize,
    /// where the next call goes on (`after`), null at the end of the filter
    next: Value,
    /// the kernel had no room for another transaction: the page ended before a mail
    busy: bool,
}

/// The orders of a campaign's mails from a mailbox that `cancelCampaign` takes back per call (two
/// writes each) with the default `limit`; a smaller one takes back as many as fit, at least one.
pub const CANCEL_ORDERS: usize = 25;

/// What `cancelCampaign` writes for the orders of a campaign's mails in one call.
pub(crate) struct CancelOrders {
    /// send log `withdrawn`, order detached, per mail
    pub ops: Vec<Value>,
    /// the versions the query read
    pub versions: Map<String, Value>,
    /// mails taken back
    pub cancelled: usize,
    /// mails left out because their failure hangs (they stay for the failure list), up to 100
    pub failing: usize,
    /// mails left out because the drone began an attempt (its report decides), up to 100
    pub started: usize,
    /// mails left out because their last attempt was unclear (a person decides with
    /// `resolveUnclear`), up to 100; an order sent again after an unclear attempt (`resentAt`)
    /// becomes unclear here instead of being taken back
    pub unclear: usize,
}

/// How many orders of the campaign's mails a condition finds, read up to 100.
fn count_orders(host: &dyn Host, base: &str, cond: &str) -> Result<usize, String> {
    let page = host.query_as_system(
        SEND_ORDER,
        &json!({ "where": format!("{base} and {cond}"), "limit": 100 }),
    )?;
    Ok(crate::import::items(&page).0.len())
}

/// The orders of a campaign's mails that `cancelCampaign` takes back in one call: the mails of the
/// mailing queued from the mailbox (`queueMailbox`) whose order neither failed (its failure hangs:
/// the failure list resolves it), nor has an attempt begun (the drone's report decides), nor waits
/// for a person after an unclear attempt (`resolveUnclear`); those are counted, not taken back, and
/// do not stop the call. An order sent again after an unclear attempt (`resentAt`) may have gone
/// out once already: it is not taken back but becomes unclear (`unclearAt`), for a person.
pub(crate) fn cancel_order_ops(
    host: &dyn Host,
    mailing: &str,
    mailbox: &str,
    max: usize,
) -> Result<CancelOrders, String> {
    let base = format!("campaign = '{mailing}' and queueMailbox = '{mailbox}'");
    let open = format!("{base} and failedAt.empty() and startedAt.empty() and unclearAt.empty()");
    let (mut ops, mut versions, mut n) = (vec![], Map::new(), 0);
    // sent again after an unclear attempt: for a person, not taken back; these and the orders
    // taken back are `max` together
    let resent = host.query_as_system(
        SEND_ORDER,
        &json!({ "where": format!("{open} and resentAt.exists()"), "limit": max }),
    )?;
    let mut marked = 0;
    for i in crate::import::items(&resent).0 {
        let Some(id) = i.get("id").and_then(Value::as_str) else {
            continue;
        };
        if let Some(v) = i.get("_version").and_then(Value::as_i64) {
            versions.insert(id.to_string(), json!(v));
        }
        ops.push(json!({ "op": "update", "id": id, "types": { SEND_ORDER: { "unclearAt": stamp(host.now()) } } }));
        marked += 1;
    }
    let page = if marked < max {
        host.query_as_system(
            SEND_ORDER,
            &json!({ "where": format!("{open} and resentAt.empty()"), "limit": max - marked }),
        )?
    } else {
        json!({ "items": [] })
    };
    for i in crate::import::items(&page).0 {
        let Some(id) = i.get("id").and_then(Value::as_str) else {
            continue;
        };
        if let Some(v) = i.get("_version").and_then(Value::as_i64) {
            versions.insert(id.to_string(), json!(v));
        }
        let mut log = Map::new();
        log.insert("outcome".into(), json!("withdrawn"));
        log.insert("outcomeAt".into(), json!(stamp(host.now())));
        // every order is placed with its send log; one of a mail of earlier versions too
        ops.push(json!({ "op": "update", "id": id, "types": { SEND_LOG: log } }));
        ops.push(json!({ "op": "detach", "id": id, "type": SEND_ORDER }));
        n += 1;
    }
    Ok(CancelOrders {
        ops,
        versions,
        cancelled: n,
        failing: count_orders(host, &base, "failedAt.exists()")?,
        started: count_orders(host, &base, "failedAt.empty() and startedAt.exists()")?,
        unclear: (count_orders(host, &base, "failedAt.empty() and unclearAt.exists()")? + marked)
            .min(100),
    })
}
