//! `sendRendered` (deprecated: use `compose` with `original`): mails rendered elsewhere (the mails
//! of a mailing), queued for the sending drone one per item. The parts come finished (HTML, text,
//! inline images); the module adds the headers of its mailbox, builds each message with the shared
//! builder and stores it as a queued mail marked stored finished (`prerendered`: "has an
//! original, do not build"), which `sendJob` hands to the drone unchanged and `send`
//! queues again unchanged after a failure.
//!
//! One call is one transaction: every item is checked and built first (an item that fails gives
//! its error and is left out), then all mails are created in one order of the module's carrier;
//! a refusal of the kernel fails the whole call. An item with a `key` that a mail of the same
//! campaign from the same mailbox already has is not created again: its id comes back with
//! `existing` and its `sendStatus`, whatever that is (also `failed`: `send` on that id sends it
//! again; changed data needs a new key). Calls into one mailbox are serialised through the
//! mailbox's version (`queueSeq`): of two calls at the same moment the later one fails with
//! `version.changed` and, called again, finds the keys of the first.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use serde_json::{Map, Value, json};

/// Base64 of images as sent: padded or not.
const B64_ANY_PAD: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

use i3cm_text::compose::{InlineImage, Parts};

use crate::deposit::DEPOSIT_HEADER;
use crate::import::{MAX_ORIGINAL, mail_attributes, part};
use crate::send::{
    File, MAX_ATTACHMENTS, MAX_RECIPIENTS, Outgoing, Rendered, addresses, assemble, bad,
    check_header, envelope, mailbox, message_id, no_sender, sender_of, stamp, str_param, too_large,
};
use crate::{Host, LINK_MAILBOX, MAIL, MAILBOX, TEXT_HTML, TEXT_MD, TEXT_TXT, clean, error, parse};

/// A value that can stand in a filter literal: printable ASCII without quotes and backslashes, at
/// most 200 characters.
pub(crate) fn literal_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 200
        && v.chars()
            .all(|c| c.is_ascii_graphic() && c != '\'' && c != '\\')
}

/// Most bytes of one item, and of all items of one call together (see `item_size`).
pub const MAX_CALL_BYTES: usize = 2_097_152;

/// The length of `n` bytes as base64.
fn b64_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

/// The bytes an image's `data` stands for: base64 as sent, without whitespace, padded or not (the
/// exact decoding comes later).
fn decoded_len(data: &str) -> usize {
    let chars: Vec<u8> = data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let pad = chars.iter().rev().take_while(|b| **b == b'=').count();
    ((chars.len() - pad) * 3) / 4
}

#[cfg(test)]
pub(crate) fn item_size_for_test(item: &Value) -> usize {
    item_size(item, &[])
}

/// The size of an item: the base64 lengths of its `html` and `text` (UTF-8 bytes), of each image
/// (decoded bytes) and of each attachment of the call (bytes); headers do not count.
fn item_size(item: &Value, attachments: &[usize]) -> usize {
    let p = item.get("parts");
    let s = |v: Option<&Value>| v.and_then(Value::as_str).map_or(0, |t| b64_len(t.len()));
    let images: usize = p
        .and_then(|p| p.get("images"))
        .and_then(Value::as_array)
        .map_or(0, |l| {
            l.iter()
                .map(|i| {
                    i.get("data")
                        .and_then(Value::as_str)
                        .map_or(0, |d| b64_len(decoded_len(d)))
                })
                .sum()
        });
    s(p.and_then(|p| p.get("html")))
        + s(p.and_then(|p| p.get("text")))
        + images
        + attachments.iter().map(|n| b64_len(*n)).sum::<usize>()
}

/// Most items of one call.
pub const MAX_ITEMS: usize = 50;
/// Most further headers of one item (so one message has at most 25).
pub const MAX_ITEM_HEADERS: usize = 5;
/// Most further headers of one call.
pub const MAX_HEADERS: usize = 20;
/// Most inline images of one item.
pub const MAX_IMAGES: usize = 100;
/// The type of a mailing; mail reads it in the caller's identity and needs no module of it.
pub const MAILING: &str = "massmail:Mailing";

fn not_released(campaign: &str) -> String {
    error(
        "mail.campaign_not_released",
        "the campaign is not released for you to send",
        json!({ "campaign": campaign, "hint": "send only an approved mailing whose dispatcher you are, from its own mailbox" }),
    )
}

/// Whether a mailing's `status` lets its mails be sent: `approved`, or no `status` at all (mailing
/// modules from 0.4 keep none and check the approval themselves when they attach the order).
pub(crate) fn status_approves(mailing: &serde_json::Map<String, Value>) -> bool {
    match mailing.get("status") {
        None | Some(Value::Null) => true,
        Some(s) => s.as_str() == Some("approved"),
    }
}

/// A campaign may be sent by the caller from `mailbox`: the mailing, read in the caller's identity,
/// has `status` `approved` (or no `status`, and then the caller may send from the mailbox or is the
/// mailing module's carrier: `create@mail:SendRight` or `create@mail:CampaignWrite` at its room),
/// names the caller's account in the string attribute `dispatcher` and points to `mailbox` through
/// its reference `mailbox`. Anything else, also a mailing the caller
/// cannot read, one of another mailbox or a missing mailing module, is
/// `mail.campaign_not_released`.
pub(crate) fn check_campaign(host: &dyn Host, campaign: &str, mailbox: &str) -> Result<(), String> {
    check_mailing(host, campaign, mailbox, true)
}

