//! `checkMail`: hook on mails. Before every create and update, attributes only the module writes
//! (those of `sendRendered` and of the send window) are refused, when they change the stored value, unless the order is the module's own, written as its
//! carrier (`mail.module_only`); so is a `sendStatus` that sets or ends `cancelled`, or that puts a mail into `queued` (from another status, or created so). At the end of an order that links a letterhead to a mail, the mail
//! must be a draft (`mail.not_a_draft`): a letterhead frames only what is still to be built.

use serde_json::{Map, Value, json};

use crate::import::part;
use crate::{Host, MAIL, error};

/// Attributes of a mail written only by the module, as its carrier.
pub const MODULE_ONLY: [&str; 6] = ["campaign", "campaignKey", "campaignSlot", "prerendered", "inWindow", "queueMailbox"];

pub fn check_mail(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = params.get("id").cloned().unwrap_or(Value::Null);
    match params.get("phase").and_then(Value::as_str) {
        Some("before") => {
            let Some(m) = params.get("op").and_then(|o| o.get("types")).and_then(|t| t.get(MAIL)).and_then(Value::as_object) else {
                return Ok(json!({}));
            };
            // `sendStatus` is looked at for `cancelled` (only the module sets it or ends it) and for
            // `queued` (only the module queues a mail)
            let status_written = m.contains_key("sendStatus");
            if (!status_written && !MODULE_ONLY.iter().any(|k| m.contains_key(*k))) || host.is_system()? {
                return Ok(json!({}));
            }
            // a value written back unchanged passes (a client saving the whole object)
            // a create has nothing stored; an update whose object cannot be read fails with that
            let stored = match id.as_str().filter(|_| params.get("op").and_then(|o| o.get("op")).and_then(Value::as_str) != Some("create")) {
                Some(i) => part(&host.get_as_system(i)?, MAIL).cloned().unwrap_or_default(),
                None => Map::new(),
            };
            let was = stored.get("sendStatus").and_then(Value::as_str) == Some("cancelled");
            let will = m.get("sendStatus").and_then(Value::as_str) == Some("cancelled");
            let cancel_changed = status_written && was != will;
            let queued_now = status_written && m.get("sendStatus").and_then(Value::as_str) == Some("queued") && stored.get("sendStatus").and_then(Value::as_str) != Some("queued");
            if let Some(k) = MODULE_ONLY.iter().copied().find(|k| m.get(*k).is_some_and(|v| v != stored.get(*k).unwrap_or(&Value::Null))).or((cancel_changed || queued_now).then_some("sendStatus")) {
                return Err(error("mail.module_only", "this attribute of a mail is written only by the module", json!({ "id": id, "attribute": k, "hint": "queue rendered mails with sendRendered; leave this attribute as it is" })));
            }
            Ok(json!({}))
        }
        Some("commit") => {
            let triggers = params.get("triggers").and_then(Value::as_array).cloned().unwrap_or_default();
            let links = triggers.iter().any(|t| t.get("end").and_then(Value::as_str) == Some("letterhead") && t.get("on").and_then(Value::as_str) == Some("link"));
            let Some(mail) = id.as_str().filter(|_| links) else { return Ok(json!({})) };
            // a mail gone by the end of the order is fine
            let Ok(view) = host.get_as_system(mail) else { return Ok(json!({})) };
            let status = part(&view, MAIL).and_then(|a| a.get("sendStatus")).and_then(Value::as_str).map(String::from);
            if status.as_deref() != Some("draft") {
                return Err(error("mail.not_a_draft", "only a draft can get a letterhead", json!({ "id": mail, "sendStatus": status, "hint": "make a new draft with the letterhead" })));
            }
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}
