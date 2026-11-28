//! `import`: stores an original message as a mail with its header data, texts, attachments and
//! nested mails, in the caller's identity and in one order. Duplicates are found by `contentHash`:
//! in the same room the import is refused, in other rooms the new mail points to the original.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::parse::{self, Mail, Parsed};
use crate::{ATTACHMENT, Host, LINK_ATTACHMENT, LINK_CARRIER, LINK_DUPLICATE, LINK_MAILBOX, MAIL, MAILBOX, TEXT_HTML, TEXT_MD, TEXT_MDPLAIN, TEXT_TXT, clean, error};

/// Largest original read by module code, in bytes.
pub const MAX_ORIGINAL: usize = 16 * 1024 * 1024;
/// Page size of the duplicate search.
const PAGE: usize = 100;
/// Most pages of the duplicate search (a mail in more rooms than this is not followed further).
const MAX_PAGES: usize = 50;

fn str_param<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn bad(param: &str, description: &str, hint: &str) -> String {
    error("mail.bad_params", description, json!({ "param": param, "hint": hint }))
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// The attribute part of an object view for one type.
pub fn part<'a>(view: &'a Value, t: &str) -> Option<&'a Map<String, Value>> {
    view.get("parts")?.as_array()?.iter().find(|p| p.get("type").and_then(Value::as_str) == Some(t))?.get("attributes")?.as_object()
}

fn items(found: &Value) -> (Vec<Value>, Option<String>) {
    match found {
        Value::Array(a) => (a.clone(), None),
        Value::Object(o) => (
            o.get("items").and_then(Value::as_array).cloned().unwrap_or_default(),
            o.get("next").and_then(Value::as_str).map(String::from),
        ),
        _ => (Vec::new(), None),
    }
}

fn id_of(v: &Value) -> Option<String> {
    v.get("id").and_then(Value::as_str).map(String::from)
}

fn room_of(v: &Value) -> Option<String> {
    v.get("room").and_then(Value::as_str).map(String::from)
}

fn duplicate_of(view: &Value) -> Option<String> {
    view.get("references")?.get("duplicateOf")?.as_array()?.first()?.as_str().map(String::from)
}

fn created_at(v: &Value) -> String {
    v.get("created_at").or_else(|| v.get("_createdAt")).and_then(Value::as_str).unwrap_or("").to_string()
}

/// What the duplicate search found.
#[derive(Debug, PartialEq)]
pub enum Duplicates {
    /// A mail with this key is in the target room.
    SameRoom(String),
    /// Mails with this key are in other rooms; the original to point to, if one is readable.
    Elsewhere(Option<String>),
    None,
}

