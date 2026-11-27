//! Operations of the mail module, written against a small `Host` trait so that they can be tested
//! without the kernel. The component (`mail-ops`) implements `Host` on the kernel's connection.
//!
//! * `import {room, base64, filename?, receivedAt?}` reads an RFC 822 message and creates, in one
//!   order, the mail (header data, original as content, texts) and one attachment per attached
//!   part.
//! * `reply {id}` returns a reply draft for a mail; it reads only.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, SecondsFormat, Utc};
use mail_parser::{Address, AddressList, Message, MessageParser, PartKind};
use serde_json::{Map, Value, json};

pub const MAIL: &str = "mail:Mail";
pub const ATTACHMENT: &str = "mail:MailAttachment";
pub const LINK: &str = "mail:MailAttachment.mail";
pub const TEXT_MARKDOWN: &str = "mail:markdown";
pub const TEXT_HTML: &str = "mail:html";

/// Largest original accepted by `import`, after base64 decoding.
pub const MAX_ORIGINAL: usize = 25 * 1024 * 1024;

/// Subject stored when the message has none (the attribute is required).
pub const NO_SUBJECT: &str = "(no subject)";

/// What the operations need from the kernel. All calls act in the caller's identity, so the
/// kernel checks every read and write against the caller's rights.
pub trait Host {
    /// One object as the kernel's object view (`parts` with attributes per type).
    fn get(&self, id: &str) -> Result<Value, String>;
    /// Objects of a type; `filter` as in the kernel's `query`.
    fn query(&self, type_: &str, filter: &Value) -> Result<Value, String>;
    /// Apply operations in the open order; returns `{local name: id}`.
    fn order(&self, ops: &Value) -> Result<Value, String>;
}

/// A module error as the kernel expects it: JSON with `error_id`, `description`, `params`.
pub fn error(id: &str, description: &str, params: Value) -> String {
    json!({ "error_id": id, "description": description, "params": params }).to_string()
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn from_parser(d: mail_parser::DateTime) -> Option<DateTime<Utc>> {
    if !d.is_valid() {
        return None;
    }
    DateTime::from_timestamp(d.to_timestamp(), 0)
}

fn addresses(list: Option<AddressList<'_>>, out: &mut Vec<String>) {
    let Some(list) = list else { return };
    for item in list.iter() {
        match item {
            Address::Mailbox(m) => {
                if let Some(a) = m.address() {
                    out.push(a.to_string());
                }
            }
            Address::Group(g) => out.extend(g.mailboxes().filter_map(|m| m.address().map(String::from))),
        }
    }
}

fn first_address(list: Option<AddressList<'_>>) -> Option<String> {
    let mut v = Vec::new();
    addresses(list, &mut v);
    v.into_iter().next()
}

/// One attachment read from a message.
#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub title: String,
    pub filename: Option<String>,
    pub media_type: String,
    pub data: Vec<u8>,
}

/// What `import` takes from a message, before anything is written.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub received_at: DateTime<Utc>,
    pub sender: String,
    pub subject: String,
    pub recipients: Vec<String>,
    pub message_id: Option<String>,
    pub markdown: Option<String>,
    pub html: Option<String>,
    pub attachments: Vec<Attachment>,
}

fn media_type(ct: Option<mail_parser::ContentType<'_>>, fallback: &str) -> String {
    match ct {
        Some(c) => match c.subtype() {
            Some(s) => format!("{}/{}", c.ctype(), s).to_ascii_lowercase(),
            None => c.ctype().to_ascii_lowercase(),
        },
        None => fallback.to_string(),
    }
}

