//! Sending: `draft` stores a draft in the room of a mailbox, `send` turns it into the final RFC 822
//! message and queues it, `sendJob` hands a queued mail to the sending drone, `sent` records what
//! the drone reports. `compose` builds the same message without storing anything. The module never
//! talks SMTP itself: a drone takes queued mails (filter `readyToSend`, woken by `needsSend`), sends
//! `_content` unchanged and reports back with `sent`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::import::{MAX_ORIGINAL, mail_attributes, part};
use crate::parse;
use crate::reply::{address_ok, encoded_words, id_ok};
use crate::{ATTACHMENT, Host, LINK_ATTACHMENT, LINK_MAILBOX, MAIL, MAILBOX, TEXT_MD, TEXT_MDPLAIN, TEXT_TXT, clean, error};

/// Most addresses in `to`, `cc` and `bcc` together.
pub const MAX_RECIPIENTS: usize = 100;
/// Most attachments given to `draft` or `compose` in one call.
pub const MAX_ATTACHMENTS: usize = 50;

/// Waits before the next try after a `retry` report: by the number of reports so far (1, 5, 15,
/// then 60 minutes). Also used for the tries of the archiving worker.
pub fn retry_wait(attempts: u64) -> chrono::Duration {
    match attempts {
        0 | 1 => chrono::Duration::minutes(1),
        2 => chrono::Duration::minutes(5),
        3 => chrono::Duration::minutes(15),
        _ => chrono::Duration::minutes(60),
    }
}

const FOLDER_DRAFTS: &str = "Drafts";
const FOLDER_SENT: &str = "Sent";

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn bad(param: &str, description: &str, hint: &str) -> String {
    error("mail.bad_params", description, json!({ "param": param, "hint": hint }))
}

fn str_param(params: &Value, key: &str) -> Option<String> {
    params.get(key).and_then(Value::as_str).map(clean::line).filter(|s| !s.is_empty())
}

fn id_param(params: &Value, hint: &str) -> Result<String, String> {
    str_param(params, "id").ok_or_else(|| bad("id", "id (the mail) is required", hint))
}

fn attr_str(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs.get(key).and_then(Value::as_str).map(clean::line).filter(|s| !s.is_empty())
}

fn attr_list(attrs: &Map<String, Value>, key: &str) -> Vec<String> {
    attrs.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(clean::line).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

fn refs(view: &Value, end: &str) -> Vec<String> {
    view.get("references").and_then(|r| r.get(end)).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default()
}

/// Addresses of one parameter, each once: each must fit a header (`mail.bad_params` names the first
/// that does not).
fn addresses(params: &Value, key: &str) -> Result<Vec<String>, String> {
    let Some(v) = params.get(key) else { return Ok(Vec::new()) };
    let list = v.as_array().ok_or_else(|| bad(key, &format!("{key} must be a list of addresses"), "for example [\"anna@example.org\"]"))?;
    let mut out: Vec<String> = Vec::new();
    for a in list {
        let a = a.as_str().map(clean::line).unwrap_or_default();
        if !address_ok(&a) {
            return Err(error("mail.bad_params", "an address cannot be used", json!({ "param": key, "address": a, "hint": "give plain addresses such as anna@example.org, without names" })));
        }
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
            out.push(a);
        }
    }
    Ok(out)
}

/// The envelope recipients: `to`, `cc`, `bcc` that fit a header, each address once (compared
/// without case, as `recipients` of an import).
fn envelope(to: &[String], cc: &[String], bcc: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in to.iter().chain(cc).chain(bcc) {
        if address_ok(a) && !out.iter().any(|x| x.eq_ignore_ascii_case(a)) {
            out.push(a.clone());
        }
    }
    out
}