/// Looks for mails with `key` (`contentHash`); `room` is the target room.
pub fn duplicates(host: &dyn Host, key: &str, room: &str) -> Result<Duplicates, String> {
    if key.contains('\'') {
        return Ok(Duplicates::None);
    }
    let mut hits: Vec<Value> = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut filter = json!({ "where": format!("contentHash = '{key}'"), "limit": PAGE });
        if let Some(a) = &after {
            filter["after"] = json!(a);
        }
        let (page, next) = items(&host.query(crate::DOCUMENT, &filter)?);
        if let Some(same) = page.iter().find(|v| room_of(v).as_deref() == Some(room)) {
            return Ok(Duplicates::SameRoom(id_of(same).unwrap_or_default()));
        }
        hits.extend(page);
        match next {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    if hits.is_empty() {
        return Ok(Duplicates::None);
    }
    Ok(Duplicates::Elsewhere(original(host, &hits)?))
}

/// The original of a star: the oldest readable hit without `duplicateOf`; else the readable target
/// (itself without `duplicateOf`) of a hit's `duplicateOf`, oldest hit first; else the oldest
/// readable hit. Hits are ordered by `created_at` (as time, then id) from the query, so `get` runs
/// only until the original is found.
fn original(host: &dyn Host, hits: &[Value]) -> Result<Option<String>, String> {
    let mut ordered: Vec<(DateTime<Utc>, String)> = hits
        .iter()
        .filter_map(|h| {
            let id = id_of(h)?;
            let t = DateTime::parse_from_rfc3339(&created_at(h)).map(|t| t.with_timezone(&Utc)).unwrap_or(DateTime::<Utc>::MAX_UTC);
            Some((t, id))
        })
        .collect();
    ordered.sort();
    let mut readable: Vec<(String, Option<String>)> = Vec::new(); // (id, duplicateOf), oldest first
    for (_, id) in &ordered {
        let Ok(view) = host.get(id) else { continue };
        let dup = duplicate_of(&view);
        if dup.is_none() {
            return Ok(Some(id.clone()));
        }
        readable.push((id.clone(), dup));
    }
    for (_, target) in &readable {
        if let Some(t) = target
            && let Ok(view) = host.get(t)
            && duplicate_of(&view).is_none()
        {
            return Ok(Some(t.clone()));
        }
    }
    Ok(readable.first().map(|(id, _)| id.clone()))
}

fn put(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(v) = value {
        map.insert(key.into(), v);
    }
}

fn list(v: &[String]) -> Option<Value> {
    if v.is_empty() { None } else { Some(json!(v)) }
}

fn mail_attributes(m: &Mail, extra: &Map<String, Value>) -> Map<String, Value> {
    let h = &m.header;
    let mut a = Map::new();
    a.insert("title".into(), json!(h.title()));
    a.insert("documentDate".into(), json!(m.document_date()));
    put(&mut a, "sender", h.sender().map(Value::from));
    put(&mut a, "contentHash", m.key.clone().map(Value::from));
    put(&mut a, "subject", h.subject.clone().map(Value::from));
    put(&mut a, "from", h.from.clone().map(Value::from));
    put(&mut a, "to", list(&h.to));
    put(&mut a, "cc", list(&h.cc));
    put(&mut a, "bcc", list(&h.bcc));
    put(&mut a, "replyTo", list(&h.reply_to));
    put(&mut a, "recipients", list(&h.recipients()));
    put(&mut a, "sentAt", h.sent_at.map(|t| json!(stamp(t))));
    put(&mut a, "dateAsWritten", h.date_as_written.clone().map(Value::from));
    a.insert("receivedAt".into(), json!(stamp(m.received_at)));
    put(&mut a, "messageId", h.message_id.clone().map(Value::from));
    put(&mut a, "inReplyTo", h.in_reply_to.clone().map(Value::from));
    put(&mut a, "references", list(&h.references));
    put(&mut a, "contentType", h.content_type.clone().map(Value::from));
    for (k, v) in extra {
        a.insert(k.clone(), v.clone());
    }
    a
}

fn texts(ops: &mut Vec<Value>, r: &str, m: &Mail) {
    for (t, v) in [(TEXT_TXT, &m.txt), (TEXT_HTML, &m.html), (TEXT_MD, &m.md), (TEXT_MDPLAIN, &m.mdplain)] {
        if let Some(content) = v {
            ops.push(json!({ "op": "text", "id": r, "textType": t, "content": content }));
        }
    }
}

/// Where the created objects of one mail are reported.
#[derive(Default)]
struct Refs {
    attachments: Vec<String>,
    embedded: Vec<String>,
}

/// The operations for one mail (`r` is its local name) and, recursively, its nested mails.
/// Where a mail goes: room and mailbox.
struct Target<'a> {
    room: &'a str,
    mailbox: Option<&'a str>,
}

fn mail_ops(ops: &mut Vec<Value>, refs: &mut Refs, m: &Mail, r: &str, to: &Target<'_>, extra: &Map<String, Value>, filename: &str) {
    let (room, mailbox) = (to.room, to.mailbox);
    ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { MAIL: mail_attributes(m, extra) } }));
    ops.push(json!({ "op": "content", "id": r, "mediaType": "message/rfc822", "filename": filename, "base64": B64.encode(&m.raw) }));
    texts(ops, r, m);
    if let Some(mb) = mailbox {
        ops.push(json!({ "op": "link", "reference": LINK_MAILBOX, "from": r, "to": mb }));
    }
    let date = m.document_date();
    for (i, a) in m.attachments.iter().enumerate() {
        let ar = format!("{r}_a{}", i + 1);
        let mut attrs = Map::new();
        attrs.insert("title".into(), json!(a.name));
        attrs.insert("documentDate".into(), json!(date));
        attrs.insert("contentHash".into(), json!(format!("sha256:{}", crate::hash::sha256_hex(&a.data))));
        attrs.insert("inline".into(), json!(a.inline));
        put(&mut attrs, "contentId", a.content_id.clone().map(Value::from));
        ops.push(json!({ "op": "create", "ref": ar, "room": room, "types": { ATTACHMENT: attrs } }));
        ops.push(json!({ "op": "link", "reference": LINK_ATTACHMENT, "from": ar, "to": r }));
        ops.push(json!({ "op": "content", "id": ar, "mediaType": a.media_type, "filename": a.name, "base64": B64.encode(&a.data) }));
        refs.attachments.push(ar);
    }
    for (i, e) in m.embedded.iter().enumerate() {
        let er = format!("{r}_e{}", i + 1);
        let mut inner = Refs::default();
        mail_ops(ops, &mut inner, &e.mail, &er, to, &Map::new(), &e.name);
        ops.push(json!({ "op": "link", "reference": LINK_CARRIER, "from": er, "to": r }));
        refs.embedded.push(er);
        refs.embedded.extend(inner.embedded);
        // attachments of nested mails are reported with their mail, not at the top
    }
}

