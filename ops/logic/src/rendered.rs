//! `sendRendered`: mails rendered elsewhere (the mails of a mailing), queued for the sending drone
//! one per item. The parts come finished (HTML, text, inline images); the module adds the headers
//! of its mailbox, builds each message with the shared builder and stores it as a queued mail, like
//! `send` does with a draft. `sendJob` hands the stored message to the drone unchanged.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use i3cm_text::compose::{InlineImage, Parts};

use crate::import::{MAX_ORIGINAL, mail_attributes, part};
use crate::send::{File, MAX_ATTACHMENTS, MAX_RECIPIENTS, Outgoing, Rendered, addresses, assemble, bad, envelope, mailbox, message_id, no_sender, sender_of, stamp, str_param, too_large};
use crate::{Host, LINK_MAILBOX, MAIL, TEXT_HTML, TEXT_MD, TEXT_MDPLAIN, TEXT_TXT, clean, error, parse};

/// Most items of one call.
pub const MAX_ITEMS: usize = 50;
/// The type of a mailing; mail reads it as its carrier and needs no module of it.
pub const MAILING: &str = "massmail:Mailing";

fn not_released(campaign: &str) -> String {
    error("mail.campaign_not_released", "the campaign is not released for you to send", json!({ "campaign": campaign, "hint": "send only an approved mailing whose dispatcher you are" }))
}

/// The account a mailing names as `dispatcher`, as attribute or as reference.
fn dispatcher(view: &Value) -> Option<String> {
    let attr = part(view, MAILING).and_then(|a| a.get("dispatcher")).and_then(|d| d.as_str().map(String::from).or_else(|| d.get("id").and_then(Value::as_str).map(String::from)));
    attr.or_else(|| view.get("references").and_then(|r| r.get("dispatcher")).and_then(Value::as_array).and_then(|l| l.first()).and_then(Value::as_str).map(String::from))
}

/// A campaign may be sent by the caller: the mailing, read as the carrier (else, on a kernel where
/// the carrier cannot read it, in the caller's identity), is `approved` and names the caller as
/// its `dispatcher`. Anything else, also a missing mailing module, is `mail.campaign_not_released`.
fn check_campaign(host: &dyn Host, campaign: &str) -> Result<(), String> {
    let view = host.get_as_system(campaign).or_else(|_| host.get(campaign)).map_err(|_| not_released(campaign))?;
    let a = part(&view, MAILING).ok_or_else(|| not_released(campaign))?;
    let me = host.me()?;
    let approved = a.get("status").and_then(Value::as_str) == Some("approved");
    if !approved || dispatcher(&view).as_deref() != Some(me.as_str()) {
        return Err(not_released(campaign));
    }
    Ok(())
}

/// The finished parts of one item: `text` (required), `html`, `images` (`{cid, filename,
/// mediaType, data}` with `data` base64).
fn item_parts(p: &Value) -> Result<Parts, String> {
    let hint = "give parts as {\"text\": …, \"html\"?: …, \"images\"?: [{cid, filename, mediaType, data}]}";
    let text = p.get("text").and_then(Value::as_str).ok_or_else(|| bad("parts", "parts.text is required", hint))?;
    let html = match p.get("html") {
        None | Some(Value::Null) => None,
        Some(Value::String(h)) => Some(h.clone()),
        Some(_) => return Err(bad("parts", "parts.html must be a string", hint)),
    };
    let mut images = Vec::new();
    if let Some(list) = p.get("images").filter(|v| !v.is_null()) {
        let list = list.as_array().ok_or_else(|| bad("parts", "parts.images must be a list", hint))?;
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
    room: &'a str,
    from: &'a str,
    from_name: Option<&'a str>,
    reply_to: &'a [String],
    headers: &'a [(String, String)],
    campaign: Option<&'a str>,
    files: &'a [File],
}

/// One item: built, stored as a queued mail in the mailbox's room. Returns the id of the mail.
fn send_item(host: &dyn Host, c: &Common<'_>, n: usize, item: &Value) -> Result<String, String> {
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
    let seed = format!("rendered|{}|{}|{n}|{}|{subject}", c.mailbox, c.campaign.unwrap_or_default(), to.iter().chain(&cc).cloned().collect::<Vec<_>>().join(","));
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
    if let Some(c) = c.campaign {
        extra.insert("campaign".into(), json!(c));
    }
    let mut attrs = mail_attributes(&parsed.mail, &extra);
    attrs.remove("sentAt");
    let mut ops = vec![
        json!({ "op": "create", "ref": "m", "room": c.room, "types": { MAIL: attrs } }),
        json!({ "op": "link", "reference": LINK_MAILBOX, "from": "m", "to": c.mailbox }),
    ];
    let mut content = json!({ "op": "content", "id": "m", "mediaType": "message/rfc822", "filename": "mail.eml" });
    if host.uploads() {
        content["upload"] = json!(host.put_upload(&eml, "message/rfc822", "mail.eml")?);
    } else {
        content["base64"] = json!(B64.encode(&eml));
    }
    ops.push(content);
    for (t, v) in [(TEXT_TXT, &parsed.mail.txt), (TEXT_HTML, &parsed.mail.html), (TEXT_MD, &parsed.mail.md), (TEXT_MDPLAIN, &parsed.mail.mdplain)] {
        if let Some(text) = v {
            ops.push(json!({ "op": "text", "id": "m", "textType": t, "content": text }));
        }
    }
    let created = host.order(&Value::Array(ops))?;
    created.get("m").and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report a created object", json!({ "ref": "m", "hint": "report this to the operator of the instance" })))
}

/// `sendRendered {mailbox, replyTo?, fromName?, headers?, campaign?, attachments?, items}`: queues one
/// mail per item (at most 50) from the mailbox, in the caller's identity (it creates the mails in
/// the mailbox's room, as `send` needs the rights of `clerk`). An item is `{to, cc?, bcc?, subject,
/// parts: {text, html?, images?: [{cid, filename, mediaType, data}]}}`; `headers` (`[[name, value]]`)
/// and `attachments` (ids of documents the caller reads) go with every item. With `campaign` (the id
/// of a mailing) the mailing must be approved with the caller as its dispatcher
/// (`mail.campaign_not_released`), and each mail records it in `campaign`. Returns `{results}`, one
/// per item in order: `{id}` of the queued mail, or `{error}`; a bad item does not stop the others.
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
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let campaign = match params.get("campaign") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if !c.trim().is_empty() => Some(c.trim().to_string()),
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
        for pair in h.as_array().ok_or_else(|| bad("headers", "headers must be a list of [name, value]", hint))? {
            let (Some(n), Some(v), 2) = (pair.get(0).and_then(Value::as_str), pair.get(1).and_then(Value::as_str), pair.as_array().map_or(0, Vec::len)) else {
                return Err(bad("headers", "every header is [name, value]", hint));
            };
            headers.push((n.to_string(), v.to_string()));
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
    let common = Common { mailbox: &mb, room: &room, from: &from, from_name: from_name.as_deref(), reply_to: &reply_to, headers: &headers, campaign: campaign.as_deref(), files: &files };
    let results: Vec<Value> = items
        .iter()
        .enumerate()
        .map(|(n, item)| match send_item(host, &common, n, item) {
            Ok(id) => json!({ "id": id }),
            Err(e) => json!({ "error": serde_json::from_str::<Value>(&e).unwrap_or(Value::String(e)) }),
        })
        .collect();
    Ok(json!({ "results": results }))
}