/// A display name for `From`: as it is when it is plain ASCII words, quoted when it holds other
/// ASCII characters, as encoded words otherwise.
fn display_name(name: &str) -> Option<String> {
    let n = clean::line(name);
    let n = n.trim();
    if n.is_empty() {
        return None;
    }
    if !n.is_ascii() {
        return Some(encoded_words(n));
    }
    if n.chars().all(|c| c.is_ascii_alphanumeric() || " !#$%&'*+-/=?^_`{|}~".contains(c)) {
        return Some(n.to_string());
    }
    Some(format!("\"{}\"", n.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// The address a mailbox sends from: `smtpAccount`, else `account`, if it is an address.
fn sender_of(mailbox: &Map<String, Value>) -> Option<String> {
    attr_str(mailbox, "smtpAccount").or_else(|| attr_str(mailbox, "account")).filter(|a| address_ok(a))
}

/// A mailbox the caller can read: its attributes and its room.
fn mailbox(host: &dyn Host, id: &str) -> Result<(Map<String, Value>, String), String> {
    let view = host.get(id).map_err(|_| error("mail.not_a_mailbox", "the mailbox cannot be read", json!({ "id": id, "hint": "give the id of a mailbox you can read" })))?;
    let attrs = part(&view, MAILBOX).cloned().ok_or_else(|| error("mail.not_a_mailbox", "the object is not a mailbox", json!({ "id": id, "hint": "give the id of a mail:Mailbox" })))?;
    let room = view.get("room").and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.not_a_mailbox", "the mailbox has no room", json!({ "id": id, "hint": "give the id of a mailbox whose room you can read" })))?;
    Ok((attrs, room))
}

fn no_sender(mailbox: &str) -> String {
    error("mail.no_sender", "the mailbox has no address to send from", json!({ "id": mailbox, "hint": "set smtpAccount (or account) of the mailbox to an address" }))
}

/// `draft {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, answering?, attachments?}`: a draft in the room
/// of the mailbox, in the caller's identity. Attachments are upload handles of the caller
/// (`[{upload, filename?, mediaType}]`); `answering` is the id of the mail answered, `replyTo` the addresses for `Reply-To`, `fromName` the sender's display name. Returns
/// `{mail, attachments}`.
pub fn draft(host: &dyn Host, params: &Value) -> Result<Value, String> {
    draft_with(host, params, Map::new())
}

/// `draft` with further attributes of the mail (`forward` adds `forwarded`).
pub(crate) fn draft_with(host: &dyn Host, params: &Value, more: Map<String, Value>) -> Result<Value, String> {
    let mb = str_param(params, "mailbox").ok_or_else(|| bad("mailbox", "mailbox is required", "give the id of the mailbox to send from"))?;
    let (mb_attrs, room) = mailbox(host, &mb)?;
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let (to, cc, bcc) = (addresses(params, "to")?, addresses(params, "cc")?, addresses(params, "bcc")?);
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error("mail.no_recipient", "a draft needs at least one recipient", json!({ "param": "to", "hint": "give to, cc or bcc" })));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error("mail.bad_params", "too many recipients", json!({ "param": "to", "limit": MAX_RECIPIENTS, "hint": "send to a list address instead" })));
    }
    let reply_to = addresses(params, "replyTo")?;
    let from_name = params.get("fromName").and_then(Value::as_str).map(clean::line).filter(|s| !s.trim().is_empty());
    let subject = params.get("subject").and_then(Value::as_str).map(clean::line).unwrap_or_default();
    let markdown = params.get("markdown").and_then(Value::as_str).map(clean::text).unwrap_or_default();
    let now = host.now();

    let mut a = Map::new();
    a.insert("title".into(), json!(if subject.is_empty() { parse::NO_SUBJECT.to_string() } else { subject.clone() }));
    a.insert("documentDate".into(), json!(parse::day(now)));
    if !subject.is_empty() {
        a.insert("subject".into(), json!(subject));
    }
    a.insert("from".into(), json!(from));
    a.insert("sender".into(), json!(from_name.clone().unwrap_or_else(|| from.clone())));
    for (k, v) in [("to", &to), ("cc", &cc), ("bcc", &bcc), ("replyTo", &reply_to)] {
        if !v.is_empty() {
            a.insert(k.into(), json!(v));
        }
    }
    a.insert("recipients".into(), json!(envelope(&to, &cc, &bcc)));
    a.insert("receivedAt".into(), json!(stamp(now)));
    a.insert("folder".into(), json!(FOLDER_DRAFTS));
    a.insert("sendStatus".into(), json!("draft"));
    a.extend(more);
    if let Some(orig) = str_param(params, "answering") {
        let view = host.get(&orig)?;
        let o = part(&view, MAIL).ok_or_else(|| error("mail.not_a_mail", "answering is not a mail", json!({ "id": orig, "hint": "give the id of the mail:Mail answered" })))?;
        let mid = attr_str(o, "messageId").filter(|m| id_ok(m));
        let mut references: Vec<String> = attr_list(o, "references").into_iter().filter(|r| id_ok(r)).collect();
        if let Some(m) = &mid {
            if !references.contains(m) {
                references.push(m.clone());
            }
            a.insert("inReplyTo".into(), json!(m));
        }
        if !references.is_empty() {
            a.insert("references".into(), json!(references));
        }
    }

    let mut ops = vec![
        json!({ "op": "create", "ref": "m", "room": room, "types": { MAIL: a } }),
        json!({ "op": "link", "reference": LINK_MAILBOX, "from": "m", "to": mb }),
    ];
    if !markdown.is_empty() {
        ops.push(json!({ "op": "text", "id": "m", "textType": TEXT_MD, "content": markdown }));
    }
    let files = match params.get("attachments") {
        None => Vec::new(),
        Some(v) => v.as_array().cloned().ok_or_else(|| bad("attachments", "attachments must be a list", "give [{upload, filename, mediaType}]"))?,
    };
    if files.len() > MAX_ATTACHMENTS {
        return Err(error("mail.too_many_parts", "more attachments than one draft takes at once", json!({ "limit": MAX_ATTACHMENTS, "hint": "add further files to the attachments folder of the draft" })));
    }
    let mut names = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let upload = f.get("upload").and_then(Value::as_str).filter(|s| !s.is_empty());
        let media = f.get("mediaType").and_then(Value::as_str).map(clean::line).filter(|s| s.contains('/'));
        let (Some(upload), Some(media)) = (upload, media) else {
            return Err(bad("attachments", "every attachment needs upload and mediaType", "for example {\"upload\": \"…\", \"filename\": \"offer.pdf\", \"mediaType\": \"application/pdf\"}"));
        };
        let name = f.get("filename").and_then(Value::as_str).and_then(clean::filename).unwrap_or_else(|| format!("attachment-{}.{}", i + 1, clean::extension(&media)));
        names.push((upload.to_string(), media, name));
    }
    let unique = clean::unique(&names.iter().map(|(_, _, n)| n.clone()).collect::<Vec<_>>());
    let mut refs_out = Vec::new();
    for (i, ((upload, media, _), name)) in names.iter().zip(unique).enumerate() {
        let r = format!("a{}", i + 1);
        ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { ATTACHMENT: { "title": name, "documentDate": parse::day(now), "inline": false } } }));
        ops.push(json!({ "op": "link", "reference": LINK_ATTACHMENT, "from": r, "to": "m" }));
        ops.push(json!({ "op": "content", "id": r, "mediaType": media, "filename": name, "upload": upload }));
        refs_out.push(r);
    }
    let created = host.order(&Value::Array(ops))?;
    let id = |r: &str| created.get(r).and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report a created object", json!({ "ref": r, "hint": "report this to the operator of the instance" })));
    Ok(json!({ "mail": id("m")?, "attachments": refs_out.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()? }))
}

