//! `checkMail`: hook on mails. Before every create and update, attributes only the module writes
//! (those of `sendRendered` and of the send window) are refused, when they change the stored value, unless the order is the module's own, written as its
//! carrier (`mail.module_only`); so is a `sendStatus` that sets or ends `cancelled` or `queued`, and any change of
//! what a queued mail is sent as (recipients, subject, sender, content, the texts `txt` and `html`). At the end of an order that links a letterhead to a mail, the mail
//! must be a draft (`mail.not_a_draft`): a letterhead frames only what is still to be built. While a
//! mail is queued (or cancelled from the send window), only the module changes any of its
//! attributes or links or unlinks its `mailbox`.

use serde_json::{Map, Value, json};

use crate::import::part;
use crate::{Host, MAIL, error};

/// Attributes of a mail written only by the module, as its carrier.
pub const MODULE_ONLY: [&str; 9] = [
    "waitsFor",
    "campaign",
    "campaignKey",
    "campaignSlot",
    "prerendered",
    "inWindow",
    "queueMailbox",
    "queuedAt",
    "retryAfter",
];
/// What a queued mail is sent as: fixed while it is queued, except for the module.
pub const QUEUED_FIXED: [&str; 9] = [
    "to",
    "cc",
    "bcc",
    "recipients",
    "replyTo",
    "from",
    "subject",
    "messageId",
    "contentHash",
];

/// The ends a mail holds as data: while it is protected only the module links or unlinks them.
pub const MAIL_ENDS: [&str; 4] = ["mailbox", "carrier", "concerns", "duplicateOf"];

/// The refusal of a change to a protected mail (or a part of one).
pub(crate) fn fixed(id: &Value, what: &str) -> String {
    error(
        "mail.module_only",
        "a queued mail, or one that waits for its TNEF parts or for being cut, is written only by the module",
        json!({ "id": id, "attribute": what, "hint": "a queued mail cannot be withdrawn by editing it (take it back with withdrawSending); a mail waiting for its TNEF parts or for the cutting drone is frozen when the worker or drone is done" }),
    )
}

/// Whether a mail's attributes make it protected: queued, cancelled while in the send window
/// (filter `reportable`), where the sending drone may still hold it, or waiting for the TNEF
/// worker (`waitsFor`).
fn protected_attrs(a: &Map<String, Value>) -> bool {
    if a.get("waitsFor")
        .and_then(Value::as_str)
        .is_some_and(|w| !w.is_empty())
    {
        return true;
    }
    match a.get("sendStatus").and_then(Value::as_str) {
        Some("queued") => true,
        Some("cancelled") => a.get("inWindow").and_then(Value::as_bool) != Some(false),
        _ => false,
    }
}

fn protected(view: &Value) -> bool {
    // an uncut mail (its `mail:CutRecord`) changes only through the cutting drone's reports; a
    // mail placed for sending (its `mail:SendOrder`) or sent but not yet frozen is fixed as well
    crate::uncut::is_uncut(view)
        || crate::order::has_order(view)
        || crate::order::outcome(view).as_deref() == Some("sent")
        || part(view, MAIL).is_some_and(protected_attrs)
}

/// Whether a mail is protected: itself, or (a nested mail) its top mail, following `carrier`, read
/// as the carrier. A mail the carrier cannot read is not.
pub(crate) fn protected_mail(host: &dyn Host, id: &str) -> bool {
    crate::freeze::top_mail(host, id).is_ok_and(|(_, v)| protected(&v))
}

/// Whether a text type is one of the message's texts (content, `txt` or `html`); the derived texts
/// (`md`, `mdplain`) stay writable, as on a frozen mail.
pub(crate) fn message_text(t: Option<&str>) -> bool {
    matches!(t, Some(crate::TEXT_TXT | crate::TEXT_HTML | "txt" | "html"))
}