/// Reads the header data, texts and attachments of a message. `received_at` overrides the date
/// taken from the message.
pub fn parse(raw: &[u8], received_at: Option<DateTime<Utc>>) -> Result<Parsed, String> {
    let message: Message<'_> =
        MessageParser::default().parse(raw).ok_or_else(|| error("mail.unparsable", "the original is not an RFC 822 message", json!({})))?;

    let received_at = received_at
        .or_else(|| message.received().and_then(|r| r.date()).and_then(from_parser))
        .or_else(|| message.date().and_then(from_parser))
        .ok_or_else(|| error("mail.no_date", "the message has neither a Received nor a Date field; give receivedAt", json!({})))?;

    let sender = first_address(message.from())
        .or_else(|| first_address(message.sender()))
        .ok_or_else(|| error("mail.no_sender", "the message has no sender address (From or Sender)", json!({})))?;

    let subject = match message.subject().map(str::trim) {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => NO_SUBJECT.to_string(),
    };

    let mut all = Vec::new();
    addresses(message.to(), &mut all);
    addresses(message.cc(), &mut all);
    addresses(message.bcc(), &mut all);
    let mut recipients: Vec<String> = Vec::new();
    for a in all {
        if !recipients.iter().any(|r| r.eq_ignore_ascii_case(&a)) {
            recipients.push(a);
        }
    }

    let message_id = message.message_id().map(|m| m.trim().trim_start_matches('<').trim_end_matches('>').to_string()).filter(|m| !m.is_empty());

    let root = message.root();
    let has_html = root.parts().any(|p| matches!(p.kind(), PartKind::Html) && p.in_html_body());
    let markdown = message.body_text(0).map(|t| t.into_owned());
    let html = if has_html { message.body_html(0).map(|t| t.into_owned()) } else { None };

    let mut attachments = Vec::new();
    for (n, part) in message.attachments().enumerate() {
        let filename = part.attachment_name().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let is_message = part.is_message();
        let mut title = filename.clone().unwrap_or_else(|| format!("attachment-{}", n + 1));
        let mut name = filename.clone();
        if is_message && filename.is_none() {
            title = format!("attachment-{}.eml", n + 1);
            name = Some(title.clone());
        }
        let fallback = if is_message { "message/rfc822" } else { "application/octet-stream" };
        attachments.push(Attachment { title, filename: name, media_type: media_type(part.content_type(), fallback), data: part.decoded().into_owned() });
    }

    Ok(Parsed { received_at, sender, subject, recipients, message_id, markdown, html, attachments })
}

/// The operations of one order that store a parsed message with its original.
pub fn import_ops(p: &Parsed, room: &str, original: &[u8], filename: &str) -> Value {
    let mut mail = Map::new();
    mail.insert("receivedAt".into(), json!(stamp(p.received_at)));
    mail.insert("sender".into(), json!(p.sender));
    mail.insert("subject".into(), json!(p.subject));
    if !p.recipients.is_empty() {
        mail.insert("recipients".into(), json!(p.recipients));
    }
    if let Some(id) = &p.message_id {
        mail.insert("messageId".into(), json!(id));
    }
    let mut ops = vec![
        json!({ "op": "create", "ref": "m", "room": room, "types": { MAIL: mail } }),
        json!({ "op": "content", "id": "m", "mediaType": "message/rfc822", "filename": filename, "base64": B64.encode(original) }),
    ];
    if let Some(t) = &p.markdown {
        ops.push(json!({ "op": "text", "id": "m", "textType": TEXT_MARKDOWN, "content": t }));
    }
    if let Some(t) = &p.html {
        ops.push(json!({ "op": "text", "id": "m", "textType": TEXT_HTML, "content": t }));
    }
    let day = p.received_at.format("%Y-%m-%d").to_string();
    for (i, a) in p.attachments.iter().enumerate() {
        let r = format!("a{}", i + 1);
        ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { ATTACHMENT: { "title": a.title, "documentDate": day } } }));
        ops.push(json!({ "op": "link", "reference": LINK, "from": r, "to": "m" }));
        let mut c = json!({ "op": "content", "id": r, "mediaType": a.media_type, "base64": B64.encode(&a.data) });
        if let Some(f) = &a.filename {
            c["filename"] = json!(f);
        }
        ops.push(c);
    }
    Value::Array(ops)
}

fn str_param<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The id of an existing mail with this message id, if the caller can read one.
fn existing(host: &dyn Host, message_id: &str) -> Result<Option<String>, String> {
    let found = host.query(MAIL, &json!({ "messageId": message_id }))?;
    let first = match &found {
        Value::Array(a) => a.first(),
        Value::Object(o) => o.get("items").and_then(Value::as_array).and_then(|a| a.first()),
        _ => None,
    };
    Ok(first.and_then(|o| o["id"].as_str()).map(String::from))
}