/// A file of an attachment for the message.
pub struct File {
    pub name: String,
    pub media_type: String,
    pub data: Vec<u8>,
}

/// What goes into the message.
pub struct Outgoing<'a> {
    pub from: &'a str,
    /// display name of the sender, if any
    pub from_name: Option<&'a str>,
    /// addresses for `Reply-To`
    pub reply_to: &'a [String],
    pub to: &'a [String],
    pub cc: &'a [String],
    /// written as a `Bcc` header only for a draft deposited in the mailbox (never for sending)
    pub bcc: &'a [String],
    pub subject: &'a str,
    pub date: DateTime<Utc>,
    pub message_id: &'a str,
    pub in_reply_to: Option<&'a str>,
    pub references: &'a [String],
    pub body: &'a str,
    pub files: &'a [File],
    /// further header lines `(name, value)` after `References`
    pub extra: &'a [(String, String)],
}

/// Lines of at most 76 characters of base64, CRLF-terminated.
fn base64_lines(data: &[u8]) -> String {
    let enc = B64.encode(data);
    let mut s = String::with_capacity(enc.len() + enc.len() / 38);
    for chunk in enc.as_bytes().chunks(76) {
        s.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        s.push_str("\r\n");
    }
    s
}

/// The text part: 7bit when it is short-lined ASCII, base64 otherwise.
fn text_part(body: &str) -> String {
    let crlf = clean::text(body).replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
    let plain = crlf.is_ascii() && crlf.split("\r\n").all(|l| l.len() <= 998);
    if plain {
        format!("Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 7bit\r\n\r\n{crlf}\r\n")
    } else {
        format!("Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}", base64_lines(crlf.as_bytes()))
    }
}

/// `filename` parameter: quoted ASCII, else RFC 2231 (`filename*=UTF-8''…`).
fn filename_param(name: &str) -> String {
    if name.is_ascii() && name.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
        format!("filename=\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
        format!("filename*=UTF-8''{enc}")
    }
}

/// Longest header line written before folding, and the longest unbroken run of a subject.
const FOLD_AT: usize = 78;
const MAX_WORD: usize = 900;

/// A header line `Name: value` folded before spaces so that lines stay short (RFC 5322 2.2.3);
/// values that are folded already (encoded words) are taken as they are.
fn header(name: &str, value: &str) -> String {
    let line = format!("{name}: {value}");
    if line.contains("\r\n") || line.len() <= FOLD_AT {
        return format!("{line}\r\n");
    }
    let mut out = String::new();
    let mut len = 0;
    for (i, word) in line.split(' ').enumerate() {
        if i > 0 {
            if len + 1 + word.len() > FOLD_AT && len > 0 {
                out.push_str("\r\n");
                len = 0;
            }
            out.push(' ');
            len += 1;
        }
        out.push_str(word);
        len += word.len();
    }
    out.push_str("\r\n");
    out
}

/// A media type that fits `Content-Type` of a base64 part: `type/subtype` of token characters, with
/// only a `charset` parameter kept for `text/*`; `message/*` and `multipart/*` (which must not be
/// base64, RFC 2045 6.4) and anything else become `application/octet-stream`.
fn media_type(m: &str) -> String {
    let token = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b));
    let mut parts = m.split(';');
    let base = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
    let ok = match base.split_once('/') {
        Some((t, st)) => token(t) && token(st) && t != "message" && t != "multipart",
        None => false,
    };
    if !ok {
        return "application/octet-stream".into();
    }
    let charset = parts.filter_map(|p| p.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case("charset")).map(|(_, v)| v.trim().trim_matches('"').to_string()).filter(|v| token(v));
    match charset {
        Some(c) if base.starts_with("text/") => format!("{base}; charset={c}"),
        _ => base,
    }
}