/// The first attribute an update writes in a type other than `own`, apart from `contentHash` (the
/// key `dms` derives from the content in its own hook).
pub(crate) fn foreign_change(params: &Value, own: &str) -> Option<String> {
    params
        .get("op")?
        .get("types")?
        .as_object()?
        .iter()
        .filter(|(t, _)| t.as_str() != own)
        .filter_map(|(_, a)| a.as_object())
        .flat_map(|a| a.keys())
        .find(|k| k.as_str() != "contentHash")
        .cloned()
}

/// Whether an update writes nothing but `contentHash`, in any type.
pub(crate) fn only_content_hash(params: &Value) -> bool {
    params
        .get("op")
        .and_then(|o| o.get("types"))
        .and_then(Value::as_object)
        .is_some_and(|t| {
            t.values()
                .filter_map(Value::as_object)
                .flat_map(|a| a.keys())
                .all(|k| k == "contentHash")
        })
}

pub fn check_mail(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = params.get("id").cloned().unwrap_or(Value::Null);
    match params.get("phase").and_then(Value::as_str) {
        Some("before") => {
            let on = params.get("on").and_then(Value::as_str);
            // a protected mail keeps its ends: a queued one relinked to another mailbox would
            // leave the queue of its mailbox and lie in a room its sender did not choose
            if matches!(on, Some("link" | "unlink")) {
                let end = params.get("end").and_then(Value::as_str).unwrap_or("");
                // which mail a mail replaces is the module's record of a re-check, at either end
                if matches!(end, "replaces" | "replacedBy") && !host.is_system()? {
                    return Err(error(
                        "mail.module_only",
                        "which mail a mail replaces is written only by the module",
                        json!({ "id": id, "attribute": end, "hint": "a re-check of the cutting drone that finds a difference links it" }),
                    ));
                }
                // which campaign a mail belongs to is set by the module when it queues the mail and
                // ended by the module when the mail freezes: nobody else links or unlinks it
                if end == "campaignRef" && !host.is_system()? {
                    return Err(error(
                        "mail.module_only",
                        "which campaign a mail belongs to is written only by the module",
                        json!({ "id": id, "attribute": end, "hint": "sendRendered links the mails of a mailing to their campaign; the link ends when the mail freezes" }),
                    ));
                }
                if !MAIL_ENDS.contains(&end) || host.is_system()? {
                    return Ok(json!({}));
                }
                if id.as_str().is_some_and(|i| protected_mail(host, i)) {
                    return Err(fixed(&id, end));
                }
                // a mail nested into a protected mail would become its part: the would-be carrier
                // is guarded as well (as `checkAttachment` guards the mail of a new attachment)
                if end == "carrier"
                    && let Some(other) = params.get("other").and_then(Value::as_str)
                    && protected_mail(host, other)
                {
                    return Err(fixed(&json!(other), "embedded"));
                }
                return Ok(json!({}));
            }
            // a protected mail is not deleted but by the module (a nested one follows its top mail)
            if on == Some("delete") {
                if !host.is_system()? && id.as_str().is_some_and(|i| protected_mail(host, i)) {
                    return Err(fixed(&id, "delete"));
                }
                return Ok(json!({}));
            }
            // the content of a protected mail and the texts of its message (`txt`, `html`) are fixed:
            // the drone sends what was queued; the derived texts (`md`, the searchable text) are not
            // the message and stay writable
            if matches!(on, Some("content" | "text")) {
                let text = params.get("textType").and_then(Value::as_str);
                if (on == Some("text") && !message_text(text)) || host.is_system()? {
                    return Ok(json!({}));
                }
                if id.as_str().is_some_and(|i| protected_mail(host, i)) {
                    return Err(fixed(
                        &id,
                        params
                            .get("on")
                            .and_then(Value::as_str)
                            .unwrap_or("content"),
                    ));
                }
                return Ok(json!({}));
            }
            // the other parts of a protected mail (its document part: title, date) are fixed too;
            // only the duplicate key `dms` derives from the content passes
            if params
                .get("op")
                .and_then(|o| o.get("op"))
                .and_then(Value::as_str)
                == Some("update")
                && let Some(t) = foreign_change(params, MAIL)
                && !host.is_system()?
                && id.as_str().is_some_and(|i| protected_mail(host, i))
            {
                return Err(fixed(&id, &t));
            }
            let Some(m) = params
                .get("op")
                .and_then(|o| o.get("types"))
                .and_then(|t| t.get(MAIL))
                .and_then(Value::as_object)
            else {
                return Ok(json!({}));
            };
            // `sendStatus` is looked at for `cancelled` (only the module sets it or ends it) and for
            // `queued` (only the module queues a mail or takes it out of the queue); what a queued
            // mail is sent as is looked at too
            let status_written = m.contains_key("sendStatus");
            if host.is_system()? {
                return Ok(json!({}));
            }
            // a value written back unchanged passes (a client saving the whole object)
            // a create has nothing stored; an update whose object cannot be read fails with that
            let stored = match id.as_str().filter(|_| {
                params
                    .get("op")
                    .and_then(|o| o.get("op"))
                    .and_then(Value::as_str)
                    != Some("create")
            }) {
                Some(i) => part(&host.get_as_system(i)?, MAIL)
                    .cloned()
                    .unwrap_or_default(),
                None => Map::new(),
            };
            let status_of = |a: &Map<String, Value>| {
                a.get("sendStatus")
                    .and_then(Value::as_str)
                    .map(String::from)
            };
            let (was, will) = (
                status_of(&stored),
                if status_written {
                    status_of(m)
                } else {
                    status_of(&stored)
                },
            );
            let moved = |s: &str| (was.as_deref() == Some(s)) != (will.as_deref() == Some(s));
            let status_changed = status_written && (moved("cancelled") || moved("queued"));
            let changes = |k: &str| {
                m.get(k)
                    .is_some_and(|v| v != stored.get(k).unwrap_or(&Value::Null))
            };
            if let Some(k) = MODULE_ONLY
                .iter()
                .copied()
                .find(|k| changes(k))
                .or(status_changed.then_some("sendStatus"))
            {
                return Err(error(
                    "mail.module_only",
                    "this attribute of a mail is written only by the module",
                    json!({ "id": id, "attribute": k, "hint": "queue rendered mails with sendRendered; leave this attribute as it is" }),
                ));
            }
            // a queued mail (and one cancelled from the window, which the drone may still hold, and
            // one waiting for its TNEF parts, or a mail nested in such a one) changes only through
            // the module
            let nested_protected =
                !stored.is_empty() && id.as_str().is_some_and(|i| protected_mail(host, i));
            if (protected_attrs(&stored) || nested_protected)
                && let Some(k) = QUEUED_FIXED
                    .iter()
                    .copied()
                    .find(|k| changes(k))
                    .or_else(|| m.keys().map(String::as_str).find(|k| changes(k)))
            {
                return Err(fixed(&id, k));
            }
            Ok(json!({}))
        }
        Some("commit") => {
            let triggers = params
                .get("triggers")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let links = triggers.iter().any(|t| {
                t.get("end").and_then(Value::as_str) == Some("letterhead")
                    && t.get("on").and_then(Value::as_str) == Some("link")
            });
            let Some(mail) = id.as_str().filter(|_| links) else {
                return Ok(json!({}));
            };
            // a mail gone by the end of the order is fine
            let Ok(view) = host.get_as_system(mail) else {
                return Ok(json!({}));
            };
            let status = part(&view, MAIL)
                .and_then(|a| a.get("sendStatus"))
                .and_then(Value::as_str)
                .map(String::from);
            if status.as_deref() != Some("draft")
                || crate::order::has_order(&view)
                || crate::order::is_sent(&view)
            {
                return Err(error(
                    "mail.not_a_draft",
                    "only a draft can get a letterhead",
                    json!({ "id": mail, "sendStatus": status, "hint": "make a new draft with the letterhead" }),
                ));
            }
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}
