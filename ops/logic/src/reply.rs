//! `reply {id}`: a reply draft for a mail; nothing is written or sent. It goes to `replyTo`, else to
//! `from`; the body starts with the line that names date and sender, the text of the mail is not
//! quoted. The draft is built like every message of the module (`send::build_message`): `From` is
//! the sender address of the mail's mailbox (else `unknown@i3cm.invalid`, with a warning), `Date`
//! and `Message-ID` are those of the moment. Every value that goes into a header line is cleaned
//! again here, because it may have been changed through the API after the import.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use crate::forward::escape_markdown;
use crate::import::part;
use crate::send::{Outgoing, build_message, message_id};
use crate::{Host, MAIL, MAILBOX, clean, error};

/// `From` of a reply draft when the mail's mailbox names no sender address (or cannot be read).
pub const NO_SENDER: &str = "unknown@i3cm.invalid";

/// Subject of a reply: `Re: ` once (a subject that starts with `re:` in any case stays as it is).
pub fn reply_subject(subject: &str) -> String {
    let s = clean::line(subject);
    // compare bytes, not a str slice: a slice through a multi-byte character would panic
    if s.as_bytes()
        .get(..3)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"re:"))
    {
        s
    } else {
        format!("Re: {s}").trim_end().to_string()
    }
}

/// Whether an address can go into a header unchanged: printable ASCII, exactly one `@` with a
/// non-empty local part and domain, no characters that end or split an address.
pub(crate) fn address_ok(a: &str) -> bool {
    let mut halves = a.split('@');
    let (Some(local), Some(domain), None) = (halves.next(), halves.next(), halves.next()) else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && a.chars()
            .all(|c| c.is_ascii_graphic() && !"<>,;:\"()[]\\".contains(c))
}

pub(crate) fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_graphic() && c != '<' && c != '>')
}

fn text(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty())
}

fn texts(attrs: &Map<String, Value>, key: &str) -> Vec<String> {
    attrs
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(clean::line)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// `reply {id}`: returns `{to, subject, inReplyTo, references, markdown, eml, warnings}`; `eml` is
/// base64, `warnings` names addresses left out (`mail.address_dropped`) and a `From` that is not
/// the mailbox's (`mail.no_sender`, `mail.not_a_mailbox`).
pub fn reply(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let id = id.ok_or_else(|| {
        error(
            "mail.bad_params",
            "id (the mail) is required",
            json!({ "param": "id", "hint": "give the id of a mail" }),
        )
    })?;
    let view = host.get(id)?;
    // read as the carrier: a caller may not read the mail's `mail:CutRecord`
    crate::uncut::refuse_uncut(id, &host.get_as_system(id).unwrap_or_else(|_| view.clone()))?;
    let attrs = part(&view, MAIL).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": id, "hint": "give the id of a mail:Mail" }),
        )
    })?;
    // `sender` and `title` belong to the document part; the kernel may report them under either type
    let doc = part(&view, crate::DOCUMENT);
    let get = |k: &str| text(attrs, k).or_else(|| doc.and_then(|d| text(d, k)));

    let reply_to = texts(attrs, "replyTo");
    let candidates = if reply_to.is_empty() {
        get("from").into_iter().collect()
    } else {
        reply_to
    };
    let mut warnings = Vec::new();
    let to: Vec<String> = candidates
        .into_iter()
        .filter(|a| {
            let ok = address_ok(a);
            if !ok {
                warnings.push(
                    json!({ "error_id": "mail.address_dropped", "params": { "address": a } }),
                );
            }
            ok
        })
        .collect();
    let subject = reply_subject(&get("subject").unwrap_or_default());
    let mid = get("messageId").filter(|m| id_ok(m));
    let mut references: Vec<String> = texts(attrs, "references")
        .into_iter()
        .filter(|r| id_ok(r))
        .collect();
    if let Some(m) = &mid
        && !references.contains(m)
    {
        references.push(m.clone());
    }
    let when = get("sentAt")
        .or_else(|| get("receivedAt"))
        .unwrap_or_default();
    let who = get("sender").or_else(|| get("from")).unwrap_or_default();
    // the names are text, not Markdown of their own
    let body = format!(
        "\n\nOn {}, {} wrote:\n",
        escape_markdown(&when),
        escape_markdown(&who)
    );
    // the address that answers: only the sender address of the mail's mailbox, never a guess
    let mb = view
        .get("references")
        .and_then(|r| r.get("mailbox"))
        .and_then(Value::as_array)
        .and_then(|l| l.first())
        .and_then(Value::as_str)
        .map(String::from);
    let from = match &mb {
        None => {
            warnings.push(json!({ "error_id": "mail.no_sender", "params": { "hint": "the mail belongs to no mailbox; set From when sending" } }));
            NO_SENDER.to_string()
        }
        Some(m) => match host
            .get(m)
            .ok()
            .as_ref()
            .and_then(|v| part(v, MAILBOX).cloned())
        {
            None => {
                warnings.push(json!({ "error_id": "mail.not_a_mailbox", "params": { "mailbox": m, "hint": "the mailbox of the mail cannot be read; set From when sending" } }));
                NO_SENDER.to_string()
            }
            Some(a) => match crate::send::sender_of(&a) {
                Some(x) => x,
                None => {
                    warnings.push(json!({ "error_id": "mail.no_sender", "params": { "mailbox": m, "hint": "the mailbox has no address to send from" } }));
                    NO_SENDER.to_string()
                }
            },
        },
    };
    let now = host.now();
    let new_id = message_id(&format!("reply|{id}"), now, &from);
    let built = build_message(&Outgoing {
        from: &from,
        from_name: None,
        reply_to: &[],
        to: &to,
        cc: &[],
        bcc: &[],
        write_bcc: false,
        subject: &subject,
        date: now,
        message_id: &new_id,
        in_reply_to: mid.as_deref(),
        references: &references,
        body: &body,
        files: &[],
        extra: &[],
        frame: None,
    })?;
    let eml = built.eml;
    Ok(
        json!({ "to": to, "subject": subject, "inReplyTo": mid, "references": references, "markdown": body, "eml": B64.encode(&eml), "warnings": warnings }),
    )
}