/// The final message as RFC 822 bytes: the body as `text/plain`, with files as `multipart/mixed`.
/// Addresses and ids that do not fit a header are left out. A message to send carries no Bcc (empty
/// `bcc`); the drone takes the envelope recipients from the mail's attributes. A draft deposited in
/// the mailbox keeps its Bcc, so that the person sending it later sees it.
pub fn build_eml(m: &Outgoing<'_>) -> Vec<u8> {
    let mut s = String::new();
    match m.from_name.and_then(display_name) {
        Some(n) => s.push_str(&header("From", &format!("{n} <{}>", m.from))),
        None => s.push_str(&header("From", m.from)),
    }
    let reply_to: Vec<&str> = m.reply_to.iter().filter(|a| address_ok(a)).map(String::as_str).collect();
    if !reply_to.is_empty() {
        s.push_str(&header("Reply-To", &reply_to.join(", ")));
    }
    let to: Vec<&str> = m.to.iter().filter(|a| address_ok(a)).map(String::as_str).collect();
    let cc: Vec<&str> = m.cc.iter().filter(|a| address_ok(a)).map(String::as_str).collect();
    if !to.is_empty() {
        s.push_str(&header("To", &to.join(", ")));
    } else if cc.is_empty() {
        // only Bcc recipients: say so instead of leaving the header out
        s.push_str("To: undisclosed-recipients:;\r\n");
    }
    if !cc.is_empty() {
        s.push_str(&header("Cc", &cc.join(", ")));
    }
    let bcc: Vec<&str> = m.bcc.iter().filter(|a| address_ok(a)).map(String::as_str).collect();
    if !bcc.is_empty() {
        s.push_str(&header("Bcc", &bcc.join(", ")));
    }
    let subject: String = clean::line(m.subject).split(' ').map(|w| clean::cut_bytes(w, MAX_WORD)).collect::<Vec<_>>().join(" ");
    s.push_str(&header("Subject", &encoded_words(&subject)));
    s.push_str(&format!("Date: {}\r\n", m.date.to_rfc2822()));
    s.push_str(&format!("Message-ID: <{}>\r\n", m.message_id));
    if let Some(id) = m.in_reply_to.filter(|i| id_ok(i)) {
        s.push_str(&format!("In-Reply-To: <{id}>\r\n"));
    }
    let refs: Vec<String> = m.references.iter().filter(|r| id_ok(r)).map(|r| format!("<{r}>")).collect();
    if !refs.is_empty() {
        s.push_str(&header("References", &refs.join(" ")));
    }
    for (name, value) in m.extra {
        // a header name is a token (RFC 5322 2.2); anything else is left out
        if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            s.push_str(&header(name, &clean::line(value)));
        }
    }
    s.push_str("MIME-Version: 1.0\r\n");
    if m.files.is_empty() {
        s.push_str(&text_part(m.body));
        return s.into_bytes();
    }
    let boundary = format!("=_i3cm_{}", &crate::hash::sha256_hex(m.message_id.as_bytes())[..32]);
    s.push_str(&format!("Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"));
    s.push_str(&format!("--{boundary}\r\n"));
    s.push_str(&text_part(m.body));
    for f in m.files {
        if f.media_type == "message/rfc822" && rfc822_fits(&f.data, &boundary) {
            // a mail goes along unchanged; message/rfc822 must not be base64 (RFC 2045 6.4)
            let cte = "7bit";
            s.push_str(&format!("--{boundary}\r\n"));
            s.push_str(&format!("Content-Type: message/rfc822\r\nContent-Disposition: attachment; {}\r\nContent-Transfer-Encoding: {cte}\r\n\r\n", filename_param(&f.name)));
            s.push_str(&String::from_utf8_lossy(&f.data));
            if !f.data.ends_with(b"\r\n") {
                s.push_str("\r\n");
            }
            continue;
        }
        let media = media_type(&clean::line(&f.media_type));
        s.push_str(&format!("--{boundary}\r\n"));
        s.push_str(&format!("Content-Type: {media}\r\nContent-Disposition: attachment; {}\r\nContent-Transfer-Encoding: base64\r\n\r\n", filename_param(&f.name)));
        s.push_str(&base64_lines(&f.data));
    }
    s.push_str(&format!("--{boundary}--\r\n"));
    s.into_bytes()
}

/// Whether a mail can go as a `message/rfc822` part unchanged (`7bit`): ASCII, lines ending in CRLF
/// and at most 998 bytes, no control characters but tabs, and no line that the boundary would end.
/// Otherwise it goes as a file (`application/octet-stream`, base64), so that no relay needs 8BITMIME.
fn rfc822_fits(data: &[u8], boundary: &str) -> bool {
    if !data.is_ascii() {
        return false;
    }
    let Ok(text) = std::str::from_utf8(data) else { return false };
    let mark = format!("--{boundary}");
    !text.is_empty() && text.split("\r\n").all(|l| l.len() <= 998 && !l.chars().any(|c| c.is_control() && c != '\t') && !l.starts_with(&mark))
}

/// A new Message-ID (without angle brackets): a hash of `id` (the mail's id; for `compose` the
/// mailbox, `to` and `cc`, subject and a hash of the body) and the time, at the domain of the sender.
pub fn message_id(id: &str, now: DateTime<Utc>, from: &str) -> String {
    let h = crate::hash::sha256_hex(format!("{id}|{}", now.to_rfc3339_opts(SecondsFormat::Nanos, true)).as_bytes());
    let domain = from.rsplit('@').next().filter(|d| !d.is_empty()).unwrap_or("i3cm.invalid");
    format!("i3cm.{}@{domain}", &h[..24])
}

/// What a message built from a draft consists of, read in the caller's identity.
pub(crate) struct Prepared {
    pub from: String,
    pub from_name: Option<String>,
    pub reply_to: Vec<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub files: Vec<File>,
    pub references: Vec<String>,
    pub in_reply_to: Option<String>,
}

impl Prepared {
    /// The message bytes; with `with_bcc` the `Bcc` header is written (a draft for the mailbox).
    pub fn build(&self, now: DateTime<Utc>, mid: &str, with_bcc: bool, extra: &[(String, String)]) -> Vec<u8> {
        let bcc: &[String] = if with_bcc { &self.bcc } else { &[] };
        build_eml(&Outgoing { from: &self.from, from_name: self.from_name.as_deref(), reply_to: &self.reply_to, to: &self.to, cc: &self.cc, bcc, subject: &self.subject, date: now, message_id: mid, in_reply_to: self.in_reply_to.as_deref(), references: &self.references, body: &self.body, files: &self.files, extra })
    }
}