/// The operations of one order that store a parsed message.
pub fn import_ops(p: &Parsed, room: &str, mailbox: Option<&str>, folder: Option<&str>, flags: &[String], filename: &str, original: Option<&str>) -> (Value, Vec<String>, Vec<String>) {
    let mut extra = Map::new();
    put(&mut extra, "folder", folder.map(Value::from));
    put(&mut extra, "flags", list(flags));
    let mut ops = Vec::new();
    let mut refs = Refs::default();
    mail_ops(&mut ops, &mut refs, &p.mail, "m", &Target { room, mailbox }, &extra, filename);
    if let Some(o) = original {
        ops.push(json!({ "op": "link", "reference": LINK_DUPLICATE, "from": "m", "to": o }));
    }
    let top: Vec<String> = refs.attachments.into_iter().filter(|r| r.starts_with("m_a")).collect();
    (Value::Array(ops), top, refs.embedded)
}

/// `import {mailbox | room, base64, filename?, receivedAt?, folder?, flags?}`.
pub fn import(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (room, mailbox) = match (str_param(params, "mailbox"), str_param(params, "room")) {
        (Some(_), Some(_)) => return Err(bad("room", "give either mailbox or room, not both", "the mail goes to the room of the mailbox; leave out room")),
        (Some(mb), None) => {
            let view = host.get(mb).map_err(|_| error("mail.not_a_mailbox", "the mailbox cannot be read", json!({ "id": mb, "hint": "give the id of a mailbox you can read" })))?;
            if part(&view, MAILBOX).is_none() {
                return Err(error("mail.not_a_mailbox", "the object is not a mailbox", json!({ "id": mb, "hint": "give the id of a mail:Mailbox" })));
            }
            let room = room_of(&view).ok_or_else(|| error("mail.not_a_mailbox", "the mailbox has no room", json!({ "id": mb })))?;
            (room, Some(mb.to_string()))
        }
        (None, Some(r)) => (r.to_string(), None),
        (None, None) => return Err(bad("mailbox", "mailbox (or room) is required", "give the id of the target mailbox")),
    };
    let encoded = str_param(params, "base64").ok_or_else(|| bad("base64", "base64 (the original message) is required", "send the message as base64"))?;
    let cleaned: String = encoded.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.len() / 4 * 3 > MAX_ORIGINAL + 3 {
        return Err(too_large(None));
    }
    let original = B64.decode(cleaned.as_bytes()).map_err(|e| error("mail.bad_base64", "base64 cannot be decoded", json!({ "reason": e.to_string(), "hint": "send standard base64 (RFC 4648)" })))?;
    if original.len() > MAX_ORIGINAL {
        return Err(too_large(Some(original.len())));
    }
    let received_at = match str_param(params, "receivedAt") {
        None => None,
        Some(s) => Some(DateTime::parse_from_rfc3339(s).map_err(|_| bad("receivedAt", "receivedAt is not an RFC 3339 time", "for example 2026-11-26T09:00:00Z"))?.with_timezone(&Utc)),
    };
    let filename = str_param(params, "filename").and_then(clean::filename).unwrap_or_else(|| "mail.eml".to_string());
    let folder = str_param(params, "folder").map(clean::line).filter(|s| !s.is_empty());
    let flags: Vec<String> = params
        .get("flags")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(clean::line).filter(|s| !s.is_empty()).take(clean::MAX_ADDRESSES).collect())
        .unwrap_or_default();

    let parsed = parse::parse(&original, received_at)?;
    let key = parsed.mail.key.clone().unwrap_or_default();
    let dup = duplicates(host, &key, &room)?;
    let original_id = match dup {
        Duplicates::SameRoom(existing) => {
            return Err(error(
                "mail.duplicate",
                "this mail is already stored in this mailbox",
                json!({ "existing": existing, "hint": "nothing to do: the mail is there already" }),
            ));
        }
        Duplicates::Elsewhere(o) => o,
        Duplicates::None => None,
    };

    let (ops, top, embedded) = import_ops(&parsed, &room, mailbox.as_deref(), folder.as_deref(), &flags, &filename, original_id.as_deref());
    let created = host.order(&ops)?;
    let id = |r: &str| created.get(r).and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report a created object", json!({ "ref": r })));
    let warnings: Vec<Value> = parsed.warnings.iter().map(|w| json!({ "error_id": w.id, "params": { "detail": w.detail } })).collect();
    Ok(json!({
        "mail": id("m")?,
        "attachments": top.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()?,
        "embedded": embedded.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()?,
        "duplicateOf": original_id,
        "warnings": warnings,
    }))
}

fn too_large(size: Option<usize>) -> String {
    error(
        "mail.too_large",
        "the original is larger than module code can read",
        json!({ "limit": MAX_ORIGINAL, "size": size, "hint": "upload larger mails with their large parts separately (stripped and parts)" }),
    )
}
