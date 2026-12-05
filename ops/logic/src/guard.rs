//! `checkMail`: hook on mails. Before every create and update, attributes only the module writes
//! (those of `sendRendered` and of the send window) are refused unless the order is the module's own, written as its
//! carrier (`mail.module_only`). At the end of an order that links a letterhead to a mail, the mail
//! must be a draft (`mail.not_a_draft`): a letterhead frames only what is still to be built.

use serde_json::{Value, json};

use crate::import::part;
use crate::{Host, MAIL, error};

/// Attributes of a mail written only by the module, as its carrier.
pub const MODULE_ONLY: [&str; 5] = ["campaign", "campaignKey", "prerendered", "inWindow", "queueMailbox"];

pub fn check_mail(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = params.get("id").cloned().unwrap_or(Value::Null);
    match params.get("phase").and_then(Value::as_str) {
        Some("before") => {
            let Some(m) = params.get("op").and_then(|o| o.get("types")).and_then(|t| t.get(MAIL)).and_then(Value::as_object) else {
                return Ok(json!({}));
            };
            if let Some(k) = MODULE_ONLY.iter().find(|k| m.contains_key(**k))
                && !host.is_system()?
            {
                return Err(error("mail.module_only", "this attribute of a mail is written only by the module", json!({ "id": id, "attribute": k, "hint": "queue rendered mails with sendRendered" })));
            }
            Ok(json!({}))
        }
        Some("commit") => {
            let one = [params.clone()];
            let triggers = params.get("triggers").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&one);
            let links = triggers.iter().any(|t| t.get("end").and_then(Value::as_str) == Some("letterhead") && t.get("on").and_then(Value::as_str) == Some("link"));
            if !links {
                return Ok(json!({}));
            }
            let Some(mail) = id.as_str() else { return Ok(json!({})) };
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
