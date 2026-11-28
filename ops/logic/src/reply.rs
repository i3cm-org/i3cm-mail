//! `reply {id}`: a reply draft for a mail; nothing is written or sent. Every value that goes into a
//! header line is cleaned again here, because it may have been changed through the API after the
//! import.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use crate::import::part;
use crate::{Host, MAIL, clean, error};

/// Subject of a reply: `Re: ` once.
pub fn reply_subject(subject: &str) -> String {
    let s = clean::line(subject);
    // compare bytes, not a str slice: a slice through a multi-byte character would panic
    if s.as_bytes().get(..3).is_some_and(|p| p.eq_ignore_ascii_case(b"re:")) { s } else { format!("Re: {s}").trim_end().to_string() }
}

/// Whether an address can go into a header unchanged: one line, printable ASCII or UTF-8 letters,
/// no characters that end or split an address.
fn address_ok(a: &str) -> bool {
    !a.is_empty() && a.contains('@') && !a.chars().any(|c| c.is_control() || c.is_whitespace() || "<>,;:\"()[]\\".contains(c))
}

fn id_ok(id: &str) -> bool {
    !id.is_empty() && !id.chars().any(|c| c.is_control() || c.is_whitespace() || c == '<' || c == '>')
}

/// A reply draft as RFC 822 text (a non-ASCII subject encoded per RFC 2047).
pub fn reply_eml(to: &[String], subject: &str, in_reply_to: Option<&str>, references: &[String], body: &str) -> String {
    let subject = clean::line(subject);
    let subj = if subject.is_ascii() { subject } else { format!("=?UTF-8?B?{}?=", B64.encode(subject.as_bytes())) };
    let mut s = String::new();
    if !to.is_empty() {
        s.push_str(&format!("To: {}\r\n", to.join(", ")));
    }
    s.push_str(&format!("Subject: {subj}\r\n"));
    if let Some(id) = in_reply_to {
        s.push_str(&format!("In-Reply-To: <{id}>\r\n"));
    }
    if !references.is_empty() {
        let refs: Vec<String> = references.iter().map(|r| format!("<{r}>")).collect();
        s.push_str(&format!("References: {}\r\n", refs.join(" ")));
    }
    s.push_str("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n");
    s.push_str(&body.replace("\r\n", "\n").replace('\n', "\r\n"));
    s
}

fn text(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs.get(key).and_then(Value::as_str).map(clean::line).filter(|s| !s.is_empty())
}

fn texts(attrs: &Map<String, Value>, key: &str) -> Vec<String> {
    attrs.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(clean::line).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

/// `reply {id}`.
pub fn reply(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = params.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let id = id.ok_or_else(|| error("mail.bad_params", "id (the mail) is required", json!({ "param": "id", "hint": "give the id of a mail" })))?;
    let view = host.get(id)?;
    let attrs = part(&view, MAIL).ok_or_else(|| error("mail.not_a_mail", "the object is not a mail", json!({ "id": id, "hint": "give the id of a mail:Mail" })))?;
    // `sender` and `title` belong to the document part; the kernel may report them under either type
    let doc = part(&view, crate::DOCUMENT);
    let get = |k: &str| text(attrs, k).or_else(|| doc.and_then(|d| text(d, k)));

    let reply_to = texts(attrs, "replyTo");
    let candidates = if reply_to.is_empty() { get("from").into_iter().collect() } else { reply_to };
    let mut warnings = Vec::new();
    let to: Vec<String> = candidates
        .into_iter()
        .filter(|a| {
            let ok = address_ok(a);
            if !ok {
                warnings.push(json!({ "error_id": "mail.address_dropped", "params": { "address": a } }));
            }
            ok
        })
        .collect();
    let subject = reply_subject(&get("subject").unwrap_or_default());
    let mid = get("messageId").filter(|m| id_ok(m));
    let mut references: Vec<String> = texts(attrs, "references").into_iter().filter(|r| id_ok(r)).collect();
    if let Some(m) = &mid
        && !references.contains(m)
    {
        references.push(m.clone());
    }
    let when = get("sentAt").or_else(|| get("receivedAt")).unwrap_or_default();
    let who = get("sender").or_else(|| get("from")).unwrap_or_default();
    let body = format!("\n\nOn {when}, {who} wrote:\n");
    let eml = reply_eml(&to, &subject, mid.as_deref(), &references, &body);
    Ok(json!({ "to": to, "subject": subject, "inReplyTo": mid, "references": references, "markdown": body, "eml": B64.encode(eml.as_bytes()), "warnings": warnings }))
}