/// Reads what the message of a draft is made of (mailbox and sender, recipients checked again,
/// subject, body, attachments), as `send` and `depositPreview` need it.
pub(crate) fn prepare(host: &dyn Host, id: &str, view: &Value, attrs: &Map<String, Value>) -> Result<Prepared, String> {
    let id = id.to_string();
    let mb = refs(view, "mailbox").into_iter().next().ok_or_else(|| error("mail.no_sender", "the draft belongs to no mailbox", json!({ "id": id, "hint": "link the draft to the mailbox to send from" })))?;
    let (mb_attrs, _) = mailbox(host, &mb)?;
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let doc = part(view, crate::DOCUMENT);
    let get = |k: &str| attr_str(attrs, k).or_else(|| doc.and_then(|d| attr_str(d, k)));
    let (to, cc, bcc) = (attr_list(attrs, "to"), attr_list(attrs, "cc"), attr_list(attrs, "bcc"));
    // the attributes may have been edited since `draft`: check them as `draft` does
    for (k, list) in [("to", &to), ("cc", &cc), ("bcc", &bcc)] {
        if let Some(a) = list.iter().find(|a| !address_ok(a)) {
            return Err(error("mail.bad_params", "a recipient is not a plain address", json!({ "id": id, "param": k, "address": a, "hint": "write addresses as name@example.org, without display names" })));
        }
    }
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error("mail.no_recipient", "the draft has no recipient", json!({ "id": id, "hint": "set to, cc or bcc of the draft" })));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error("mail.bad_params", "too many recipients", json!({ "id": id, "param": "to", "limit": MAX_RECIPIENTS, "hint": "send to a list address instead" })));
    }
    // the views show and edit the subject as `title`, so `title` is the subject of a draft; only
    // the placeholder of a draft without subject defers to `subject`
    let subject = match get("title") {
        Some(t) if t != parse::NO_SUBJECT => t,
        _ => get("subject").unwrap_or_default(),
    };
    // a draft without a text is sent with an empty body
    let has_md = view.get("texts").and_then(Value::as_array).is_some_and(|t| t.iter().any(|x| x.as_str() == Some(TEXT_MD)));
    let body = if has_md { host.text(&id, TEXT_MD)? } else { String::new() };
    if view.get("referencesTruncated").and_then(Value::as_array).is_some_and(|t| t.iter().any(|x| x.as_str() == Some("attachments"))) {
        return Err(error("mail.too_many_parts", "the draft has more attachments than one message takes", json!({ "id": id, "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" })));
    }
    let attachments = refs(view, "attachments");
    if attachments.len() > MAX_ATTACHMENTS {
        return Err(error("mail.too_many_parts", "the draft has more attachments than one message takes", json!({ "id": id, "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" })));
    }
    let mut files = Vec::new();
    let mut size = body.len();
    for a in attachments {
        let av = host.get(&a)?;
        if part(&av, ATTACHMENT).is_none() {
            continue;
        }
        let c = av.get("content");
        let name = c.and_then(|c| c.get("filename")).and_then(Value::as_str).and_then(clean::filename).unwrap_or_else(|| format!("attachment-{}", files.len() + 1));
        let media_type = c.and_then(|c| c.get("mediaType")).and_then(Value::as_str).unwrap_or("application/octet-stream").to_string();
        let data = host.content(&a).map_err(too_large)?;
        size += data.len() / 3 * 4 + 200;
        if size > MAX_ORIGINAL {
            return Err(error("mail.too_large", "the message would be larger than module code can write", json!({ "limit": MAX_ORIGINAL, "hint": "send large files as links" })));
        }
        files.push(File { name, media_type, data });
    }
    let forwarded = attr_list(attrs, "forwarded");
    if files.len() + forwarded.len() > MAX_ATTACHMENTS {
        return Err(error("mail.too_many_parts", "the draft has more attachments than one message takes", json!({ "id": id, "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" })));
    }
    for f in forwarded {
        let file = forwarded_file(host, &f, files.len() + 1)?;
        size += file.data.len() / 3 * 4 + 200;
        if size > MAX_ORIGINAL {
            return Err(error("mail.too_large", "the message would be larger than module code can write", json!({ "limit": MAX_ORIGINAL, "hint": "send large files as links" })));
        }
        files.push(file);
    }
    let names = clean::unique(&files.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
    for (f, n) in files.iter_mut().zip(names) {
        f.name = n;
    }
    let reply_to = attr_list(attrs, "replyTo");
    // `sender` holds the address when the draft had no display name; an address is no name
    let from_name = get("sender").filter(|n| !address_ok(n));
    let references = attr_list(attrs, "references");
    let in_reply_to = attr_str(attrs, "inReplyTo");
    Ok(Prepared { from, from_name, reply_to, to, cc, bcc, subject, body, files, references, in_reply_to })
}

/// A forwarded object (`forwarded` of a draft) as a file, read in the caller's identity: a mail with
/// its original goes as `message/rfc822`, any other document (an attachment of a mail, a document
/// of `dms`) with its file. `mail.forward_unreadable` when the caller cannot read it or it holds no
/// file.
fn forwarded_file(host: &dyn Host, id: &str, n: usize) -> Result<File, String> {
    let gone = || error("mail.forward_unreadable", "a forwarded object cannot be read", json!({ "forwarded": id, "hint": "remove it from forwarded of the draft, or ask for read access" }));
    let v = host.get(id).map_err(|_| gone())?;
    let doc = part(&v, crate::DOCUMENT);
    let c = v.get("content").filter(|c| c.is_object()).ok_or_else(gone)?;
    let data = host.content(id).map_err(too_large)?;
    if part(&v, MAIL).is_some() {
        let title = doc.and_then(|d| attr_str(d, "title")).or_else(|| part(&v, MAIL).and_then(|m| attr_str(m, "subject")));
        let name = title.and_then(|t| clean::filename(&format!("{}.eml", t.replace(['/', '\\'], "-").trim_end_matches(['.', ' '])))).unwrap_or_else(|| format!("forwarded-{n}.eml"));
        return Ok(File { name, media_type: "message/rfc822".into(), data });
    }
    if doc.is_none() {
        return Err(gone());
    }
    let media_type = c.get("mediaType").and_then(Value::as_str).unwrap_or("application/octet-stream").to_string();
    let name = c.get("filename").and_then(Value::as_str).and_then(clean::filename).unwrap_or_else(|| format!("attachment-{n}.{}", clean::extension(&media_type)));
    Ok(File { name, media_type, data })
}