/// `check_campaign` without the approval (`approved: false`): the mailing names the caller as its
/// dispatcher and points to `mailbox`. `compose` with `original` stores the mails of a mailing
/// while it is prepared; the mailing module checks the approval when it places them for sending.
pub(crate) fn check_mailing(
    host: &dyn Host,
    campaign: &str,
    mailbox: &str,
    approved: bool,
) -> Result<(), String> {
    let view = host.get(campaign).map_err(|_| not_released(campaign))?;
    let a = part(&view, MAILING).ok_or_else(|| not_released(campaign))?;
    let me = host.me()?;
    // only a mailing that keeps a `status` (mailing modules up to 0.3) is asked for its approval;
    // without one the mailing module checks the approval itself when it attaches the order
    let approved = !approved || status_approves(a);
    let dispatcher = a.get("dispatcher").and_then(Value::as_str);
    if !approved || dispatcher != Some(me.as_str()) {
        return Err(not_released(campaign));
    }
    // a mailing without a `status` carries no approval of its own: its dispatcher must also be
    // one who sends from the mailbox (`create@mail:SendRight` at its room) or the mailing
    // module's carrier (`create@mail:CampaignWrite` there)
    if a.get("status").is_none_or(Value::is_null)
        && !crate::work::may_create_at_mailbox(host, mailbox, crate::send::SEND_RIGHT)?
        && !crate::work::may_create_at_mailbox(host, mailbox, crate::guard::CAMPAIGN_WRITE)?
    {
        return Err(not_released(campaign));
    }
    // the approval holds for the mailing's own mailbox only, and a mailing points to exactly one
    // (not to two in the middle of an order, whatever the mailing module's hooks allow)
    if crate::freeze::refs(&view, "mailbox") != [mailbox] {
        return Err(not_released(campaign));
    }
    Ok(())
}

/// Whether `m` is a media type `type/subtype`: both tokens of the characters RFC 6838 allows.
fn media_type_ok(m: &str) -> bool {
    let token = |t: &str| {
        !t.is_empty()
            && t.len() <= 127
            && t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };
    m.split_once('/').is_some_and(|(t, s)| token(t) && token(s))
}

/// The finished parts of one item: `text` (required), `html`, `images` (`{cid, filename,
/// mediaType, data}` with `data` base64, at most 100, only with `html`).
fn item_parts(p: &Value) -> Result<Parts, String> {
    let hint = "give parts as {\"text\": …, \"html\"?: …, \"images\"?: [{cid, filename, mediaType, data}]}";
    let p = p
        .as_object()
        .ok_or_else(|| bad("parts", "parts must be an object", hint))?;
    let text = p
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("parts", "parts.text is required", hint))?;
    let html = match p.get("html") {
        None | Some(Value::Null) => None,
        Some(Value::String(h)) => Some(h.clone()),
        Some(_) => return Err(bad("parts", "parts.html must be a string", hint)),
    };
    let mut images = Vec::new();
    if let Some(list) = p.get("images").filter(|v| !v.is_null()) {
        let list = list
            .as_array()
            .ok_or_else(|| bad("parts", "parts.images must be a list", hint))?;
        if list.len() > MAX_IMAGES {
            return Err(error(
                "mail.too_many_parts",
                "more images than one mail takes",
                json!({ "limit": MAX_IMAGES, "hint": "link further images" }),
            ));
        }
        for i in list {
            let s = |k: &str| i.get(k).and_then(Value::as_str).map(String::from);
            let (Some(cid), Some(filename), Some(media_type), Some(data)) =
                (s("cid"), s("filename"), s("mediaType"), s("data"))
            else {
                return Err(bad(
                    "parts",
                    "every image needs cid, filename, mediaType and data",
                    hint,
                ));
            };
            if crate::letterhead::is_svg(&filename, Some(&media_type)) {
                return Err(bad(
                    "parts",
                    &format!(
                        "image {}: {}",
                        clean::line(&filename),
                        crate::letterhead::SVG_UNSUPPORTED
                    ),
                    "convert SVG images to PNG before sending",
                ));
            }
            if cid.is_empty()
                || cid
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>' | '"'))
            {
                return Err(bad(
                    "parts",
                    "the cid of an image must be one word without <, > or quotes",
                    hint,
                ));
            }
            if !media_type_ok(&media_type) || !media_type.to_ascii_lowercase().starts_with("image/")
            {
                return Err(bad(
                    "parts",
                    "the mediaType of an image must be image/subtype, such as image/png",
                    hint,
                ));
            }
            // as for the size: whitespace inside the base64 (line breaks) is not part of it
            let compact: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            let bytes = B64_ANY_PAD
                .decode(&compact)
                .map_err(|_| bad("parts", "the data of an image is not base64", hint))?;
            images.push(InlineImage {
                cid,
                filename: clean::line(&filename),
                bytes,
                media_type,
            });
        }
    }
    if html.is_none() && !images.is_empty() {
        return Err(bad(
            "parts",
            "images need an HTML part that shows them",
            hint,
        ));
    }
    Ok(Parts {
        html,
        text: clean::text(text),
        images,
        warnings: Vec::new(),
    })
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

