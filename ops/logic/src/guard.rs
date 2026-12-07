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
pub const MODULE_ONLY: [&str; 8] = [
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

/// The refusal of a change to a queued mail.
fn fixed(id: &Value, what: &str) -> String {
    error(
        "mail.module_only",
        "a queued mail is sent as it was queued and cannot be changed",
        json!({ "id": id, "attribute": what, "hint": "a queued mail cannot be withdrawn by editing it; wait for the drone's report" }),
    )
}

/// Whether a mail's attributes make it protected: queued, or cancelled while in the send window
/// (filter `reportable`), where the sending drone may still hold it.
fn protected_attrs(a: &Map<String, Value>) -> bool {
    match a.get("sendStatus").and_then(Value::as_str) {
        Some("queued") => true,
        Some("cancelled") => a.get("inWindow").and_then(Value::as_bool) != Some(false),
        _ => false,
    }
}

fn protected(view: &Value) -> bool {
    part(view, MAIL).is_some_and(protected_attrs)
}

pub fn check_mail(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = params.get("id").cloned().unwrap_or(Value::Null);
    match params.get("phase").and_then(Value::as_str) {
        Some("before") => {
            let on = params.get("on").and_then(Value::as_str);
            // a queued mail keeps its mailbox: relinked, it would leave the queue of its mailbox
            // and lie in a room its sender did not choose
            if matches!(on, Some("link" | "unlink")) {
                if params.get("end").and_then(Value::as_str) != Some("mailbox")
                    || host.is_system()?
                {
                    return Ok(json!({}));
                }
                if id
                    .as_str()
                    .and_then(|i| host.get_as_system(i).ok())
                    .is_some_and(|v| protected(&v))
                {
                    return Err(fixed(&id, "mailbox"));
                }
                return Ok(json!({}));
            }
            // the content of a queued mail and the texts of its message (`txt`, `html`) are fixed: the
            // drone sends what was queued; other texts (`md`, the searchable text) are not the message
            if matches!(on, Some("content" | "text")) {
                let message_text = matches!(
                    params.get("textType").and_then(Value::as_str),
                    Some(crate::TEXT_TXT | crate::TEXT_HTML | "txt" | "html")
                );
                if (on == Some("text") && !message_text) || host.is_system()? {
                    return Ok(json!({}));
                }
                let queued = id
                    .as_str()
                    .and_then(|i| host.get_as_system(i).ok())
                    .is_some_and(|v| {
                        part(&v, MAIL)
                            .and_then(|a| a.get("sendStatus"))
                            .and_then(Value::as_str)
                            == Some("queued")
                    });
                if queued {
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
            // a queued mail (and one cancelled from the window, which the drone may still hold)
            // changes only through the module
            if protected_attrs(&stored)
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
            if status.as_deref() != Some("draft") {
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
