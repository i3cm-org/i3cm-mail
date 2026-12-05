//! `sendRendered`: mails rendered elsewhere (the mails of a mailing), queued for the sending drone
//! one per item. The parts come finished (HTML, text, inline images); the module adds the headers
//! of its mailbox, builds each message with the shared builder and stores it as a queued mail
//! (`prerendered`), which `sendJob` hands to the drone unchanged and `send` queues again unchanged
//! after a failure.
//!
//! One call is one transaction: every item is checked and built first (an item that fails gives
//! its error and is left out), then all mails are created in one order of the module's carrier;
//! a refusal of the kernel fails the whole call. An item with a `key` that a mail of the same
//! campaign in the mailbox's room already has is not created again: its id comes back with
//! `existing`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use i3cm_text::compose::{InlineImage, Parts};

use crate::deposit::DEPOSIT_HEADER;
use crate::import::{MAX_ORIGINAL, mail_attributes, part};
use crate::send::{File, MAX_ATTACHMENTS, MAX_RECIPIENTS, Outgoing, Rendered, addresses, assemble, bad, check_header, envelope, mailbox, message_id, no_sender, sender_of, stamp, str_param, too_large};
use crate::{Host, LINK_MAILBOX, MAIL, TEXT_HTML, TEXT_MD, TEXT_MDPLAIN, TEXT_TXT, clean, error, parse};

/// A value that can stand in a filter literal: printable ASCII without quotes and backslashes, at
/// most 200 characters.
pub(crate) fn literal_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 200 && v.chars().all(|c| c.is_ascii_graphic() && c != '\'' && c != '\\')
}

/// Most items of one call.
pub const MAX_ITEMS: usize = 50;
/// Most further headers of one call.
pub const MAX_HEADERS: usize = 20;
/// Most inline images of one item.
pub const MAX_IMAGES: usize = 100;
/// The type of a mailing; mail reads it in the caller's identity and needs no module of it.
pub const MAILING: &str = "massmail:Mailing";

fn not_released(campaign: &str) -> String {
    error("mail.campaign_not_released", "the campaign is not released for you to send", json!({ "campaign": campaign, "hint": "send only an approved mailing whose dispatcher you are" }))
}

/// A campaign may be sent by the caller: the mailing, read in the caller's identity, has `status`
/// `approved` and names the caller's account in the string attribute `dispatcher`. Anything else,
/// also a mailing the caller cannot read or a missing mailing module, is
/// `mail.campaign_not_released`.
pub(crate) fn check_campaign(host: &dyn Host, campaign: &str) -> Result<(), String> {
    let view = host.get(campaign).map_err(|_| not_released(campaign))?;
    let a = part(&view, MAILING).ok_or_else(|| not_released(campaign))?;
    let me = host.me()?;
    let approved = a.get("status").and_then(Value::as_str) == Some("approved");
    let dispatcher = a.get("dispatcher").and_then(Value::as_str);
    if !approved || dispatcher != Some(me.as_str()) {
        return Err(not_released(campaign));
    }
    Ok(())
}

/// The finished parts of one item: `text` (required), `html`, `images` (`{cid, filename,
/// mediaType, data}` with `data` base64, at most 100, only with `html`).
fn item_parts(p: &Value) -> Result<Parts, String> {
    let hint = "give parts as {\"text\": …, \"html\"?: …, \"images\"?: [{cid, filename, mediaType, data}]}";
    let p = p.as_object().ok_or_else(|| bad("parts", "parts must be an object", hint))?;
    let text = p.get("text").and_then(Value::as_str).ok_or_else(|| bad("parts", "parts.text is required", hint))?;
    let html = match p.get("html") {
        None | Some(Value::Null) => None,
        Some(Value::String(h)) => Some(h.clone()),
        Some(_) => return Err(bad("parts", "parts.html must be a string", hint)),
    };
    let mut images = Vec::new();
    if let Some(list) = p.get("images").filter(|v| !v.is_null()) {
        let list = list.as_array().ok_or_else(|| bad("parts", "parts.images must be a list", hint))?;
        if list.len() > MAX_IMAGES {
            return Err(error("mail.too_many_parts", "more images than one mail takes", json!({ "limit": MAX_IMAGES, "hint": "link further images" })));
        }
        for i in list {
            let s = |k: &str| i.get(k).and_then(Value::as_str).map(String::from);
            let (Some(cid), Some(filename), Some(media_type), Some(data)) = (s("cid"), s("filename"), s("mediaType"), s("data")) else {
                return Err(bad("parts", "every image needs cid, filename, mediaType and data", hint));
            };
            let bytes = B64.decode(data.trim()).map_err(|_| bad("parts", "the data of an image is not base64", hint))?;
            images.push(InlineImage { cid, filename: clean::line(&filename), bytes, media_type });
        }
    }
    if html.is_none() && !images.is_empty() {
        return Err(bad("parts", "images need an HTML part that shows them", hint));
    }
    Ok(Parts { html, text: clean::text(text), images, warnings: Vec::new() })
}