/// An item ready to be created: its number, attributes, content (upload handle or base64) and texts.
type Pending = (
    usize,
    Map<String, Value>,
    Value,
    Vec<(&'static str, String)>,
);

/// Headers `[[name, value]]` of the call or of an item: at most `max`, names the builder does not
/// write itself, not `X-I3cm-Deposit-Id`, values of one line; else `mail.bad_params` naming them.
fn header_list(
    h: Option<&Value>,
    max: usize,
    param: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut headers = Vec::new();
    let Some(h) = h.filter(|v| !v.is_null()) else {
        return Ok(headers);
    };
    let hint = "give headers as [[\"List-Unsubscribe\", \"<https://example.org/u>\"]]";
    let list = h
        .as_array()
        .ok_or_else(|| bad(param, "headers must be a list of [name, value]", hint))?;
    if list.len() > max {
        return Err(error(
            "mail.bad_params",
            "more headers than allowed",
            json!({ "param": param, "limit": max, "hint": hint }),
        ));
    }
    for pair in list {
        let (Some(n), Some(v), 2) = (
            pair.get(0).and_then(Value::as_str),
            pair.get(1).and_then(Value::as_str),
            pair.as_array().map_or(0, Vec::len),
        ) else {
            return Err(bad(param, "every header is [name, value]", hint));
        };
        if n.eq_ignore_ascii_case(DEPOSIT_HEADER) {
            return Err(error(
                "mail.bad_params",
                &format!("header {n}: written by the module itself"),
                json!({ "param": param, "header": n, "hint": hint }),
            ));
        }
        // a line break or other control character is refused, never folded into the value
        if v.chars().any(|c| c.is_control() && c != '\t') {
            return Err(error(
                "mail.bad_params",
                &format!("header {n}: the value has a line break or control character"),
                json!({ "param": param, "header": n, "hint": "give the value on one line" }),
            ));
        }
        let v = clean::line(v);
        check_header(n, &v).map_err(|e| {
            // name the list the header stood in
            let mut o: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
            if let Some(p) = o.get_mut("params").and_then(Value::as_object_mut) {
                p.insert("param".into(), json!(param));
            }
            if o.is_null() { e } else { o.to_string() }
        })?;
        headers.push((n.to_string(), v));
    }
    Ok(headers)
}

/// The key of an item: required with a campaign, printable ASCII without quotes.
pub(crate) fn item_key(item: &Value, campaign: Option<&str>) -> Result<Option<String>, String> {
    let hint = "give key as the stable id of the recipient row, for example \"row-17\"";
    match item.get("key") {
        None | Some(Value::Null) if campaign.is_some() => {
            Err(bad("key", "every item of a campaign needs a key", hint))
        }
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(k)) if literal_ok(k) => Ok(Some(k.clone())),
        Some(_) => Err(bad(
            "key",
            "key must be printable ASCII without quotes or backslashes, at most 200 characters",
            hint,
        )),
    }
}

/// Checks and builds one item.
fn build_item(host: &dyn Host, c: &Common<'_>, n: usize, item: &Value) -> Result<Ready, String> {
    if !item.is_object() {
        return Err(bad(
            "items",
            "every item must be an object",
            "give {to, subject, parts}",
        ));
    }
    let key = item_key(item, c.campaign)?;
    let (to, cc, bcc) = (
        addresses(item, "to")?,
        addresses(item, "cc")?,
        addresses(item, "bcc")?,
    );
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error(
            "mail.no_recipient",
            "an item needs at least one recipient",
            json!({ "param": "to", "hint": "give to, cc or bcc" }),
        ));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error(
            "mail.bad_params",
            "too many recipients",
            json!({ "param": "to", "limit": MAX_RECIPIENTS, "hint": "send one item per recipient" }),
        ));
    }
    let subject = item
        .get("subject")
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            bad(
                "subject",
                "every item needs a subject",
                "give subject as a non-empty string",
            )
        })?;
    let parts = item_parts(item.get("parts").ok_or_else(|| {
        bad(
            "parts",
            "every item needs parts",
            "give parts as {\"text\": …, \"html\"?: …}",
        )
    })?)?;
    let now = host.now();
    // Bcc stays out of the seed (see `compose`); the number of the item keeps items of one call apart
    let seed = format!(
        "rendered|{}|{}|{n}|{}|{}|{subject}",
        c.mailbox,
        c.campaign.unwrap_or_default(),
        key.as_deref().unwrap_or_default(),
        to.iter().chain(&cc).cloned().collect::<Vec<_>>().join(",")
    );
    let mid = message_id(&seed, now, c.from);
    // the item's own headers after those of the call; one of the same name replaces the call's
    let own = header_list(item.get("headers"), MAX_ITEM_HEADERS, "items[].headers")?;
    let mut extra_headers: Vec<(String, String)> = c
        .headers
        .iter()
        .filter(|(n, _)| !own.iter().any(|(o, _)| o.eq_ignore_ascii_case(n)))
        .cloned()
        .collect();
    extra_headers.extend(own);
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
        extra: &extra_headers,
        frame: None,
    };
    let eml = assemble(
        &out,
        &Rendered {
            parts,
            files: c.files,
        },
    )?;
    if eml.len() > MAX_ORIGINAL {
        return Err(error(
            "mail.too_large",
            "the message would be larger than module code can write",
            json!({ "limit": MAX_ORIGINAL, "size": eml.len(), "hint": "send large files as links" }),
        ));
    }
    // read as an import would, so a later import of the sent copy finds the same key
    let parsed = parse::parse(&eml, Some(now))?;
    let mut extra = Map::new();
    extra.insert("folder".into(), json!("Sent"));
    // a mail made here starts as a draft; its order says that it waits for the drone
    extra.insert("sendStatus".into(), json!("draft"));
    if !bcc.is_empty() {
        extra.insert("bcc".into(), json!(bcc));
    }
    extra.insert("recipients".into(), json!(envelope(&to, &cc, &bcc)));
    // stored finished: the module never builds it
    extra.insert("prerendered".into(), json!(true));
    // a mail of a mailing gets no archive PDF and no copy in the sent folder
    extra.insert("archive".into(), json!(false));
    extra.insert("sentCopy".into(), json!(false));
    // written here
    extra.extend(crate::direction::written_here());
    if let Some(c) = c.campaign {
        extra.insert("campaign".into(), json!(c));
    }
    if let Some(k) = &key {
        extra.insert("campaignKey".into(), json!(k));
    }
    let mut attrs = mail_attributes(&parsed.mail, &extra);
    attrs.remove("sentAt");
    let mut texts = Vec::new();
    for (t, v) in [
        (TEXT_TXT, parsed.mail.txt),
        (TEXT_HTML, parsed.mail.html),
        (TEXT_MD, parsed.mail.md),
    ] {
        if let Some(text) = v {
            texts.push((t, text));
        }
    }
    Ok(Ready {
        key,
        eml,
        attrs,
        texts,
    })
}