/// `send {id}`: builds the final message of a draft (or of a mail whose sending failed), stores it
/// as the mail's content and queues it, in the caller's identity (it needs `write` at the mail).
/// Any other `sendStatus` gives `mail.not_a_draft`. The body is the `md` text (empty without one),
/// the files are the attachments of the mail. Returns `{mail, messageId, contentHash, sendStatus}`.
pub fn send(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of a draft")?;
    let view = host.get(&id)?;
    let attrs = part(&view, MAIL).ok_or_else(|| error("mail.not_a_mail", "the object is not a mail", json!({ "id": id, "hint": "give the id of a mail:Mail" })))?;
    let status = attr_str(attrs, "sendStatus");
    if !matches!(status.as_deref(), Some("draft" | "failed")) {
        return Err(error("mail.not_a_draft", "only a draft or a mail whose sending failed can be sent", json!({ "id": id, "sendStatus": status, "hint": "make a new draft" })));
    }
    let p = prepare(host, &id, &view, attrs)?;
    let now = host.now();
    let mid = message_id(&id, now, &p.from);
    let eml = p.build(now, &mid, false, &[]);
    if eml.len() > MAX_ORIGINAL {
        return Err(error("mail.too_large", "the message would be larger than module code can write", json!({ "limit": MAX_ORIGINAL, "size": eml.len(), "hint": "send large files as links" })));
    }
    let (to, cc, bcc) = (&p.to, &p.cc, &p.bcc);

    // Read the message as an import would, so a later import of the sent copy finds the same key.
    let parsed = parse::parse(&eml, Some(now))?;
    let mut extra = Map::new();
    extra.insert("folder".into(), json!(FOLDER_SENT));
    extra.insert("sendStatus".into(), json!("queued"));
    extra.insert("queuedAt".into(), json!(stamp(now)));
    if !bcc.is_empty() {
        extra.insert("bcc".into(), json!(bcc));
    }
    extra.insert("recipients".into(), json!(envelope(to, cc, bcc)));
    // a new message starts a new sending: what earlier reports wrote does not apply to it
    extra.insert("sendAttempts".into(), json!(0));
    for k in ["retryAfter", "sendError", "smtpResponse"] {
        extra.insert(k.into(), Value::Null);
    }
    let mut new_attrs = mail_attributes(&parsed.mail, &extra);
    // `sentAt` is set when the drone reports the mail as sent, not when it is queued
    new_attrs.remove("sentAt");
    let key = parsed.mail.key.clone();
    let mut ops = vec![json!({ "op": "update", "id": id, "types": { MAIL: new_attrs } })];
    let mut content = json!({ "op": "content", "id": id, "mediaType": "message/rfc822", "filename": "mail.eml" });
    if host.uploads() {
        content["upload"] = json!(host.put_upload(&eml, "message/rfc822", "mail.eml")?);
    } else {
        content["base64"] = json!(B64.encode(&eml));
    }
    ops.push(content);
    let has = |t: &str| view.get("texts").and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| x.as_str() == Some(t)));
    for (t, v) in [(TEXT_TXT, &parsed.mail.txt), (TEXT_MDPLAIN, &parsed.mail.mdplain)] {
        match v {
            Some(c) => ops.push(json!({ "op": "text", "id": id, "textType": t, "content": c })),
            // texts of an earlier message would describe a body that is no longer sent
            None if has(t) => ops.push(json!({ "op": "text", "id": id, "textType": t, "content": null })),
            None => {}
        }
    }
    host.order(&Value::Array(ops))?;
    Ok(json!({ "mail": id, "messageId": mid, "contentHash": key, "sendStatus": "queued" }))
}