/// What all items share.
struct Common<'a> {
    mailbox: &'a str,
    from: &'a str,
    from_name: Option<&'a str>,
    reply_to: &'a [String],
    headers: &'a [(String, String)],
    campaign: Option<&'a str>,
    files: &'a [File],
}

/// One item checked and built, ready to be stored.
struct Ready {
    key: Option<String>,
    eml: Vec<u8>,
    attrs: Map<String, Value>,
    texts: Vec<(&'static str, String)>,
}

/// The key of an item: required with a campaign, printable ASCII without quotes.
fn item_key(item: &Value, campaign: Option<&str>) -> Result<Option<String>, String> {
    let hint = "give key as the stable id of the recipient row, for example \"row-17\"";
    match item.get("key") {
        None | Some(Value::Null) if campaign.is_some() => Err(bad("key", "every item of a campaign needs a key", hint)),
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(k)) if literal_ok(k) => Ok(Some(k.clone())),
        Some(_) => Err(bad("key", "key must be printable ASCII without quotes or backslashes, at most 200 characters", hint)),
    }
}

/// Checks and builds one item.
fn build_item(host: &dyn Host, c: &Common<'_>, n: usize, item: &Value) -> Result<Ready, String> {
    if !item.is_object() {
        return Err(bad("items", "every item must be an object", "give {to, subject, parts}"));
    }
    let key = item_key(item, c.campaign)?;
    let (to, cc, bcc) = (addresses(item, "to")?, addresses(item, "cc")?, addresses(item, "bcc")?);
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error("mail.no_recipient", "an item needs at least one recipient", json!({ "param": "to", "hint": "give to, cc or bcc" })));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error("mail.bad_params", "too many recipients", json!({ "param": "to", "limit": MAX_RECIPIENTS, "hint": "send one item per recipient" })));
    }
    let subject = item.get("subject").and_then(Value::as_str).map(clean::line).ok_or_else(|| bad("subject", "every item needs a subject", "give subject as a string"))?;
    let parts = item_parts(item.get("parts").ok_or_else(|| bad("parts", "every item needs parts", "give parts as {\"text\": …, \"html\"?: …}"))?)?;
    let now = host.now();
    // Bcc stays out of the seed (see `compose`); the number of the item keeps items of one call apart
    let seed = format!("rendered|{}|{}|{n}|{}|{}|{subject}", c.mailbox, c.campaign.unwrap_or_default(), key.as_deref().unwrap_or_default(), to.iter().chain(&cc).cloned().collect::<Vec<_>>().join(","));
    let mid = message_id(&seed, now, c.from);
    let out = Outgoing {
        from: c.from,
        from_name: c.from_name,
        reply_to: c.reply_to,
        to: &to,
        cc: &cc,
        bcc: &bcc,
        write_bcc: false,
        subject: &subject,
        date: now,
        message_id: &mid,
        in_reply_to: None,
        references: &[],
        body: "",
        files: c.files,
        extra: c.headers,
        frame: None,
    };
    let eml = assemble(&out, &Rendered { parts, files: c.files })?;
    if eml.len() > MAX_ORIGINAL {
        return Err(error("mail.too_large", "the message would be larger than module code can write", json!({ "limit": MAX_ORIGINAL, "size": eml.len(), "hint": "send large files as links" })));
    }
    // read as an import would, so a later import of the sent copy finds the same key
    let parsed = parse::parse(&eml, Some(now))?;
    let mut extra = Map::new();
    extra.insert("folder".into(), json!("Sent"));
    extra.insert("sendStatus".into(), json!("queued"));
    extra.insert("queuedAt".into(), json!(stamp(now)));
    if !bcc.is_empty() {
        extra.insert("bcc".into(), json!(bcc));
    }
    extra.insert("recipients".into(), json!(envelope(&to, &cc, &bcc)));
    extra.insert("sendAttempts".into(), json!(0));
    extra.insert("prerendered".into(), json!(true));
    if let Some(c) = c.campaign {
        extra.insert("campaign".into(), json!(c));
    }
    if let Some(k) = &key {
        extra.insert("campaignKey".into(), json!(k));
    }
    let mut attrs = mail_attributes(&parsed.mail, &extra);
    attrs.remove("sentAt");
    let mut texts = Vec::new();
    for (t, v) in [(TEXT_TXT, parsed.mail.txt), (TEXT_HTML, parsed.mail.html), (TEXT_MD, parsed.mail.md), (TEXT_MDPLAIN, parsed.mail.mdplain)] {
        if let Some(text) = v {
            texts.push((t, text));
        }
    }
    Ok(Ready { key, eml, attrs, texts })
}