/// The slot of an item: campaign and key, looked for among the mails of a room.
pub(crate) fn slot(campaign: Option<&str>, key: &str) -> String {
    format!("{}|{key}", campaign.unwrap_or_default())
}

/// The mail with this slot queued from the mailbox before, read as the carrier: `(id, messageId,
/// sendStatus, contentHash)`.
/// `campaignSlot` is looked up per mailbox and room; a mailbox has a room of its own (checked when
/// it is written), so both are the same set of mails.
pub(crate) fn existing(
    host: &dyn Host,
    mailbox: &str,
    room: &str,
    slot: &str,
) -> Result<Option<(String, Value, Value, Value)>, String> {
    if !literal_ok(mailbox) {
        return Ok(None);
    }
    let w = format!("campaignSlot = '{slot}' and queueMailbox = '{mailbox}'");
    let found = host.query_as_system(MAIL, &json!({ "where": w, "limit": 10 }))?;
    let items = found
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(items
        .iter()
        .find(|i| crate::work::rooms_of(i).is_empty() || crate::work::lies_in(i, room))
        .and_then(|i| {
            let id = i.get("id").and_then(Value::as_str)?.to_string();
            let a = part(i, MAIL).or_else(|| i.get("attributes").and_then(Value::as_object));
            let get = |k: &str| a.and_then(|a| a.get(k)).cloned().unwrap_or(Value::Null);
            // `contentHash` belongs to the document part, as the kernel's view shows it
            let hash = Some(get("contentHash"))
                .filter(|h| !h.is_null())
                .or_else(|| part(i, crate::DOCUMENT).and_then(|d| d.get("contentHash").cloned()))
                .unwrap_or(Value::Null);
            Some((id, get("messageId"), get("sendStatus"), hash))
        }))
}

/// What the caller expects of an attachment of `sendRendered`.
struct Expected {
    sha256: Option<String>,
    media_type: Option<String>,
}

/// One entry of `attachments`: a document id, or `{document, sha256?, mediaType?}` with what the
/// caller expects of its content.
fn attachment_entry(entry: &Value) -> Result<(String, Expected), String> {
    let wrong = || {
        bad(
            "attachments",
            "attachments must be a list of document ids or of {document, sha256?, mediaType?}",
            "for example [\"<id>\"] or [{\"document\": \"<id>\", \"sha256\": \"<hex>\"}]",
        )
    };
    let text = |v: Option<&Value>| -> Result<Option<String>, String> {
        match v {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(t)) if !t.trim().is_empty() => Ok(Some(t.trim().to_string())),
            Some(_) => Err(wrong()),
        }
    };
    match entry {
        Value::String(d) if !d.is_empty() => Ok((
            d.clone(),
            Expected {
                sha256: None,
                media_type: None,
            },
        )),
        Value::Object(o) => {
            let d = text(o.get("document"))?.ok_or_else(wrong)?;
            let sha256 = text(o.get("sha256"))?;
            if sha256
                .as_deref()
                .is_some_and(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(bad(
                    "attachments",
                    "sha256 of an attachment must be 64 hexadecimal digits",
                    "give the SHA-256 of the document's content as dms reports it",
                ));
            }
            Ok((
                d,
                Expected {
                    sha256,
                    media_type: text(o.get("mediaType"))?,
                },
            ))
        }
        _ => Err(wrong()),
    }
}