/// `import {room, base64, filename?, receivedAt?}`.
pub fn import(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let room = str_param(params, "room").ok_or_else(|| error("mail.bad_params", "room (id of the target room) is required", json!({ "param": "room" })))?;
    let encoded = str_param(params, "base64").ok_or_else(|| error("mail.bad_params", "base64 (the original message) is required", json!({ "param": "base64" })))?;
    let cleaned: String = encoded.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.len() / 4 * 3 > MAX_ORIGINAL + 3 {
        return Err(error("mail.too_large", "the original is larger than the limit", json!({ "limit": MAX_ORIGINAL })));
    }
    let original = B64.decode(cleaned.as_bytes()).map_err(|e| error("mail.bad_base64", "base64 cannot be decoded", json!({ "reason": e.to_string() })))?;
    if original.len() > MAX_ORIGINAL {
        return Err(error("mail.too_large", "the original is larger than the limit", json!({ "limit": MAX_ORIGINAL, "size": original.len() })));
    }
    let received_at = match str_param(params, "receivedAt") {
        None => None,
        Some(s) => Some(
            DateTime::parse_from_rfc3339(s)
                .map_err(|_| error("mail.bad_params", "receivedAt is not an RFC 3339 time", json!({ "param": "receivedAt" })))?
                .with_timezone(&Utc),
        ),
    };
    let filename = str_param(params, "filename").unwrap_or("mail.eml");

    let parsed = parse(&original, received_at)?;
    if let Some(mid) = &parsed.message_id
        && let Some(id) = existing(host, mid)?
    {
        return Ok(json!({ "mail": id, "attachments": [], "duplicate": true }));
    }
    let created = host.order(&import_ops(&parsed, room, &original, filename))?;
    let id = |r: &str| created[r].as_str().map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report a created object", json!({ "ref": r })));
    let mail = id("m")?;
    let attachments = (1..=parsed.attachments.len()).map(|i| id(&format!("a{i}"))).collect::<Result<Vec<_>, _>>()?;
    Ok(json!({ "mail": mail, "attachments": attachments, "duplicate": false }))
}

/// Attributes of one type part of an object view.
fn part<'a>(view: &'a Value, t: &str) -> Option<&'a Map<String, Value>> {
    view["parts"].as_array()?.iter().find(|p| p["type"] == t)?["attributes"].as_object()
}

/// Subject of a reply: `Re: ` once.
pub fn reply_subject(subject: &str) -> String {
    let s = subject.trim();
    // compare bytes, not a str slice: a slice through a multi-byte character would panic
    if s.as_bytes().get(..3).is_some_and(|p| p.eq_ignore_ascii_case(b"re:")) { s.to_string() } else { format!("Re: {s}") }
}

/// A reply draft as RFC 822 text (UTF-8 subject encoded per RFC 2047 when needed).
pub fn reply_eml(to: &str, subject: &str, in_reply_to: Option<&str>, body: &str) -> String {
    let subj = if subject.is_ascii() { subject.to_string() } else { format!("=?UTF-8?B?{}?=", B64.encode(subject.as_bytes())) };
    let mut s = format!("To: {to}\r\nSubject: {subj}\r\n");
    if let Some(id) = in_reply_to {
        s.push_str(&format!("In-Reply-To: <{id}>\r\nReferences: <{id}>\r\n"));
    }
    s.push_str("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n");
    s.push_str(&body.replace('\n', "\r\n"));
    s
}

/// `reply {id}`: a reply draft; nothing is written or sent.
pub fn reply(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| error("mail.bad_params", "id (the mail) is required", json!({ "param": "id" })))?;
    let view = host.get(id)?;
    let attrs = part(&view, MAIL).ok_or_else(|| error("mail.not_a_mail", "the object is not a mail", json!({ "id": id })))?;
    let sender = attrs.get("sender").and_then(Value::as_str).unwrap_or_default().to_string();
    let subject = reply_subject(attrs.get("subject").and_then(Value::as_str).unwrap_or_default());
    let mid = attrs.get("messageId").and_then(Value::as_str).filter(|s| !s.is_empty());
    let when = attrs.get("receivedAt").and_then(Value::as_str).unwrap_or_default();
    let body = format!("\n\nOn {when}, {sender} wrote:\n");
    let eml = reply_eml(&sender, &subject, mid, &body);
    Ok(json!({ "to": [sender], "subject": subject, "inReplyTo": mid, "markdown": body, "eml": B64.encode(eml.as_bytes()) }))
}

#[cfg(test)]
mod tests;
