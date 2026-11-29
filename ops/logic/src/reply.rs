//! `reply {id}`: a reply draft for a mail; nothing is written or sent. It goes to `replyTo`, else to
//! `from`; the body starts with the line that names date and sender, the text of the mail is not
//! quoted; the draft has no `From` and no `Date`. Every value that goes into a
//! header line is cleaned again here, because it may have been changed through the API after the
//! import.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use crate::import::part;
use crate::{Host, MAIL, clean, error};

/// Subject of a reply: `Re: ` once (a subject that starts with `re:` in any case stays as it is).
pub fn reply_subject(subject: &str) -> String {
    let s = clean::line(subject);
    // compare bytes, not a str slice: a slice through a multi-byte character would panic
    if s.as_bytes().get(..3).is_some_and(|p| p.eq_ignore_ascii_case(b"re:")) { s } else { format!("Re: {s}").trim_end().to_string() }
}

/// Whether an address can go into a header unchanged: printable ASCII, exactly one `@` with a
/// non-empty local part and domain, no characters that end or split an address.
pub(crate) fn address_ok(a: &str) -> bool {
    let mut halves = a.split('@');
    let (Some(local), Some(domain), None) = (halves.next(), halves.next(), halves.next()) else { return false };
    !local.is_empty()
        && !domain.is_empty()
        && a.chars().all(|c| c.is_ascii_graphic() && !"<>,;:\"()[]\\".contains(c))
}

pub(crate) fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_graphic() && c != '<' && c != '>')
}

/// A header value as RFC 2047 encoded words of at most 75 characters each, folded onto
/// continuation lines; ASCII values stay as they are.
pub(crate) fn encoded_words(value: &str) -> String {
    if value.is_ascii() {
        return value.to_string();
    }
    // "=?UTF-8?B?" + "?=" is 12 characters; 63 characters of base64 carry 45 bytes, cut at characters
    let mut words = Vec::new();
    let mut chunk = String::new();
    for c in value.chars() {
        if chunk.len() + c.len_utf8() > 45 {
            words.push(format!("=?UTF-8?B?{}?=", B64.encode(chunk.as_bytes())));
            chunk.clear();
        }
        chunk.push(c);
    }
    if !chunk.is_empty() {
        words.push(format!("=?UTF-8?B?{}?=", B64.encode(chunk.as_bytes())));
    }
    words.join("\r\n ")
}

/// A reply draft as RFC 822 text. Every value is checked again here (the function is public):
/// addresses and ids that do not fit a header are left out, the subject is one line, a non-ASCII
/// subject is encoded per RFC 2047.
pub fn reply_eml(to: &[String], subject: &str, in_reply_to: Option<&str>, references: &[String], body: &str) -> String {
    let to: Vec<&String> = to.iter().filter(|a| address_ok(a)).collect();
    let subj = encoded_words(&clean::line(subject));
    let mut s = String::new();
    if !to.is_empty() {
        s.push_str(&format!("To: {}\r\n", to.iter().map(|a| a.as_str()).collect::<Vec<_>>().join(", ")));
    }
    s.push_str(&format!("Subject: {subj}\r\n"));
    if let Some(id) = in_reply_to.filter(|i| id_ok(i)) {
        s.push_str(&format!("In-Reply-To: <{id}>\r\n"));
    }
    let refs: Vec<String> = references.iter().filter(|r| id_ok(r)).map(|r| format!("<{r}>")).collect();
    if !refs.is_empty() {
        s.push_str(&format!("References: {}\r\n", refs.join(" ")));
    }
    s.push_str("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n");
    s.push_str(&clean::text(body).replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n"));
    s
}

fn text(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs.get(key).and_then(Value::as_str).map(clean::line).filter(|s| !s.is_empty())
}

fn texts(attrs: &Map<String, Value>, key: &str) -> Vec<String> {
    attrs.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(clean::line).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

/// `reply {id}`: returns `{to, subject, inReplyTo, references, markdown, eml, warnings}`; `eml` is
/// base64, `warnings` names addresses left out (`mail.address_dropped`).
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