/// `sendRendered {mailbox, replyTo?, fromName?, headers?, campaign?, attachments?, items}`: queues one
/// mail per item (at most 50) from the mailbox. The caller must read the mailbox and may create
/// mails in its room (asked explicitly); the mails are then written by the module's carrier. An
/// item is `{key?, to, cc?, bcc?, subject, parts: {text, html?, images?: [{cid, filename,
/// mediaType, data}]}}`; `headers` (`[[name, value]]`, at most 20) and `attachments` (ids of
/// documents the caller reads, or `{document, sha256?, mediaType?}`: a content that differs from
/// what is given is `mail.attachment_changed`, and the call writes nothing) go with every item.
/// `fromName` with control characters is refused (`mail.bad_params`), not cleaned. With `campaign` (the id of a mailing) the
/// mailing must be approved with the caller as its dispatcher and point to this mailbox
/// (`mail.campaign_not_released`), each
/// item needs a `key`, and each mail records both and points to the `mail:Campaign` of the mailing
/// from this mailbox (`campaignRef`), created with the first mails. A cancelled campaign takes no
/// mails (`mail.campaign_cancelled`); the mails of a paused one wait outside the send window. Without `campaign` the caller must also hold
/// the marker of sending at the room of the mailbox (`create@mail:SendRight`, profile `sender`,
/// else `mail.not_sender`); unlike `send`, only that room counts. Returns `{results}`, one per item in order:
/// `{id}` of the queued mail, `{id, existing: true}` for a key already queued, or `{error}`. A
/// mailbox whose channel is retired queues nothing (`mail.mailbox_retired`); a paused one does.
pub fn send_rendered(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mb = str_param(params, "mailbox").ok_or_else(|| {
        bad(
            "mailbox",
            "mailbox is required",
            "give the id of the mailbox to send from",
        )
    })?;
    let items = params
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            bad(
                "items",
                "items must be a list",
                "give [{to, subject, parts}]",
            )
        })?;
    if items.is_empty() {
        return Err(bad("items", "items is empty", "give at least one item"));
    }
    if items.len() > MAX_ITEMS {
        return Err(error(
            "mail.too_many_items",
            "more items than one call takes",
            json!({ "limit": MAX_ITEMS, "count": items.len(), "hint": "send the items in calls of at most 50" }),
        ));
    }
    let (mb_attrs, room) = mailbox(host, &mb)?;
    // calls into one mailbox are serialised: the order expects the mailbox's version read here and
    // counts `queueSeq` up, so a second call at the same moment fails with `version.changed` and,
    // called again, finds the keys the first one queued
    // fail closed: without the version the calls would not be serialised
    let mv = host.get_as_system(&mb)?;
    let version = mv.get("_version").and_then(Value::as_i64).ok_or_else(|| {
        error(
            "mail.kernel_too_old",
            "the kernel did not report the version of the mailbox",
            json!({ "mailbox": mb, "hint": "run the module on a kernel that reports _version" }),
        )
    })?;
    let seq = part(&mv, MAILBOX)
        .and_then(|a| a.get("queueSeq"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    // asked at the room of the mailbox, where the mails are created (asked beside the mailbox it
    // would mean every room the mailbox lies in, its work room too); a caller who cannot read the
    // room object is still answered as an order creating there would be
    if !host.may(&room, "create@mail:Mail")? {
        return Err(error(
            "mail.not_sender",
            "you may not queue mails in this mailbox",
            json!({ "mailbox": mb, "hint": "ask for the right to create mails in the room of the mailbox (profile importer or drafter)" }),
        ));
    }
    // a retired mailbox sends nothing (a paused one still does)
    crate::channel::refuse_retired(host, &mb)?;
    // the sending drone sends over the mailbox's SMTP server only: without one nothing is queued
    // (no default server anywhere on the way)
    if crate::send::attr_str(&mb_attrs, "smtpServer").is_none() {
        return Err(error(
            "mail.no_smtp",
            "the mailbox has no SMTP server",
            json!({ "mailbox": mb, "hint": "set smtpServer of the mailbox (profile mailboxAdmin), then queue the mail again" }),
        ));
    }
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let campaign = match params.get("campaign") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if literal_ok(c.trim()) => Some(c.trim().to_string()),
        Some(_) => {
            return Err(bad(
                "campaign",
                "campaign must be the id of a mailing",
                "leave it out to send without a campaign",
            ));
        }
    };
    // the campaign of the mailing from this mailbox: none yet (created with the first mails), or
    // one that takes mails (a cancelled one takes none; a paused one takes them, and they wait)
    let mut state = None;
    if let Some(c) = &campaign {
        check_campaign(host, c, &mb)?;
        state = crate::campaign::find_campaign(host, c, &mb)?;
        if state.as_ref().is_some_and(|k| k.cancelled) {
            return Err(crate::campaign::cancelled_error(c, &mb));
        }
    } else if !host.may(&room, crate::send::SEND_RIGHT)? {
        // without a mailing, whose approval names who sends it, the caller needs the marker of
        // sending at the room of the mailbox
        return Err(crate::send::not_sender(&mb));
    }
    let reply_to = addresses(params, "replyTo")?;
    // a machine interface: a name with control characters is refused, not cleaned as in `compose`
    let from_name = match params.get("fromName") {
        None | Some(Value::Null) => None,
        Some(Value::String(n)) if n.chars().any(char::is_control) => {
            return Err(bad(
                "fromName",
                "fromName must not hold control characters",
                "give the display name on one line, without tabs or line breaks",
            ));
        }
        Some(Value::String(n)) => Some(clean::line(n)).filter(|s| !s.trim().is_empty()),
        Some(_) => {
            return Err(bad(
                "fromName",
                "fromName must be a string",
                "give the display name of the sender, or leave it out",
            ));
        }
    };
    let headers = header_list(params.get("headers"), MAX_HEADERS, "headers")?;
    let list = match params.get("attachments") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => v.as_array().cloned().ok_or_else(|| {
            bad(
                "attachments",
                "attachments must be a list of document ids",
                "for example [\"<id>\"]",
            )
        })?,
    };
    if list.len() > MAX_ATTACHMENTS {
        return Err(error(
            "mail.too_many_parts",
            "more attachments than one message takes",
            json!({ "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" }),
        ));
    }
    let mut files = Vec::new();
    let mut size = 0;
    for (i, entry) in list.iter().enumerate() {
        let (d, expected) = attachment_entry(entry)?;
        let d = d.as_str();
        if !host.may(d, "read")? {
            return Err(error(
                "mail.not_readable",
                "an attachment cannot be read",
                json!({ "document": d, "hint": "attach only objects you may read" }),
            ));
        }
        let view = host.get(d)?;
        let c = view
            .get("content")
            .filter(|c| c.is_object())
            .ok_or_else(|| {
                error(
                    "mail.no_content",
                    "an attachment has no content",
                    json!({ "final": true, "document": d, "hint": "attach objects with a file" }),
                )
            })?;
        let name = c
            .get("filename")
            .and_then(Value::as_str)
            .and_then(clean::filename)
            .unwrap_or_else(|| format!("attachment-{}", i + 1));
        let media_type = c
            .get("mediaType")
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream")
            .to_string();
        let data = host.content(d).map_err(too_large)?;
        // what the caller saw when it chose the attachment: the content read now must be the same
        let stored_type = c.get("mediaType").and_then(Value::as_str);
        let found_sha = crate::hash::sha256_hex(&data);
        let sha_differs = expected
            .sha256
            .as_deref()
            .is_some_and(|e| !e.eq_ignore_ascii_case(&found_sha));
        let type_differs = expected
            .media_type
            .as_deref()
            .is_some_and(|e| stored_type.is_none_or(|f| !e.trim().eq_ignore_ascii_case(f.trim())));
        if sha_differs || type_differs {
            return Err(error(
                "mail.attachment_changed",
                "an attachment is not the one expected",
                json!({
                    "attachment": d,
                    "expected": { "sha256": expected.sha256, "mediaType": expected.media_type },
                    "found": { "sha256": found_sha, "mediaType": stored_type },
                    "hint": "read the document again and render the mailing anew",
                }),
            ));
        }
        size += data.len() / 3 * 4 + 200;
        if size > MAX_ORIGINAL {
            return Err(error(
                "mail.too_large",
                "the message would be larger than module code can write",
                json!({ "limit": MAX_ORIGINAL, "hint": "send large files as links" }),
            ));
        }
        files.push(File {
            name,
            media_type: Some(media_type),
            data,
        });
    }
    let names = clean::unique(&files.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
    for (f, n) in files.iter_mut().zip(names) {
        f.name = n;
    }
    // sizes up front: an item over 2 MB fails alone, the others together must stay within 2 MB
    let attached: Vec<usize> = files.iter().map(|f| f.data.len()).collect();
    let sizes: Vec<usize> = items.iter().map(|i| item_size(i, &attached)).collect();
    let total: usize = sizes.iter().filter(|n| **n <= MAX_CALL_BYTES).sum();
    if total > MAX_CALL_BYTES {
        return Err(error(
            "mail.too_many_items",
            "the items of the call are larger than 2 097 152 bytes together",
            json!({ "limit": MAX_CALL_BYTES, "size": total, "hint": "send fewer items per call (at most 50 and 2 MB)" }),
        ));
    }
    let common = Common {
        mailbox: &mb,
        from: &from,
        from_name: from_name.as_deref(),
        reply_to: &reply_to,
        headers: &headers,
        campaign: campaign.as_deref(),
        files: &files,
    };

    // each item in turn: checked and built (an item that fails gives its error and is left out),
    // looked up by its key, and its message uploaded at once, so that only handles stay in memory
    let mut results: Vec<Option<Value>> = vec![None; items.len()];
    let mut pending: Vec<Pending> = Vec::new();
    let mut slots: Vec<String> = Vec::new();
    for (n, item) in items.iter().enumerate() {
        let built = if sizes[n] > MAX_CALL_BYTES {
            Err(error(
                "mail.item_too_large",
                "the item is larger than 2 097 152 bytes",
                json!({ "limit": MAX_CALL_BYTES, "size": sizes[n], "hint": "send smaller parts, fewer images or attachments, or links" }),
            ))
        } else {
            build_item(host, &common, n, item)
        };
        let ready = match built {
            Ok(r) => r,
            Err(e) => {
                results[n] = Some(
                    json!({ "error": serde_json::from_str::<Value>(&e).unwrap_or(Value::String(e)) }),
                );
                continue;
            }
        };
        let mut attrs = ready.attrs;
        if let Some(k) = &ready.key {
            let sl = slot(campaign.as_deref(), k);
            if slots.contains(&sl) {
                let e = error(
                    "mail.bad_params",
                    "a key stands twice in the call",
                    json!({ "param": "key", "key": k, "hint": "give every recipient row once" }),
                );
                results[n] = Some(
                    json!({ "error": serde_json::from_str::<Value>(&e).unwrap_or(Value::String(e)) }),
                );
                continue;
            }
            if let Some((id, mid, status, _)) = existing(host, &mb, &room, &sl)? {
                results[n] = Some(
                    json!({ "id": id, "messageId": mid, "existing": true, "sendStatus": status }),
                );
                continue;
            }
            attrs.insert("campaignSlot".into(), json!(sl));
            slots.push(sl);
        }
        let content = if host.uploads() {
            json!({ "upload": host.put_upload_as_system(&ready.eml, "message/rfc822", "mail.eml")? })
        } else {
            json!({ "base64": B64.encode(&ready.eml) })
        };
        pending.push((n, attrs, content, ready.texts));
    }
    if pending.is_empty() {
        return Ok(
            json!({ "results": results.into_iter().map(|r| r.unwrap_or(Value::Null)).collect::<Vec<_>>() }),
        );
    }
    // one order of the carrier for all new mails, each with its order to send it (the kernel's
    // send window `readyToSend` takes them in turn); a refusal of the kernel fails the call
    let mut ops: Vec<Value> = Vec::new();
    let since = stamp(host.now());
    let mut expect = Map::new();
    expect.insert(mb.clone(), json!(version));
    // the mails point to their campaign; the first mails of a mailing from the mailbox create it
    // (the mailbox's version keeps two calls from both creating one, the unique slot backs it)
    let target = match (&campaign, &state) {
        (Some(_), Some(k)) => {
            if let Some(v) = k.version {
                expect.insert(k.id.clone(), json!(v));
            }
            Some(k.id.clone())
        }
        (Some(c), None) => {
            ops.push(crate::campaign::create_op(
                "campaign", &room, c, &mb, false, false,
            ));
            Some("campaign".to_string())
        }
        _ => None,
    };
    // the orders of a paused campaign wait outside the window (the filter leaves them out)
    let mut refs = Vec::new();
    for (n, mut attrs, content, texts) in pending.into_iter() {
        let r = format!("m{n}");
        // the campaign operations find the mails of a mailbox by it
        attrs.insert("queueMailbox".into(), json!(mb));
        let mid = attrs.get("messageId").cloned().unwrap_or(Value::Null);
        ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { MAIL: attrs } }));
        ops.push(json!({ "op": "link", "reference": LINK_MAILBOX, "from": r, "to": mb }));
        let mut c = json!({ "op": "content", "id": r, "mediaType": "message/rfc822", "filename": "mail.eml" });
        if let (Some(o), Some(src)) = (c.as_object_mut(), content.as_object()) {
            o.extend(src.clone());
        }
        ops.push(c);
        for (t, text) in texts {
            ops.push(json!({ "op": "text", "id": r, "textType": t, "content": text }));
        }
        if let Some(t) = &target {
            ops.push(crate::campaign::link_op(&r, t));
        }
        ops.extend(crate::order::place_ops_with(
            host,
            &r,
            &Value::Null,
            &mb,
            &since,
            campaign.is_some(),
            false,
        ));
        refs.push((n, r, mid));
    }
    ops.push(json!({ "op": "update", "id": mb, "types": { MAILBOX: { "queueSeq": seq + 1 } } }));
    let created = crate::campaign::order_creating(
        host,
        &json!({ "ops": ops, "expectVersions": expect }),
        campaign.is_some() && state.is_none(),
        campaign.as_deref().unwrap_or_default(),
        &mb,
    )?;
    // a key queued at the same moment by another call: the order would fail at its end anyway
    if created
        .get("conflicts")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty())
    {
        return Err(error(
            "mail.duplicate",
            "a key was queued by another call at the same moment",
            json!({ "conflicts": created["conflicts"], "hint": "call again: keys queued meanwhile then come back as existing" }),
        ));
    }
    for (n, r, mid) in refs {
        let id = created.get(&r).and_then(Value::as_str).ok_or_else(|| {
            error(
                "mail.order_result",
                "the kernel did not report a created object",
                json!({ "ref": r, "hint": "report this to the operator of the instance" }),
            )
        })?;
        results[n] = Some(json!({ "id": id, "messageId": mid }));
    }
    Ok(
        json!({ "results": results.into_iter().map(|r| r.unwrap_or(Value::Null)).collect::<Vec<_>>() }),
    )
}