/// `sent {id, status, error?, smtpResponse?, at?}`: what the sending drone reports. `sent` and
/// `failed` end the sending, `retry` keeps the mail queued. Written as carrier `system` after the
/// caller is found to have `write` at the queued mail (profile `dispatcher`). `at` is the time of
/// sending for `sent` (default now). Every report adds one to `sendAttempts`. `sent` and `failed`
/// clear `retryAfter`; `sent` also clears `sendError` and `smtpResponse` it does not give. Returns
/// `{mail, sendStatus, sendAttempts}`.
pub fn sent(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the queued mail")?;
    let status = str_param(params, "status");
    let status = match status.as_deref() {
        // `done` is the common word of drones for success and means `sent` here
        Some("sent" | "done") => "sent".to_string(),
        Some(s @ ("failed" | "retry")) => s.to_string(),
        _ => return Err(bad("status", "status must be sent (or done), failed or retry", "report sent, failed (giving up) or retry (trying again later)")),
    };
    let at = match str_param(params, "at") {
        None => host.now(),
        Some(s) => DateTime::parse_from_rfc3339(&s).map_err(|_| bad("at", "at is not an RFC 3339 time", "for example 2026-11-29T19:00:00Z"))?.with_timezone(&Utc),
    };
    let not_dispatcher = || error("mail.not_dispatcher", "the mail is not queued for you", json!({ "id": id, "hint": "report only mails taken from the filter readyToSend, as the sending drone" }));
    let view = host.get(&id).map_err(|_| not_dispatcher())?;
    let attrs = part(&view, MAIL).ok_or_else(|| error("mail.not_a_mail", "the object is not a mail", json!({ "id": id, "hint": "give the id of a mail:Mail" })))?;
    let current = attr_str(attrs, "sendStatus");
    if current.as_deref() != Some("queued") {
        return Err(error("mail.not_queued", "the mail is not queued for sending", json!({ "id": id, "sendStatus": current, "hint": "nothing to report: it was reported already or never queued" })));
    }
    if !host.may(&id, "write@mail:Mail")? {
        return Err(not_dispatcher());
    }
    let attempts = attrs.get("sendAttempts").and_then(Value::as_u64).unwrap_or(0) + 1;
    let mut a = Map::new();
    a.insert("sendAttempts".into(), json!(attempts));
    match status.as_str() {
        // a final report ends the wait; error and answer of an earlier try no longer apply after `sent`
        "sent" => {
            a.insert("sendStatus".into(), json!("sent"));
            a.insert("sentAt".into(), json!(stamp(at)));
            a.insert("retryAfter".into(), Value::Null);
            a.insert("sendError".into(), Value::Null);
            a.insert("smtpResponse".into(), Value::Null);
        }
        "failed" => {
            a.insert("sendStatus".into(), json!("failed"));
            a.insert("retryAfter".into(), Value::Null);
        }
        // retry: the mail stays queued and leaves `readyToSend` until the wait is over; the wait
        // counts from now, not from `at`, so a wrong clock of the drone cannot park the mail
        _ => {
            a.insert("retryAfter".into(), json!(stamp(host.now() + retry_wait(attempts))));
        }
    }
    if let Some(e) = params.get("error").and_then(Value::as_str).map(clean::line).filter(|s| !s.is_empty()) {
        a.insert("sendError".into(), json!(clean::cut_bytes(&e, 2000)));
    }
    if let Some(r) = params.get("smtpResponse").and_then(Value::as_str).map(clean::line).filter(|s| !s.is_empty()) {
        a.insert("smtpResponse".into(), json!(clean::cut_bytes(&r, 2000)));
    }
    let ops = json!([{ "op": "update", "id": id, "types": { MAIL: a } }]);
    // two drones holding the same mail (an expired lock) must not both count: the second report
    // finds the mail changed and fails with `version.changed`
    match view.get("_version").and_then(Value::as_i64) {
        Some(v) => host.order_as_system(&json!({ "ops": ops, "expectVersions": { &id: v } }))?,
        None => host.order_as_system(&ops)?,
    };
    let new_status = if status == "retry" { "queued" } else { status.as_str() };
    Ok(json!({ "mail": id, "sendStatus": new_status, "sendAttempts": attempts }))
}

/// `sendJob {id}`: what the sending drone needs for one queued mail: the message as stored
/// (`eml`, base64), the envelope recipients (`rcpt`: `recipients` as fixed by `send`, each once;
/// `to`, `cc` and `bcc` for mails queued without it), the mailbox to send from, `messageId`, and `copy` when the mailbox wants sent mails
/// stored in its IMAP sent folder. It reads only, in the caller's identity.
pub fn send_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the queued mail")?;
    let view = host.get(&id)?;
    let attrs = part(&view, MAIL).ok_or_else(|| error("mail.not_a_mail", "the object is not a mail", json!({ "id": id, "hint": "give the id of a mail:Mail" })))?;
    let current = attr_str(attrs, "sendStatus");
    if current.as_deref() != Some("queued") {
        return Err(error("mail.not_queued", "the mail is not queued for sending", json!({ "id": id, "sendStatus": current, "hint": "take mails from the filter readyToSend" })));
    }
    let mb = refs(&view, "mailbox").into_iter().next().ok_or_else(|| error("mail.no_sender", "the mail belongs to no mailbox", json!({ "id": id, "hint": "link the mail to the mailbox to send from" })))?;
    let (mb_attrs, _) = mailbox(host, &mb)?;
    // `send` fixes the envelope with the message; later edits of to/cc/bcc do not change who gets it
    let fixed = attr_list(attrs, "recipients");
    let rcpt = if fixed.is_empty() { envelope(&attr_list(attrs, "to"), &attr_list(attrs, "cc"), &attr_list(attrs, "bcc")) } else { envelope(&fixed, &[], &[]) };
    if rcpt.is_empty() {
        return Err(error("mail.no_recipient", "the mail has no recipient", json!({ "id": id, "hint": "report it as failed" })));
    }
    let eml = host.content(&id)?;
    let mut out = json!({ "eml": B64.encode(&eml), "rcpt": rcpt, "mailbox": mb, "messageId": attr_str(attrs, "messageId") });
    if mb_attrs.get("appendSent").and_then(Value::as_bool) == Some(true) {
        out["copy"] = json!({ "mailbox": mb, "append": true });
    }
    Ok(out)
}

/// The kernel's refusal to hand module code a content above its limit, as `mail.too_large`.
fn too_large(e: String) -> String {
    let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
    if kernel.get("error_id").and_then(Value::as_str) == Some("module.content_too_large") {
        error("mail.too_large", "an attachment is larger than module code can read", json!({ "limit": MAX_ORIGINAL, "hint": "send large files as links" }))
    } else {
        e
    }
}

/// Largest message `compose` builds, estimated while it reads the attachments.
const MAX_COMPOSE: usize = MAX_ORIGINAL;