/// The mail of the same campaign (or of none) with this key in the room, read as the carrier.
fn existing(host: &dyn Host, room: &str, campaign: Option<&str>, key: &str) -> Result<Option<String>, String> {
    let w = match campaign {
        Some(c) => format!("campaignKey = '{key}' and campaign = '{c}'"),
        None => format!("campaignKey = '{key}' and campaign.empty()"),
    };
    let found = host.query_as_system(MAIL, &json!({ "where": w, "limit": 500 }))?;
    let items = found.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(items.iter().find(|i| i.get("room").and_then(Value::as_str) == Some(room)).and_then(|i| i.get("id")).and_then(Value::as_str).map(String::from))
}

/// `sendRendered {mailbox, replyTo?, fromName?, headers?, campaign?, attachments?, items}`: queues one
/// mail per item (at most 50) from the mailbox. The caller must read the mailbox and may create
/// mails in its room (asked explicitly); the mails are then written by the module's carrier. An
/// item is `{key?, to, cc?, bcc?, subject, parts: {text, html?, images?: [{cid, filename,
/// mediaType, data}]}}`; `headers` (`[[name, value]]`, at most 20) and `attachments` (ids of
/// documents the caller reads) go with every item. With `campaign` (the id of a mailing) the
/// mailing must be approved with the caller as its dispatcher (`mail.campaign_not_released`), each
/// item needs a `key`, and each mail records both. Returns `{results}`, one per item in order:
/// `{id}` of the queued mail, `{id, existing: true}` for a key already queued, or `{error}`.
pub fn send_rendered(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mb = str_param(params, "mailbox").ok_or_else(|| bad("mailbox", "mailbox is required", "give the id of the mailbox to send from"))?;
    let items = params.get("items").and_then(Value::as_array).ok_or_else(|| bad("items", "items must be a list", "give [{to, subject, parts}]"))?;
    if items.is_empty() {
        return Err(bad("items", "items is empty", "give at least one item"));
    }
    if items.len() > MAX_ITEMS {
        return Err(error("mail.too_many_items", "more items than one call takes", json!({ "limit": MAX_ITEMS, "count": items.len(), "hint": "send the items in calls of at most 50" })));
    }
    let (mb_attrs, room) = mailbox(host, &mb)?;
    if !host.may(&room, "create@mail:Mail")? {
        return Err(error("mail.not_sender", "you may not queue mails in this mailbox", json!({ "mailbox": mb, "hint": "ask for the right to create mails in the room of the mailbox (profile clerk)" })));
    }
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let campaign = match params.get("campaign") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if literal_ok(c.trim()) => Some(c.trim().to_string()),
        Some(_) => return Err(bad("campaign", "campaign must be the id of a mailing", "leave it out to send without a campaign")),
    };
    if let Some(c) = &campaign {
        check_campaign(host, c)?;
    }
    let reply_to = addresses(params, "replyTo")?;
    let from_name = params.get("fromName").and_then(Value::as_str).map(clean::line).filter(|s| !s.trim().is_empty());
    let mut headers = Vec::new();
    if let Some(h) = params.get("headers").filter(|v| !v.is_null()) {
        let hint = "give headers as [[\"List-Unsubscribe\", \"<https://example.org/u>\"]]";
        let list = h.as_array().ok_or_else(|| bad("headers", "headers must be a list of [name, value]", hint))?;
        if list.len() > MAX_HEADERS {
            return Err(error("mail.bad_params", "more headers than one call takes", json!({ "param": "headers", "limit": MAX_HEADERS, "hint": hint })));
        }
        for pair in list {
            let (Some(n), Some(v), 2) = (pair.get(0).and_then(Value::as_str), pair.get(1).and_then(Value::as_str), pair.as_array().map_or(0, Vec::len)) else {
                return Err(bad("headers", "every header is [name, value]", hint));
            };
            if n.eq_ignore_ascii_case(DEPOSIT_HEADER) {
                return Err(error("mail.bad_params", &format!("header {n}: written by the module itself"), json!({ "param": "headers", "header": n, "hint": hint })));
            }
            let v = clean::line(v);
            check_header(n, &v)?;
            headers.push((n.to_string(), v));
        }
    }
    let list = match params.get("attachments") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => v.as_array().cloned().ok_or_else(|| bad("attachments", "attachments must be a list of document ids", "for example [\"<id>\"]"))?,
    };
    if list.len() > MAX_ATTACHMENTS {
        return Err(error("mail.too_many_parts", "more attachments than one message takes", json!({ "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" })));
    }
    let mut files = Vec::new();
    let mut size = 0;
    for (i, d) in list.iter().enumerate() {
        let d = d.as_str().filter(|s| !s.is_empty()).ok_or_else(|| bad("attachments", "attachments must be a list of document ids", "for example [\"<id>\"]"))?;
        if !host.may(d, "read")? {
            return Err(error("mail.not_readable", "an attachment cannot be read", json!({ "document": d, "hint": "attach only objects you may read" })));
        }
        let view = host.get(d)?;
        let c = view.get("content").filter(|c| c.is_object()).ok_or_else(|| error("mail.no_content", "an attachment has no content", json!({ "document": d, "hint": "attach objects with a file" })))?;
        let name = c.get("filename").and_then(Value::as_str).and_then(clean::filename).unwrap_or_else(|| format!("attachment-{}", i + 1));
        let media_type = c.get("mediaType").and_then(Value::as_str).unwrap_or("application/octet-stream").to_string();
        let data = host.content(d).map_err(too_large)?;
        size += data.len() / 3 * 4 + 200;
        if size > MAX_ORIGINAL {
            return Err(error("mail.too_large", "the message would be larger than module code can write", json!({ "limit": MAX_ORIGINAL, "hint": "send large files as links" })));
        }
        files.push(File { name, media_type: Some(media_type), data });
    }
    let names = clean::unique(&files.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
    for (f, n) in files.iter_mut().zip(names) {
        f.name = n;
    }
    let common = Common { mailbox: &mb, from: &from, from_name: from_name.as_deref(), reply_to: &reply_to, headers: &headers, campaign: campaign.as_deref(), files: &files };

    // 1. check and build every item; a key may stand only once in a call
    let mut built: Vec<Result<Ready, String>> = Vec::with_capacity(items.len());
    for (n, item) in items.iter().enumerate() {
        let mut r = build_item(host, &common, n, item);
        if let Ok(ready) = &r
            && let Some(k) = &ready.key
            && built.iter().any(|b| b.as_ref().is_ok_and(|o| o.key.as_ref() == Some(k)))
        {
            r = Err(error("mail.bad_params", "a key stands twice in the call", json!({ "param": "key", "key": k, "hint": "give every recipient row once" })));
        }
        built.push(r);
    }
    // 2. keys queued before: their mails, not new ones
    let mut results: Vec<Option<Value>> = vec![None; built.len()];
    for (i, b) in built.iter().enumerate() {
        match b {
            Err(e) => results[i] = Some(json!({ "error": serde_json::from_str::<Value>(e).unwrap_or_else(|_| Value::String(e.clone())) })),
            Ok(Ready { key: Some(k), .. }) => {
                if let Some(id) = existing(host, &room, campaign.as_deref(), k)? {
                    results[i] = Some(json!({ "id": id, "existing": true }));
                }
            }
            Ok(_) => {}
        }
    }
    // 3. one order of the carrier for all new mails; a refusal of the kernel fails the call. The
    // first of them take the free places of the send window, the others wait queued
    let new = built.iter().enumerate().filter(|(i, b)| b.is_ok() && results[*i].is_none()).count();
    let mut free = if new > 0 { crate::window::places(host, &mb, crate::window::size(&mb_attrs), new)? } else { 0 };
    let mut ops = Vec::new();
    let mut refs = Vec::new();
    for (i, b) in built.iter().enumerate() {
        let Ok(ready) = b else { continue };
        if results[i].is_some() {
            continue;
        }
        let r = format!("m{i}");
        let mut attrs = ready.attrs.clone();
        attrs.insert("queueMailbox".into(), json!(mb));
        attrs.insert("inWindow".into(), json!(free > 0));
        free = free.saturating_sub(1);
        ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { MAIL: attrs } }));
        ops.push(json!({ "op": "link", "reference": LINK_MAILBOX, "from": r, "to": mb }));
        let mut content = json!({ "op": "content", "id": r, "mediaType": "message/rfc822", "filename": "mail.eml" });
        if host.uploads() {
            content["upload"] = json!(host.put_upload_as_system(&ready.eml, "message/rfc822", "mail.eml")?);
        } else {
            content["base64"] = json!(B64.encode(&ready.eml));
        }
        ops.push(content);
        for (t, text) in &ready.texts {
            ops.push(json!({ "op": "text", "id": r, "textType": t, "content": text }));
        }
        refs.push((i, r));
    }
    if !refs.is_empty() {
        let created = host.order_as_system(&Value::Array(ops))?;
        for (i, r) in refs {
            let id = created.get(&r).and_then(Value::as_str).ok_or_else(|| error("mail.order_result", "the kernel did not report a created object", json!({ "ref": r, "hint": "report this to the operator of the instance" })))?;
            results[i] = Some(json!({ "id": id }));
        }
    }
    Ok(json!({ "results": results.into_iter().map(|r| r.unwrap_or(Value::Null)).collect::<Vec<_>>() }))
}