/// Writes of one `cancelCampaign` call (cancelled mails and the waiting mails moving into the freed
/// places): every write costs time in the operation, and the operation must end in time. The
/// caller repeats while `more` is true.
pub const CANCEL_CHUNK: usize = 50;

/// `cancelCampaign {mailbox, campaign, limit?}`: the queued mails of a campaign from a mailbox
/// become `cancelled`, at most `limit` writes per call (a whole number from 1 to 50, default 50,
/// else `mail.bad_params`), plus the mark of the campaign in the first call (51 at the default);
/// fewer mails when waiting mails move into freed places, and at least one mail of the window
/// with the waiting mails moving into its place, so up to 12 writes for a limit below 12 (`more` says whether queued ones remain: call again; a call that answers it
/// cancels at least one mail). Only mails of the window free places: a call that takes none fills
/// nothing. Once half of its time budget of 4 s is spent before the window is filled, a call
/// cancels only waiting mails and leaves those of the window for the next call. The
/// caller must be the mailing's `dispatcher` (read in the caller's identity, whatever its status),
/// or the mailing (read as the caller, else as the carrier) must be `cancelled`, else `mail.not_campaign_dispatcher`;
/// and the caller may create mails in the mailbox's room (as for
/// `sendRendered`, else `mail.not_sender`). A caller who is not the dispatcher must also hold the
/// marker of sending at that room (`create@mail:SendRight`, profile `sender`, else
/// `mail.not_sender`); once the campaign is cancelled (by its dispatcher), the same holds as for a
/// cancelled mailing. The mailing module's carrier (`create@mail:CampaignWrite` at the mailbox's
/// room) needs neither: it cancels the campaigns of the mailings it retires. The first call marks the `mail:Campaign` of the mailing from the mailbox
/// `cancelled` (created when there is none), in the same order as its first mails; it stays so, and
/// `sendRendered` queues nothing more into it. Cancelled mails leave the send window; waiting mails
/// of other campaigns take the places. Mails in the window go first. Mails placed with an order
/// (`mail:SendOrder`, since 0.16) come before the queued mails of earlier versions: their orders
/// are detached with the outcome `withdrawn` in their send logs, 25 per call together with those
/// marked unclear below (half of `limit`, at least one); a mail whose failure
/// hangs at the kernel stays (`failing` counts them, up to 100; the failure list resolves them),
/// and so does one whose attempt the drone began (`started`: its report decides), and one whose
/// last attempt was unclear (`unclear`: a person decides with `resolveUnclear`; an order sent again
/// after an unclear attempt becomes unclear instead of being taken back). Returns `{cancelled,
/// failing, started, unclear, more}`.
pub fn cancel_campaign(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let limit = crate::campaign::limit_param(params)?;
    let budget = crate::work::Budget::start(host);
    let (mb, mb_attrs, room, campaign) = crate::campaign::call_params(host, params)?;
    let dispatcher = crate::campaign::is_dispatcher(host, &campaign)?;
    let state = crate::campaign::find_campaign(host, &campaign, &mb)?;
    // a mailing cancelled after it was handed over (or a campaign its dispatcher cancelled): who
    // may send from the mailbox stops its mails; the status is read in the caller's identity, else
    // as the carrier (which need not read the mailing's module types)
    let is_cancelled = |v: Value| {
        part(&v, MAILING)
            .and_then(|a| a.get("status"))
            .and_then(Value::as_str)
            == Some("cancelled")
    };
    let cancelled = || {
        state.as_ref().is_some_and(|k| k.cancelled)
            || host.get(&campaign).ok().is_some_and(is_cancelled)
            || host.get_as_system(&campaign).ok().is_some_and(is_cancelled)
    };
    // the mailing module's carrier (`create@mail:CampaignWrite` at the mailbox's room) cancels the
    // campaigns of the mailings it retires, whatever their status
    if !dispatcher && !crate::campaign::campaign_writer(host, &room, &campaign)? {
        if !cancelled() {
            return Err(crate::campaign::not_dispatcher(
                &campaign,
                "only the dispatcher of a mailing cancels it, or, once the mailing is cancelled, anyone who may send from the mailbox (profile sender)",
            ));
        }
        // stopping the mails of another's mailing is sending from the mailbox: a sender may
        if !host.may(&room, crate::send::SEND_RIGHT)? {
            return Err(crate::send::not_sender(&mb));
        }
    }
    // the orders of the campaign's mails first (since 0.16): each one's send log gets the outcome
    // `withdrawn` and the order is detached; a mail whose failure hangs stays for the failure list
    let orders = (limit * crate::order::CANCEL_ORDERS / CANCEL_CHUNK).max(1);
    let c = crate::order::cancel_order_ops(host, &campaign, &mb, orders)?;
    let (n, failing, started, unclear) = (c.cancelled, c.failing, c.started, c.unclear);
    if !c.ops.is_empty() {
        let (state_ops, state_version) =
            crate::campaign::cancel_ops(state.as_ref(), &room, &campaign, &mb);
        let mut versions = c.versions;
        if let Some((id, v)) = state_version {
            versions.insert(id, json!(v));
        }
        let mut ops = state_ops;
        ops.extend(c.ops);
        if !ops.is_empty() {
            let order = if versions.is_empty() {
                Value::Array(ops)
            } else {
                json!({ "ops": ops, "expectVersions": versions })
            };
            crate::campaign::order_creating(host, &order, state.is_none(), &campaign, &mb)?;
        }
        // orders may be left, and mails queued by earlier versions after them: call again
        return Ok(
            json!({ "cancelled": n, "failing": failing, "started": started, "unclear": unclear, "more": true }),
        );
    }
    // the mails the drone may take first (in the window), then the waiting ones
    // (in-window mails leave room for the waiting mails moving into their places)
    let base =
        format!("campaign = '{campaign}' and queueMailbox = '{mb}' and sendStatus = 'queued'");
    let mut found: Vec<(String, Option<i64>)> = Vec::new();
    let mut more = false;
    // at least one mail of the window per call, whatever the limit
    let in_window_max = limit.saturating_sub(crate::window::PROMOTE_MAX).max(1);
    let (mut in_window, mut first) = (0, true);
    // mails queued before the window (no `inWindow`) stand in the drone's filters: with the window
    for (w, max) in [
        (
            format!("{base} and (inWindow.empty() or inWindow = true)"),
            in_window_max,
        ),
        (format!("{base} and inWindow = false"), limit),
    ] {
        // at least ten places are left for the waiting ones
        let room_left = max.saturating_sub(found.len());
        if room_left == 0 {
            more = true;
            continue;
        }
        let page = host.query_as_system(MAIL, &json!({ "where": w, "limit": room_left }))?;
        for i in page
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if let Some(id) = i.get("id").and_then(Value::as_str) {
                found.push((id.to_string(), i.get("_version").and_then(Value::as_i64)));
            }
        }
        more |= page.get("next").and_then(Value::as_str).is_some();
        if first {
            in_window = found.len();
            first = false;
        }
    }
    // half the time budget spent already: only waiting mails, which free no place, so that no
    // fill of the window has to run; the mails of the window are left for the next call
    let late = budget.half_spent(host) && found.len() > in_window;
    if late {
        found.drain(..in_window);
        in_window = 0;
        more = true;
    }
    // the write expects the versions the query read: a mail changed since (reported, retried)
    // fails the call with `version.changed`, and the caller repeats it. No further read per mail:
    // within the order the query is the current state
    // the campaign becomes cancelled first, in the same order as the first mails
    let (state_ops, state_version) =
        crate::campaign::cancel_ops(state.as_ref(), &room, &campaign, &mb);
    if found.is_empty() {
        if !state_ops.is_empty() {
            match &state_version {
                Some((id, v)) => {
                    host.order_as_system(&json!({ "ops": state_ops, "expectVersions": { id: v } }))?
                }
                None => crate::campaign::order_creating(
                    host,
                    &Value::Array(state_ops),
                    true,
                    &campaign,
                    &mb,
                )?,
            };
        }
        return Ok(
            json!({ "cancelled": 0, "failing": failing, "started": started, "unclear": unclear, "more": more }),
        );
    }
    // the cancelled mails free their places (whatever the store still says); waiting mails of other
    // campaigns, or of none, take them
    let leaving: Vec<String> = found.iter().map(|(id, _)| id.clone()).collect();
    let leaving: Vec<&str> = leaving.iter().map(String::as_str).collect();
    // no mail of the window leaves (only waiting ones of the campaign, or too late for a fill): no
    // place is freed, so nothing moves in
    let fill = if late || in_window == 0 {
        crate::window::Fill {
            promoted: vec![],
            entering: 0,
            may_park: false,
        }
    } else {
        crate::window::fill(
            host,
            &mb,
            crate::window::size(&mb_attrs),
            &leaving,
            0,
            Some(&campaign),
        )?
    };
    // the writes stay within `limit`: waiting mails of the campaign (last in the list) are left
    // for the next call; the mails of the window stay all, as the fill counted on their places,
    // and at least one mail goes, so that a call never answers `more` without progress
    let keep = limit
        .saturating_sub(fill.promoted.len() + state_ops.len())
        .max(in_window)
        .max(1);
    if found.len() > keep {
        found.truncate(keep);
        more = true;
    }
    let mut ids: Vec<String> = Vec::new();
    let mut versions = Map::new();
    for (id, v) in found {
        if let Some(v) = v {
            versions.insert(id.clone(), json!(v));
        }
        ids.push(id);
    }
    if let Some((id, v)) = state_version {
        versions.insert(id, json!(v));
    }
    let mut ops = state_ops;
    ops.extend(ids.iter().map(
        |id| json!({ "op": "update", "id": id, "types": { MAIL: { "sendStatus": "cancelled" } } }),
    ));
    ops.extend(fill.promoted);
    let order = if versions.is_empty() {
        Value::Array(ops)
    } else {
        json!({ "ops": ops, "expectVersions": versions })
    };
    crate::campaign::order_creating(host, &order, state.is_none(), &campaign, &mb)?;
    Ok(
        json!({ "cancelled": ids.len(), "failing": failing, "started": started, "unclear": unclear, "more": more }),
    )
}