/// `compose {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, inReplyTo?,
/// references?, attachments?}`:
/// a finished message from the mailbox's sender address, built like `send` does, without storing
/// anything. Attachments are `{document}` (an object with content the caller may read) or
/// `{upload, filename?, mediaType}` (an upload handle of the caller). Returns
/// `{eml, rcpt, from, messageId, contentHash}`.
pub fn compose(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mb = str_param(params, "mailbox").ok_or_else(|| bad("mailbox", "mailbox is required", "give the id of the mailbox to send from"))?;
    let (mb_attrs, _) = mailbox(host, &mb)?;
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let (to, cc, bcc) = (addresses(params, "to")?, addresses(params, "cc")?, addresses(params, "bcc")?);
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error("mail.no_recipient", "a message needs at least one recipient", json!({ "param": "to", "hint": "give to, cc or bcc" })));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error("mail.bad_params", "too many recipients", json!({ "param": "to", "limit": MAX_RECIPIENTS, "hint": "send one message per recipient" })));
    }
    let subject = params.get("subject").and_then(Value::as_str).map(clean::line).unwrap_or_default();
    let markdown = params.get("markdown").and_then(Value::as_str).map(clean::text).unwrap_or_default();
    let reply_to = addresses(params, "replyTo")?;
    let from_name = params.get("fromName").and_then(Value::as_str).map(clean::line).filter(|s| !s.trim().is_empty());
    let in_reply_to = str_param(params, "inReplyTo").map(|s| s.trim_matches(['<', '>']).to_string()).filter(|i| id_ok(i));
    let references: Vec<String> = match params.get("references") {
        None => Vec::new(),
        Some(v) => v.as_array().ok_or_else(|| bad("references", "references must be a list of message ids", "for example [\"m-1@example.org\"]"))?
            .iter().filter_map(Value::as_str).map(|r| clean::line(r).trim_matches(['<', '>']).to_string()).filter(|r| id_ok(r)).collect(),
    };
    let list = match params.get("attachments") {
        None => Vec::new(),
        Some(v) => v.as_array().cloned().ok_or_else(|| bad("attachments", "attachments must be a list", "give [{document}] or [{upload, filename, mediaType}]"))?,
    };
    if list.len() > MAX_ATTACHMENTS {
        return Err(error("mail.too_many_parts", "more attachments than one message takes", json!({ "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" })));
    }
    let mut files = Vec::new();
    let mut size = markdown.len();
    for (i, a) in list.iter().enumerate() {
        let doc = a.get("document").and_then(Value::as_str).filter(|s| !s.is_empty());
        let upload = a.get("upload").and_then(Value::as_str).filter(|s| !s.is_empty());
        let file = match (doc, upload) {
            (Some(d), None) => {
                // the caller must be able to read the attachment itself, not only the module
                if !host.may(d, "read")? {
                    return Err(error("mail.not_readable", "an attachment cannot be read", json!({ "document": d, "hint": "attach only objects you may read" })));
                }
                let view = host.get(d)?;
                let c = view.get("content").filter(|c| c.is_object()).ok_or_else(|| error("mail.no_content", "an attachment has no content", json!({ "document": d, "hint": "attach objects with a file" })))?;
                let name = a.get("filename").and_then(Value::as_str).or_else(|| c.get("filename").and_then(Value::as_str)).and_then(clean::filename).unwrap_or_else(|| format!("attachment-{}", i + 1));
                let media_type = c.get("mediaType").and_then(Value::as_str).unwrap_or("application/octet-stream").to_string();
                File { name, media_type, data: host.content(d).map_err(too_large)? }
            }
            (None, Some(u)) => {
                let media = a.get("mediaType").and_then(Value::as_str).map(clean::line).filter(|s| s.contains('/'))
                    .ok_or_else(|| bad("attachments", "an uploaded attachment needs mediaType", "for example {\"upload\": \"…\", \"filename\": \"offer.pdf\", \"mediaType\": \"application/pdf\"}"))?;
                let name = a.get("filename").and_then(Value::as_str).and_then(clean::filename).unwrap_or_else(|| format!("attachment-{}.{}", i + 1, clean::extension(&media)));
                let data = host.upload(u).map_err(too_large)?;
                File { name, media_type: media, data }
            }
            _ => return Err(bad("attachments", "every attachment needs either document or upload", "give {\"document\": \"<id>\"} or {\"upload\": \"…\", \"mediaType\": \"…\"}")),
        };
        size += file.data.len() / 3 * 4 + 200;
        if size > MAX_COMPOSE {
            return Err(error("mail.too_large", "the message would be larger than module code can write", json!({ "limit": MAX_COMPOSE, "hint": "send large files as links" })));
        }
        files.push(file);
    }
    let names = clean::unique(&files.iter().map(|f| f.name.clone()).collect::<Vec<_>>());
    for (f, n) in files.iter_mut().zip(names) {
        f.name = n;
    }
    let now = host.now();
    // Bcc stays out of the seed: a recipient who can read the mailbox knows everything else and
    // could test guessed Bcc addresses against the id. Each call is its own invocation, so the time
    // in nanoseconds keeps messages that differ only in Bcc apart.
    let seed = format!("{mb}|{}|{}|{}", to.iter().chain(&cc).cloned().collect::<Vec<_>>().join(","), subject, crate::hash::sha256_hex(markdown.as_bytes()));
    let mid = message_id(&seed, now, &from);
    let eml = build_eml(&Outgoing { from: &from, from_name: from_name.as_deref(), reply_to: &reply_to, to: &to, cc: &cc, subject: &subject, date: now, message_id: &mid, in_reply_to: in_reply_to.as_deref(), references: &references, body: &markdown, files: &files, bcc: &[], extra: &[] });
    if eml.len() > MAX_ORIGINAL {
        return Err(error("mail.too_large", "the message would be larger than module code can write", json!({ "limit": MAX_ORIGINAL, "size": eml.len(), "hint": "send large files as links" })));
    }
    let key = parse::parse(&eml, Some(now))?.mail.key;
    let rcpt = envelope(&to, &cc, &bcc);
    Ok(json!({ "eml": B64.encode(&eml), "rcpt": rcpt, "from": from, "messageId": mid, "contentHash": key }))
}
