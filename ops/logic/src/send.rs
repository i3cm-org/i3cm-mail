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
use crate::reply::{address_ok, id_ok};
use crate::{
    ATTACHMENT, Host, LETTERHEAD, LETTERHEAD_FILE, LINK_ATTACHMENT, LINK_LETTERHEAD,
    LINK_LETTERHEAD_EDITION, LINK_LETTERHEAD_SERIES, LINK_MAILBOX, MAIL, MAILBOX, TEXT_HTML,
    TEXT_MD, TEXT_TXT, clean, error,
};
use i3cm_text::compose::{self, Address, Body, Format, Images, Message};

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
pub(crate) const FOLDER_SENT: &str = "Sent";

pub(crate) fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub(crate) fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

pub(crate) fn str_param(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty())
}

pub(crate) fn id_param(params: &Value, hint: &str) -> Result<String, String> {
    str_param(params, "id").ok_or_else(|| bad("id", "id (the mail) is required", hint))
}

pub(crate) fn attr_str(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty())
}

pub(crate) fn attr_list(attrs: &Map<String, Value>, key: &str) -> Vec<String> {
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

pub(crate) fn refs(view: &Value, end: &str) -> Vec<String> {
    view.get("references")
        .and_then(|r| r.get(end))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Addresses of one parameter, each once: each must fit a header (`mail.bad_params` names the first
/// that does not).
pub(crate) fn addresses(params: &Value, key: &str) -> Result<Vec<String>, String> {
    let Some(v) = params.get(key) else {
        return Ok(Vec::new());
    };
    let list = v.as_array().ok_or_else(|| {
        bad(
            key,
            &format!("{key} must be a list of addresses"),
            "for example [\"anna@example.org\"]",
        )
    })?;
    let mut out: Vec<String> = Vec::new();
    for a in list {
        let a = a.as_str().map(clean::line).unwrap_or_default();
        if !address_ok(&a) {
            return Err(error(
                "mail.bad_params",
                "an address cannot be used",
                json!({ "param": key, "address": a, "hint": "give plain addresses such as anna@example.org, without names" }),
            ));
        }
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
            out.push(a);
        }
    }
    Ok(out)
}

/// The envelope recipients: `to`, `cc`, `bcc` that fit a header, each address once (compared
/// without case, as `recipients` of an import).
pub(crate) fn envelope(to: &[String], cc: &[String], bcc: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in to.iter().chain(cc).chain(bcc) {
        if address_ok(a) && !out.iter().any(|x| x.eq_ignore_ascii_case(a)) {
            out.push(a.clone());
        }
    }
    out
}

/// The address a mailbox sends from: `sendFrom`, else `smtpAccount` (the login), else `account`,
/// if it is an address.
pub(crate) fn sender_of(mailbox: &Map<String, Value>) -> Option<String> {
    attr_str(mailbox, "sendFrom")
        .or_else(|| attr_str(mailbox, "smtpAccount"))
        .or_else(|| attr_str(mailbox, "account"))
        .filter(|a| address_ok(a))
}

/// A mailbox the caller can read: its attributes and its room (read as the carrier, so that a
/// caller without an assignment in the room still finds it).
pub(crate) fn mailbox(host: &dyn Host, id: &str) -> Result<(Map<String, Value>, String), String> {
    let view = host.get(id).map_err(|_| {
        error(
            "mail.not_a_mailbox",
            "the mailbox cannot be read",
            json!({ "id": id, "hint": "give the id of a mailbox you can read" }),
        )
    })?;
    let attrs = part(&view, MAILBOX).cloned().ok_or_else(|| {
        error(
            "mail.not_a_mailbox",
            "the object is not a mailbox",
            json!({ "id": id, "hint": "give the id of a mail:Mailbox" }),
        )
    })?;
    let room = crate::work::mailbox_home(host, id, &view).ok_or_else(|| {
        error(
            "mail.not_a_mailbox",
            "the mailbox has no room",
            json!({ "id": id, "hint": "ask a mailbox administrator to link the mailbox to its room (linkMailboxRoom)" }),
        )
    })?;
    Ok((attrs, room))
}

pub(crate) fn no_sender(mailbox: &str) -> String {
    error(
        "mail.no_sender",
        "the mailbox has no address to send from",
        json!({ "id": mailbox, "hint": "set sendFrom of the mailbox to the address to send from" }),
    )
}

/// The marker of sending: whoever may create it at the room of a mailbox may send from it
/// (profile `sender`).
pub(crate) const SEND_RIGHT: &str = "create@mail:SendRight";

/// Whether the caller may send from a mailbox: `create@mail:SendRight` at its room (for a mailbox
/// of a mailbox connection, there or in `mail-private`), and with `create` also `create@mail:Mail`
/// there (a queued mail is a new mail of the mailbox).
pub(crate) fn may_send_from(host: &dyn Host, mailbox: &str, create: bool) -> Result<bool, String> {
    if create && !crate::work::may_create_at_mailbox(host, mailbox, "create@mail:Mail")? {
        return Ok(false);
    }
    crate::work::may_create_at_mailbox(host, mailbox, SEND_RIGHT)
}

/// The mailbox a mail is sent from: its reference `mailbox`, else `queueMailbox`; read as the
/// carrier when the caller's view names neither (the kernel hides a reference whose target the
/// caller cannot read). A mail that points to more than one mailbox, in the caller's view or the
/// carrier's (in the middle of an order), is refused: `mail.ambiguous_mailbox`.
pub(crate) fn mailbox_of_mail(
    host: &dyn Host,
    id: &str,
    view: &Value,
) -> Result<Option<String>, String> {
    let sys = host.get_as_system(id).ok();
    let of = |v: &Value| -> Result<Option<String>, String> {
        let mb = crate::freeze::one_ref(v, "mailbox")
            .map_err(|_| crate::freeze::ambiguous(id, "mailbox"))?;
        Ok(mb.or_else(|| part(v, MAIL).and_then(|a| attr_str(a, "queueMailbox"))))
    };
    if let Some(s) = &sys {
        of(s)?;
    }
    match of(view)? {
        Some(mb) => Ok(Some(mb)),
        None => sys.as_ref().map_or(Ok(None), of),
    }
}

/// `mail.not_sender` for a mail of no mailbox: nobody but the module sends it or takes it back.
pub(crate) fn no_mailbox(id: &str) -> String {
    error(
        "mail.not_sender",
        "the mail belongs to no mailbox to send from",
        json!({ "id": id, "mailbox": null, "hint": "link the mail to the mailbox to send from" }),
    )
}

/// `mail.not_sender`: the caller may not send from the mailbox.
pub(crate) fn not_sender(mailbox: &str) -> String {
    error(
        "mail.not_sender",
        "you may not send from this mailbox",
        json!({ "mailbox": mailbox, "hint": "ask for the profile sender at the room of the mailbox" }),
    )
}

/// `draft {mailbox, to?, cc?, bcc?, replyTo?, fromName?, subject?, markdown?, answering?, attachments?}`: a draft in the room
/// of the mailbox, in the caller's identity. Attachments are upload handles of the caller
/// (`[{upload, filename?, mediaType}]`); `answering` is the id of the mail answered, `replyTo` the addresses for `Reply-To`, `fromName` the sender's display name. Returns
/// `{mail, attachments}`.
pub fn draft(host: &dyn Host, params: &Value) -> Result<Value, String> {
    draft_with(host, params, Map::new())
}

/// `draft` with further attributes of the mail (`forward` adds `forwarded`).
pub(crate) fn draft_with(
    host: &dyn Host,
    params: &Value,
    more: Map<String, Value>,
) -> Result<Value, String> {
    let mb = str_param(params, "mailbox").ok_or_else(|| {
        bad(
            "mailbox",
            "mailbox is required",
            "give the id of the mailbox to send from",
        )
    })?;
    let (mb_attrs, room) = mailbox(host, &mb)?;
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let (to, cc, bcc) = (
        addresses(params, "to")?,
        addresses(params, "cc")?,
        addresses(params, "bcc")?,
    );
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error(
            "mail.no_recipient",
            "a draft needs at least one recipient",
            json!({ "param": "to", "hint": "give to, cc or bcc" }),
        ));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error(
            "mail.bad_params",
            "too many recipients",
            json!({ "param": "to", "limit": MAX_RECIPIENTS, "hint": "send to a list address instead" }),
        ));
    }
    let reply_to = addresses(params, "replyTo")?;
    let from_name = params
        .get("fromName")
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.trim().is_empty());
    let subject = params
        .get("subject")
        .and_then(Value::as_str)
        .map(clean::line)
        .unwrap_or_default();
    let markdown = params
        .get("markdown")
        .and_then(Value::as_str)
        .map(clean::text)
        .unwrap_or_default();
    let now = host.now();

    let mut a = Map::new();
    a.insert(
        "title".into(),
        json!(if subject.is_empty() {
            parse::NO_SUBJECT.to_string()
        } else {
            subject.clone()
        }),
    );
    a.insert("documentDate".into(), json!(parse::day(now)));
    if !subject.is_empty() {
        a.insert("subject".into(), json!(subject));
    }
    a.insert("from".into(), json!(from));
    a.insert(
        "sender".into(),
        json!(from_name.clone().unwrap_or_else(|| from.clone())),
    );
    for (k, v) in [
        ("to", &to),
        ("cc", &cc),
        ("bcc", &bcc),
        ("replyTo", &reply_to),
    ] {
        if !v.is_empty() {
            a.insert(k.into(), json!(v));
        }
    }
    a.insert("recipients".into(), json!(envelope(&to, &cc, &bcc)));
    a.insert("receivedAt".into(), json!(stamp(now)));
    a.insert("folder".into(), json!(FOLDER_DRAFTS));
    a.insert("sendStatus".into(), json!("draft"));
    // written here (the one value of the module's attributes a draft is created with: `checkMail`
    // lets it pass)
    a.extend(crate::direction::written_here());
    a.extend(more);
    if let Some(orig) = str_param(params, "answering") {
        let view = host.get(&orig)?;
        let o = part(&view, MAIL).ok_or_else(|| {
            error(
                "mail.not_a_mail",
                "answering is not a mail",
                json!({ "id": orig, "hint": "give the id of the mail:Mail answered" }),
            )
        })?;
        let mid = attr_str(o, "messageId").filter(|m| id_ok(m));
        let mut references: Vec<String> = attr_list(o, "references")
            .into_iter()
            .filter(|r| id_ok(r))
            .collect();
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
        Some(v) => v.as_array().cloned().ok_or_else(|| {
            bad(
                "attachments",
                "attachments must be a list",
                "give [{upload, filename, mediaType}]",
            )
        })?,
    };
    if files.len() > MAX_ATTACHMENTS {
        return Err(error(
            "mail.too_many_parts",
            "more attachments than one draft takes at once",
            json!({ "limit": MAX_ATTACHMENTS, "hint": "add further files to the attachments folder of the draft" }),
        ));
    }
    let mut names = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let upload = f
            .get("upload")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let media = f
            .get("mediaType")
            .and_then(Value::as_str)
            .map(clean::line)
            .filter(|s| s.contains('/'));
        let (Some(upload), Some(media)) = (upload, media) else {
            return Err(bad(
                "attachments",
                "every attachment needs upload and mediaType",
                "for example {\"upload\": \"…\", \"filename\": \"offer.pdf\", \"mediaType\": \"application/pdf\"}",
            ));
        };
        let name = f
            .get("filename")
            .and_then(Value::as_str)
            .and_then(clean::filename)
            .unwrap_or_else(|| format!("attachment-{}.{}", i + 1, clean::extension(&media)));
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
    let id = |r: &str| {
        created
            .get(r)
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| {
                error(
                    "mail.order_result",
                    "the kernel did not report a created object",
                    json!({ "ref": r, "hint": "report this to the operator of the instance" }),
                )
            })
    };
    Ok(
        json!({ "mail": id("m")?, "attachments": refs_out.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()? }),
    )
}

/// A file of an attachment for the message: name, media type (from the name when `None`) and bytes.
pub use i3cm_text::compose::Attachment as File;

/// A letterhead resolved for building: its name, the frame, and its files by the names the frame
/// uses for them; for a letterhead series of `tpl`, the edition it was built from.
pub struct Frame {
    pub name: String,
    pub letterhead: compose::Letterhead,
    pub assets: compose::Assets,
    pub edition: Option<String>,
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
    pub bcc: &'a [String],
    /// whether `Bcc` is written: only for a draft deposited in the mailbox (never for sending)
    pub write_bcc: bool,
    pub subject: &'a str,
    pub date: DateTime<Utc>,
    pub message_id: &'a str,
    pub in_reply_to: Option<&'a str>,
    pub references: &'a [String],
    /// the text as Markdown, taken literally (no placeholders)
    pub body: &'a str,
    pub files: &'a [File],
    /// further header lines `(name, value)`
    pub extra: &'a [(String, String)],
    /// the letterhead the body is put into
    pub frame: Option<&'a Frame>,
}

/// Headers the builder writes itself; a caller's header of that name is refused.
const OWN_HEADERS: [&str; 14] = [
    "from",
    "sender",
    "reply-to",
    "to",
    "cc",
    "bcc",
    "subject",
    "date",
    "message-id",
    "in-reply-to",
    "references",
    "mime-version",
    "return-path",
    "received",
];

/// Whether a further header can go into a message: a name of letters, digits and `-` (at most 76),
/// not one the builder writes itself (nor `Content-…`), a value of one line without control
/// characters, ASCII unless it is an `X-` header, without words too long to fold. `mail.bad_params`
/// naming the header otherwise.
pub(crate) fn check_header(name: &str, value: &str) -> Result<(), String> {
    let bad = |why: &str| {
        error(
            "mail.bad_params",
            &format!("header {name}: {why}"),
            json!({ "param": "headers", "header": name, "hint": "give a name of letters, digits and -, not one the module writes, with a value of one line" }),
        )
    };
    if name.is_empty()
        || name.len() > 76
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(bad("not a header name"));
    }
    let lower = name.to_ascii_lowercase();
    if OWN_HEADERS.contains(&lower.as_str()) || lower.starts_with("content-") {
        return Err(bad("written by the module itself"));
    }
    if value.chars().any(char::is_control) {
        return Err(bad("control character"));
    }
    if !value.is_ascii() && !lower.starts_with("x-") {
        return Err(bad("not ASCII"));
    }
    if value.split(' ').any(|w| w.len() > 900) || value.contains(&" ".repeat(100)) {
        return Err(bad("longer than a header line may be"));
    }
    Ok(())
}

/// A built message and the warnings of the builder (what it removed from the HTML, and the like).
pub struct Built {
    pub eml: Vec<u8>,
    pub warnings: Vec<String>,
}

/// A message id as the builder takes it: `left@right` of printable ASCII, at most 254 characters.
fn message_id_ok(id: &str) -> bool {
    id_ok(id) && id.len() <= 254 && id.contains('@') && !id.starts_with('@') && !id.ends_with('@')
}

/// An error of the builder: `mail.remote_image` for a remote reference while images are embedded
/// (with a letterhead), `mail.compose_failed` for anything else.
pub(crate) fn compose_error(e: compose::Error, embedding: bool) -> String {
    // an asset error names a remote reference only in its text; the kind narrows it to assets
    if embedding && e.kind == compose::ErrorKind::Asset && e.message.contains("remote reference") {
        return error(
            "mail.remote_image",
            &e.message,
            json!({ "hint": "with a letterhead, add the image as a file of the letterhead, or remove it" }),
        );
    }
    if e.kind == compose::ErrorKind::Asset && e.message.contains("is an SVG image") {
        let what = e.message.split(": ").next().unwrap_or("an image");
        return error(
            "mail.compose_failed",
            &format!("{what}: {}", crate::letterhead::SVG_UNSUPPORTED),
            json!({ "kind": "Asset", "hint": crate::letterhead::SVG_UNSUPPORTED }),
        );
    }
    error(
        "mail.compose_failed",
        &e.message,
        json!({ "kind": format!("{:?}", e.kind), "hint": "correct the text, the letterhead or the field named" }),
    )
}

/// The one place every message of the module is built: the Markdown body (with the letterhead, if
/// any) becomes the text and HTML parts, and those with the headers and files the message.
/// Addresses and ids that do not fit a header are left out, header values are cleaned. Without a
/// letterhead images stay links (an `<img>` then needs an absolute URL); with one they are
/// embedded from the letterhead's files, and a remote image is `mail.remote_image`. A body without
/// text and letterhead gives a plain text part as before.
pub fn build_message(m: &Outgoing<'_>) -> Result<Built, String> {
    let source = clean::text(m.body);
    let mut body = if source.trim().is_empty() && m.frame.is_none() {
        Body::new(Format::Txt, "")
    } else {
        Body::new(Format::Md, &source)
    };
    body.placeholders = false;
    let none = compose::Assets::default();
    let assets = match m.frame {
        Some(f) => {
            body.letterhead = Some(f.letterhead.clone());
            body.images = Images::Embed;
            &f.assets
        }
        None => {
            body.images = Images::Link;
            &none
        }
    };
    let embedding = m.frame.is_some();
    let parts =
        compose::render(&body, &Value::Null, assets).map_err(|e| compose_error(e, embedding))?;
    let rendered = Rendered {
        parts,
        files: m.files,
    };
    let eml = assemble(m, &rendered)?;
    Ok(Built {
        eml,
        warnings: rendered.parts.warnings,
    })
}

/// Parts made elsewhere (by `render`, or given to `sendRendered`) and the files to attach.
pub(crate) struct Rendered<'a> {
    pub parts: compose::Parts,
    pub files: &'a [File],
}

/// The message from its headers and rendered parts.
pub(crate) fn assemble(m: &Outgoing<'_>, r: &Rendered<'_>) -> Result<Vec<u8>, String> {
    let addrs = |l: &[String]| {
        l.iter()
            .map(|a| clean::line(a))
            .filter(|a| address_ok(a))
            .map(Address::new)
            .collect::<Vec<_>>()
    };
    let name = m
        .from_name
        .map(clean::line)
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    let from = match name {
        Some(n) => Address::named(n, m.from),
        None => Address::new(m.from),
    };
    let mut msg = Message::new(
        from,
        clean::line(m.subject),
        m.date.timestamp(),
        m.message_id,
    );
    msg.reply_to = addrs(m.reply_to);
    msg.to = addrs(m.to);
    msg.cc = addrs(m.cc);
    msg.bcc = addrs(m.bcc);
    msg.write_bcc = m.write_bcc;
    msg.in_reply_to = m.in_reply_to.map(clean::line).filter(|i| message_id_ok(i));
    msg.references = m
        .references
        .iter()
        .map(|r| clean::line(r))
        .filter(|r| message_id_ok(r))
        .collect();
    let mut headers = Vec::with_capacity(m.extra.len());
    for (n, v) in m.extra {
        let v = clean::line(v);
        check_header(n, &v)?;
        headers.push((n.clone(), v));
    }
    msg.headers = headers;
    compose::build(&msg, &r.parts, r.files).map_err(|e| compose_error(e, false))
}

/// A new Message-ID (without angle brackets): a hash of `id` (the mail's id; for `compose` the
/// mailbox, `to` and `cc`, subject and a hash of the body) and the time, at the domain of the sender.
pub fn message_id(id: &str, now: DateTime<Utc>, from: &str) -> String {
    let h = crate::hash::sha256_hex(
        format!("{id}|{}", now.to_rfc3339_opts(SecondsFormat::Nanos, true)).as_bytes(),
    );
    let domain = from
        .rsplit('@')
        .next()
        .filter(|d| !d.is_empty())
        .unwrap_or("i3cm.invalid");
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
    /// the letterhead of the draft, resolved
    pub frame: Option<Frame>,
}

impl Prepared {
    /// The message; with `with_bcc` the `Bcc` header is written (a draft for the mailbox).
    pub fn build(
        &self,
        now: DateTime<Utc>,
        mid: &str,
        with_bcc: bool,
        extra: &[(String, String)],
    ) -> Result<Built, String> {
        build_message(&Outgoing {
            from: &self.from,
            from_name: self.from_name.as_deref(),
            reply_to: &self.reply_to,
            to: &self.to,
            cc: &self.cc,
            bcc: &self.bcc,
            write_bcc: with_bcc,
            subject: &self.subject,
            date: now,
            message_id: mid,
            in_reply_to: self.in_reply_to.as_deref(),
            references: &self.references,
            body: &self.body,
            files: &self.files,
            extra,
            frame: self.frame.as_ref(),
        })
    }
}

fn bad_letterhead(id: &str, description: &str) -> String {
    error(
        "mail.bad_letterhead",
        description,
        json!({ "letterhead": id, "hint": "correct the letterhead: layout html with {{ content }}, files it names" }),
    )
}

/// Most files of one letterhead.
pub const MAX_LETTERHEAD_FILES: usize = 100;

/// The letterhead a draft points to, read in the caller's identity with its files: the series of
/// `tpl` it points to (`letterheadSeries`, built in the edition the mail was built in before, else
/// in the edition in force: `letterhead::series_frame`), else a letterhead of an earlier version
/// (`letterhead`, kept for the stock). `mail.bad_letterhead` when it cannot be read or its frame
/// is not usable.
pub(crate) fn letterhead_of(
    host: &dyn Host,
    mail: &str,
    view: &Value,
) -> Result<Option<Frame>, String> {
    if let Some(series) = refs(view, "letterheadSeries").into_iter().next() {
        let keep = refs(view, "letterheadEdition").into_iter().next();
        return crate::letterhead::series_frame(host, &series, keep.as_deref()).map(Some);
    }
    let id = match refs(view, "letterhead").into_iter().next() {
        Some(id) => id,
        None => {
            // the caller's view leaves out a letterhead it cannot read: never build without the frame
            let all = host.get_as_system(mail)?;
            if !refs(&all, "letterheadSeries").is_empty() {
                // nothing about a series the caller cannot read, not even its id
                return Err(crate::letterhead::unreadable(None));
            }
            if let Some(l) = refs(&all, "letterhead").into_iter().next() {
                return Err(bad_letterhead(
                    &l,
                    "the letterhead of the draft cannot be read",
                ));
            }
            // a mail built in a letterhead before (it failed) whose letterhead is gone: not without it
            if let Some(n) = part(view, MAIL).and_then(|a| attr_str(a, "letterheadName")) {
                return Err(error(
                    "mail.bad_letterhead",
                    "the letterhead the mail was built in no longer exists",
                    json!({ "letterheadName": n, "hint": "link another letterhead, or clear letterheadName to send without one" }),
                ));
            }
            return Ok(None);
        }
    };
    let lv = host
        .get(&id)
        .map_err(|_| bad_letterhead(&id, "the letterhead of the draft cannot be read"))?;
    let a = part(&lv, LETTERHEAD)
        .ok_or_else(|| bad_letterhead(&id, "the letterhead of the draft is not a letterhead"))?;
    let name = attr_str(a, "name").unwrap_or_default();
    let html = a.get("html").and_then(Value::as_str).unwrap_or_default();
    let txt = a
        .get("txt")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty());
    crate::letterhead::check_frame(html, txt).map_err(|e| bad_letterhead(&id, &e))?;
    let letterhead =
        compose::Letterhead::new(html, txt).map_err(|e| bad_letterhead(&id, &e.message))?;
    let files = refs(&lv, "files");
    let truncated = lv
        .get("referencesTruncated")
        .and_then(Value::as_array)
        .is_some_and(|t| t.iter().any(|x| x.as_str() == Some("files")));
    if truncated || files.len() > MAX_LETTERHEAD_FILES {
        return Err(bad_letterhead(
            &id,
            "the letterhead has more files than one message takes",
        ));
    }
    let mut assets = compose::Assets::default();
    let mut size = 0;
    for f in files {
        let fv = host
            .get(&f)
            .map_err(|_| bad_letterhead(&id, "a file of the letterhead cannot be read"))?;
        let Some(fa) = part(&fv, LETTERHEAD_FILE) else {
            continue;
        };
        let c = fv.get("content").filter(|c| c.is_object());
        let Some(n) = attr_str(fa, "name").or_else(|| {
            c.and_then(|c| c.get("filename"))
                .and_then(Value::as_str)
                .map(String::from)
        }) else {
            continue;
        };
        if c.is_none() {
            continue;
        }
        let media = c
            .and_then(|c| c.get("mediaType"))
            .and_then(Value::as_str)
            .map(String::from);
        if crate::letterhead::is_svg(&n, media.as_deref()) {
            return Err(bad_letterhead(
                &id,
                &format!("file {n}: {}", crate::letterhead::SVG_UNSUPPORTED),
            ));
        }
        if assets.get(&n).is_some() {
            return Err(bad_letterhead(
                &id,
                &format!(
                    "two files of the letterhead have the name {}",
                    compose::normalize_name(&n)
                ),
            ));
        }
        let data = host.content(&f).map_err(too_large)?;
        size += data.len();
        if size > MAX_ORIGINAL {
            return Err(error(
                "mail.too_large",
                "the files of the letterhead are larger than module code can write",
                json!({ "letterhead": id, "limit": MAX_ORIGINAL, "hint": "use smaller images" }),
            ));
        }
        assets.insert(n, data, media);
    }
    Ok(Some(Frame {
        name,
        letterhead,
        assets,
        edition: None,
    }))
}

/// Reads what the message of a draft is made of (mailbox and sender, recipients checked again,
/// subject, body, attachments), as `send` and `depositPreview` need it.
pub(crate) fn prepare(
    host: &dyn Host,
    id: &str,
    view: &Value,
    attrs: &Map<String, Value>,
) -> Result<Prepared, String> {
    let id = id.to_string();
    let mb = crate::freeze::one_ref(view, "mailbox")
        .map_err(|_| crate::freeze::ambiguous(&id, "mailbox"))?;
    let mb = mb.ok_or_else(|| {
        error(
            "mail.no_sender",
            "the draft belongs to no mailbox",
            json!({ "id": id, "hint": "link the draft to the mailbox to send from" }),
        )
    })?;
    let (mb_attrs, _) = mailbox(host, &mb)?;
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let doc = part(view, crate::DOCUMENT);
    let get = |k: &str| attr_str(attrs, k).or_else(|| doc.and_then(|d| attr_str(d, k)));
    let (to, cc, bcc) = (
        attr_list(attrs, "to"),
        attr_list(attrs, "cc"),
        attr_list(attrs, "bcc"),
    );
    // the attributes may have been edited since `draft`: check them as `draft` does
    for (k, list) in [("to", &to), ("cc", &cc), ("bcc", &bcc)] {
        if let Some(a) = list.iter().find(|a| !address_ok(a)) {
            return Err(error(
                "mail.bad_params",
                "a recipient is not a plain address",
                json!({ "id": id, "param": k, "address": a, "hint": "write addresses as name@example.org, without display names" }),
            ));
        }
    }
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error(
            "mail.no_recipient",
            "the draft has no recipient",
            json!({ "id": id, "hint": "set to, cc or bcc of the draft" }),
        ));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error(
            "mail.bad_params",
            "too many recipients",
            json!({ "id": id, "param": "to", "limit": MAX_RECIPIENTS, "hint": "send to a list address instead" }),
        ));
    }
    // the views show and edit the subject as `title`, so `title` is the subject of a draft; only
    // the placeholder of a draft without subject defers to `subject`
    let subject = match get("title") {
        Some(t) if t != parse::NO_SUBJECT => t,
        _ => get("subject").unwrap_or_default(),
    };
    // a draft without a text is sent with an empty body
    let has_md = view
        .get("texts")
        .and_then(Value::as_array)
        .is_some_and(|t| t.iter().any(|x| x.as_str() == Some(TEXT_MD)));
    let body = if has_md {
        host.text(&id, TEXT_MD)?
    } else {
        String::new()
    };
    if view
        .get("referencesTruncated")
        .and_then(Value::as_array)
        .is_some_and(|t| t.iter().any(|x| x.as_str() == Some("attachments")))
    {
        return Err(error(
            "mail.too_many_parts",
            "the draft has more attachments than one message takes",
            json!({ "id": id, "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" }),
        ));
    }
    let attachments = refs(view, "attachments");
    if attachments.len() > MAX_ATTACHMENTS {
        return Err(error(
            "mail.too_many_parts",
            "the draft has more attachments than one message takes",
            json!({ "id": id, "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" }),
        ));
    }
    let mut files = Vec::new();
    let mut size = body.len();
    for a in attachments {
        let av = host.get(&a)?;
        if part(&av, ATTACHMENT).is_none() {
            continue;
        }
        let c = av.get("content");
        let name = c
            .and_then(|c| c.get("filename"))
            .and_then(Value::as_str)
            .and_then(clean::filename)
            .unwrap_or_else(|| format!("attachment-{}", files.len() + 1));
        let media_type = c
            .and_then(|c| c.get("mediaType"))
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream")
            .to_string();
        let data = host.content(&a).map_err(too_large)?;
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
    let forwarded = attr_list(attrs, "forwarded");
    if files.len() + forwarded.len() > MAX_ATTACHMENTS {
        return Err(error(
            "mail.too_many_parts",
            "the draft has more attachments than one message takes",
            json!({ "id": id, "limit": MAX_ATTACHMENTS, "hint": "send fewer files, or links" }),
        ));
    }
    for f in forwarded {
        let file = forwarded_file(host, &f, files.len() + 1)?;
        size += file.data.len() / 3 * 4 + 200;
        if size > MAX_ORIGINAL {
            return Err(error(
                "mail.too_large",
                "the message would be larger than module code can write",
                json!({ "limit": MAX_ORIGINAL, "hint": "send large files as links" }),
            ));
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
    let frame = letterhead_of(host, &id, view)?;
    Ok(Prepared {
        from,
        from_name,
        reply_to,
        to,
        cc,
        bcc,
        subject,
        body,
        files,
        references,
        in_reply_to,
        frame,
    })
}

/// A forwarded object (`forwarded` of a draft) as a file, read in the caller's identity: a mail with
/// its original goes as a file `<subject>.eml` (`message/rfc822`: the builder writes it as a 7bit
/// message part when it fits, else as `application/octet-stream` in base64), any other document (an attachment of a mail, a document
/// of `dms`) with its file. `mail.forward_unreadable` when the caller cannot read it or it holds no
/// file.
fn forwarded_file(host: &dyn Host, id: &str, n: usize) -> Result<File, String> {
    let gone = || {
        error(
            "mail.forward_unreadable",
            "a forwarded object cannot be read",
            json!({ "forwarded": id, "hint": "remove it from forwarded of the draft, or ask for read access" }),
        )
    };
    let v = host.get(id).map_err(|_| gone())?;
    let doc = part(&v, crate::DOCUMENT);
    let c = v
        .get("content")
        .filter(|c| c.is_object())
        .ok_or_else(gone)?;
    let data = host.content(id).map_err(too_large)?;
    if part(&v, MAIL).is_some() {
        let title = doc
            .and_then(|d| attr_str(d, "title"))
            .or_else(|| part(&v, MAIL).and_then(|m| attr_str(m, "subject")));
        let name = title
            .and_then(|t| {
                clean::filename(&format!(
                    "{}.eml",
                    t.replace(['/', '\\'], "-").trim_end_matches(['.', ' '])
                ))
            })
            .unwrap_or_else(|| format!("forwarded-{n}.eml"));
        return Ok(File {
            name,
            media_type: Some("message/rfc822".into()),
            data,
        });
    }
    if doc.is_none() {
        return Err(gone());
    }
    let media_type = c
        .get("mediaType")
        .and_then(Value::as_str)
        .unwrap_or("application/octet-stream")
        .to_string();
    let name = c
        .get("filename")
        .and_then(Value::as_str)
        .and_then(clean::filename)
        .unwrap_or_else(|| format!("attachment-{n}.{}", clean::extension(&media_type)));
    Ok(File {
        name,
        media_type: Some(media_type),
        data,
    })
}

/// `send {id, resendIfUnclear?}`: builds the final message of a draft (or of a mail whose sending
/// failed or was withdrawn), stores it as the mail's content and places it for sending: as the
/// carrier it attaches the order `mail:SendOrder` (`since` now, `lane` the mailbox, `bulk` for a
/// mail of a campaign, `resendIfUnclear` as given) and the send log `mail:SendLog` (`placedBy` the
/// caller; the outcome of an earlier order cleared). `sendStatus` stays `draft` (a mail of earlier
/// versions that `failed` becomes `draft`, and the fields of the old queue go). The caller needs `write` at the mail and its document part
/// (asked with `may`, else `mail.not_a_mail`, as the deposit operations refuse a draft the caller
/// may not write) and, at the room of its mailbox, the right to create mails and the marker
/// `mail:SendRight` (profile `sender`; else `mail.not_sender`); the module then writes as its
/// carrier, since only the module queues. The mailing module's carrier (`create@mail:CampaignWrite`
/// at the room of the mailbox) places a prepared mail of its own campaign with `write` at the mail
/// alone: the campaign is checked instead (the caller its dispatcher, the mailing pointing to the
/// mailbox, not cancelled). A mailbox
/// whose channel is retired sends nothing (`mail.mailbox_retired`); a paused one still sends.
/// Any other `sendStatus`, a mail that carries an order already or was sent gives
/// `mail.not_a_draft`. The body is the `md` text (empty without one), the files are the attachments
/// of the mail. An order a sender attached directly (hook `placeSendOrder`) is filled in the same
/// way. Returns `{mail, messageId, contentHash, sendStatus: "queued", state: "waiting",
/// warnings}` (`sendStatus` names the state as earlier versions did).
pub fn send(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of a draft")?;
    let view = host.get(&id)?;
    let attrs = part(&view, MAIL).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": id, "hint": "give the id of a mail:Mail" }),
        )
    })?;
    let status = attr_str(attrs, "sendStatus");
    // the mail as the carrier reads it: its order and send log, which the caller may not read
    let sv = host.get_as_system(&id).unwrap_or_else(|_| view.clone());
    // an order attached directly by a sender has no `since` yet: the module fills it in now
    let placed =
        crate::order::order_of(&sv).is_some_and(|o| o.get("since").is_some_and(|s| !s.is_null()));
    if !matches!(status.as_deref(), Some("draft" | "failed"))
        || placed
        || crate::order::is_sent(&sv)
    {
        return Err(error(
            "mail.not_a_draft",
            "only a draft or a mail whose sending failed can be sent",
            json!({ "id": id, "sendStatus": status, "state": crate::order::sending_state(&sv), "hint": "make a new draft" }),
        ));
    }
    let resend_if_unclear = params.get("resendIfUnclear").and_then(Value::as_bool) == Some(true);
    let mb = mailbox_of_mail(host, &id, &view)?;
    // the mailing module's carrier places the prepared mails of its own campaigns: the campaign
    // check of `resend_rendered` (the caller is the mailing's dispatcher, the mailing points to the
    // mailbox and is not cancelled) stands in for the document's write and the sender's marker
    let carrier = campaign_carrier(host, &sv, attrs, mb.as_deref())?;
    // only the module puts a mail into `queued` (as the carrier), for a caller who may write it
    if !host.may(&id, "write@mail:Mail")? || (!carrier && !host.may(&id, "write@dms:Document")?) {
        // a protected room answers as the kernel would, `room.protected`
        return Err(crate::protect::or_refused(
            host,
            &id,
            "write@mail:Mail",
            error(
                "mail.not_a_mail",
                "the mail cannot be written",
                json!({ "id": id, "hint": "give the id of a draft you may write" }),
            ),
        ));
    }
    // asked at the room of the mailbox, not beside it (every room it lies in, its work room too):
    // creating mails there (a drafter may) and the marker of sending (a sender may); a mailbox
    // the caller cannot see is read as the carrier, and a mail of no mailbox is not sent
    let mb = mb.ok_or_else(|| no_mailbox(&id))?;
    if !carrier && !may_send_from(host, &mb, true)? {
        return Err(crate::protect::or_refused(
            host,
            &mb,
            SEND_RIGHT,
            not_sender(&mb),
        ));
    }
    // the carrier stands in for the sender only for a released campaign: a caller who is not the
    // mailing's dispatcher learns that first, before anything about the mailbox
    if carrier && let Some(c) = attr_str(attrs, "campaign") {
        crate::rendered::check_campaign(host, &c, &mb)?;
    }
    // the sending drone sends over the mailbox's SMTP server; without one nothing would go out
    // a retired mailbox sends nothing (a paused one still does)
    crate::channel::refuse_retired(host, &mb)?;
    let smtp = host
        .get_as_system(&mb)
        .ok()
        .and_then(|v| part(&v, MAILBOX).and_then(|a| attr_str(a, "smtpServer")));
    if smtp.is_none() {
        return Err(error(
            "mail.no_smtp",
            "the mailbox has no SMTP server",
            json!({ "id": id, "mailbox": mb, "hint": "set smtpServer of the mailbox, or put the draft into the drafts folder (depositPreview)" }),
        ));
    }
    // a draft queued for the drafts folder lies in the depositing drone's work room: it is not
    // sent meanwhile. A deposit still in preview or confirmed is deleted with the sending (it
    // would freeze with the sent mail); a deposited or failed one stays and freezes with it
    let mut stale_deposits: Vec<Value> = vec![];
    if let Ok(sv) = host.get_as_system(&id) {
        for d in refs(&sv, "deposit") {
            let st = host
                .get_as_system(&d)
                .ok()
                .and_then(|v| part(&v, crate::DEPOSIT).and_then(|a| attr_str(a, "depositStatus")));
            match st.as_deref() {
                Some("queued") => {
                    return Err(error(
                        "mail.deposit_queued",
                        "the draft is queued for the drafts folder",
                        json!({ "id": id, "deposit": d, "hint": "wait until the drone has deposited it, or delete the deposit" }),
                    ));
                }
                Some("preview" | "confirmed") => {
                    stale_deposits.push(json!({ "op": "delete", "id": d }))
                }
                _ => {}
            }
        }
    }
    // has an original: not built, sent as stored
    if crate::guard::has_original(&sv) {
        return resend_rendered(host, &id, &view, &sv, attrs, &mb, resend_if_unclear);
    }
    let p = prepare(host, &id, &view, attrs)?;
    let now = host.now();
    let mid = message_id(&id, now, &p.from);
    let built = p.build(now, &mid, false, &[])?;
    let eml = built.eml;
    if eml.len() > MAX_ORIGINAL {
        return Err(error(
            "mail.too_large",
            "the message would be larger than module code can write",
            json!({ "limit": MAX_ORIGINAL, "size": eml.len(), "hint": "send large files as links" }),
        ));
    }
    let (to, cc, bcc) = (&p.to, &p.cc, &p.bcc);

    // Read the message as an import would, so a later import of the sent copy finds the same key.
    let parsed = parse::parse(&eml, Some(now))?;
    let mut extra = Map::new();
    extra.insert("folder".into(), json!(FOLDER_SENT));
    extra.insert("sendStatus".into(), json!("draft"));
    // written here (also a draft of an earlier version that had no direction)
    extra.extend(crate::direction::written_here());
    if !bcc.is_empty() {
        extra.insert("bcc".into(), json!(bcc));
    }
    extra.insert("recipients".into(), json!(envelope(to, cc, bcc)));
    // a new message starts a new sending: what the queue of earlier versions wrote goes
    for k in OLD_QUEUE {
        if attrs.contains_key(k) {
            extra.insert(k.into(), Value::Null);
        }
    }
    // the letterhead the message was built with, by name (the reference goes once it is sent)
    extra.insert(
        "letterheadName".into(),
        p.frame
            .as_ref()
            .map(|f| json!(f.name))
            .unwrap_or(Value::Null),
    );
    let mut new_attrs = mail_attributes(&parsed.mail, &extra);
    // `sentAt` is set when the drone reports the mail as sent, not when it is queued
    new_attrs.remove("sentAt");
    let key = parsed.mail.key.clone();
    let mut ops = vec![json!({ "op": "update", "id": id, "types": { MAIL: new_attrs } })];
    ops.extend(stale_deposits);
    let mut content =
        json!({ "op": "content", "id": id, "mediaType": "message/rfc822", "filename": "mail.eml" });
    if host.uploads() {
        content["upload"] = json!(host.put_upload_as_system(&eml, "message/rfc822", "mail.eml")?);
    } else {
        content["base64"] = json!(B64.encode(&eml));
    }
    ops.push(content);
    let has = |t: &str| {
        view.get("texts")
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(t)))
    };
    for (t, v) in [(TEXT_TXT, &parsed.mail.txt), (TEXT_HTML, &parsed.mail.html)] {
        match v {
            Some(c) => ops.push(json!({ "op": "text", "id": id, "textType": t, "content": c })),
            // texts of an earlier message would describe a body that is no longer sent
            None if has(t) => {
                ops.push(json!({ "op": "text", "id": id, "textType": t, "content": null }))
            }
            None => {}
        }
    }
    // the edition of the letterhead series the message was built in; it stays with the mail
    let had = refs(&sv, "letterheadEdition");
    let edition = p.frame.as_ref().and_then(|f| f.edition.clone());
    if had.first() != edition.as_ref() {
        if !had.is_empty() {
            ops.push(json!({ "op": "unlink", "id": id, "end": "letterheadEdition", "reference": LINK_LETTERHEAD_EDITION }));
        }
        if let Some(e) = &edition {
            ops.push(
                json!({ "op": "link", "reference": LINK_LETTERHEAD_EDITION, "from": id, "to": e }),
            );
        }
    }
    ops.extend(crate::order::place_ops(
        host,
        &id,
        &sv,
        &mb,
        &stamp(now),
        resend_if_unclear,
    ));
    host.order_as_system(&Value::Array(ops))?;
    Ok(
        json!({ "mail": id, "messageId": mid, "contentHash": key, "sendStatus": "queued", "state": "waiting", "warnings": built.warnings }),
    )
}

/// Whether the caller places a prepared mail of a campaign as the mailing module's carrier: the
/// mail has its original (`has_original`: its message stored, never rebuilt) and is of a campaign, the caller holds
/// `create@mail:CampaignWrite` where the campaign check accepts it (`may_create_at_mailbox`: the
/// room of the mail's mailbox, or `mail-private` for a mailbox of a mailbox connection) and reads
/// the campaign as a mailing. Such a caller needs neither `write@dms:Document` at the mail nor the
/// marker of sending; the mail is then only queued again unchanged (`resend_rendered`), after its
/// campaign is checked.
fn campaign_carrier(
    host: &dyn Host,
    sv: &Value,
    attrs: &Map<String, Value>,
    mb: Option<&str>,
) -> Result<bool, String> {
    if !crate::guard::has_original(sv) {
        return Ok(false);
    }
    let (Some(c), Some(mb)) = (attr_str(attrs, "campaign"), mb) else {
        return Ok(false);
    };
    Ok(
        crate::work::may_create_at_mailbox(host, mb, crate::guard::CAMPAIGN_WRITE)?
            && host
                .get(&c)
                .ok()
                .is_some_and(|v| part(&v, crate::rendered::MAILING).is_some()),
    )
}

/// The fields of the queue of earlier versions (before `mail:SendOrder`): a mail placed for
/// sending loses them.
pub const OLD_QUEUE: [&str; 7] = [
    "queuedAt",
    "retryAfter",
    "sendAttempts",
    "sendError",
    "smtpResponse",
    "inWindow",
    "queueMailbox",
];

/// `send` of a mail queued by `sendRendered` whose sending failed: the stored message is queued
/// again unchanged (never rebuilt), after the campaign it belongs to is checked again (its mailing
/// released, its `mail:Campaign` not cancelled; of a paused one the mail waits outside the window).
fn resend_rendered(
    host: &dyn Host,
    id: &str,
    view: &Value,
    sv: &Value,
    attrs: &Map<String, Value>,
    mb: &str,
    resend_if_unclear: bool,
) -> Result<Value, String> {
    if let Some(c) = attr_str(attrs, "campaign") {
        crate::rendered::check_campaign(host, &c, mb)?;
        // a cancelled campaign takes nothing more; a paused one does, and its orders wait
        if crate::campaign::find_campaign(host, &c, mb)?.is_some_and(|k| k.cancelled) {
            return Err(crate::campaign::cancelled_error(&c, mb));
        }
    }
    if view.get("content").is_none_or(|c| !c.is_object()) {
        return Err(error(
            "mail.no_content",
            "the mail holds no message to send again",
            json!({ "final": true, "id": id, "hint": "send the item again with sendRendered" }),
        ));
    }
    let now = host.now();
    let mut a = Map::new();
    a.insert("sendStatus".into(), json!("draft"));
    // a mail without a folder (a finished original given to `compose`) gets `Sent` once it is sent
    if attr_str(attrs, "folder").is_some() {
        a.insert("folder".into(), json!(FOLDER_SENT));
    }
    // the mails of a mailing keep `queueMailbox`: the campaign operations find them by it
    for k in OLD_QUEUE.iter().filter(|k| **k != "queueMailbox") {
        if attrs.contains_key(*k) {
            a.insert((*k).into(), Value::Null);
        }
    }
    let mut ops = vec![json!({ "op": "update", "id": id, "types": { MAIL: a } })];
    ops.extend(crate::order::place_ops(
        host,
        id,
        sv,
        mb,
        &stamp(now),
        resend_if_unclear,
    ));
    host.order_as_system(&Value::Array(ops))?;
    Ok(
        json!({ "mail": id, "messageId": attr_str(attrs, "messageId"), "contentHash": attr_str(attrs, "contentHash").or_else(|| part(view, crate::DOCUMENT).and_then(|d| attr_str(d, "contentHash"))), "sendStatus": "queued", "state": "waiting", "warnings": [] }),
    )
}

/// The refusal of `sendJob` for a mail of a paused campaign, as the drone reports it back.
const PAUSED_ID: &str = "mail.campaign_paused";

/// `sent {id, status, error?, errorId?, smtpResponse?, at?}`: what the sending drone reports. `sent` and
/// `failed` end the sending, `retry` keeps the mail queued. Written as carrier `system` after the
/// caller is found to have `write` at the queued mail (profile `dispatcher`). `at` is the time of
/// sending for `sent` (default now). Every report adds one to `sendAttempts`, except a `retry`
/// with `errorId: "mail.campaign_paused"` (what `sendJob` answered; or an `error` starting with
/// it) while the mail's campaign is paused: that is no try, so `sendAttempts` stays, `retryAfter` is one minute ahead without
/// escalating, and `sendError` is not written. `sent` and `failed` clear `retryAfter`; `sent` also
/// clears `sendError` and `smtpResponse` it does not give. Returns `{mail, sendStatus,
/// sendAttempts}`.
pub fn sent(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the queued mail")?;
    let status = str_param(params, "status");
    let status = match status.as_deref() {
        // `done` is the common word of drones for success and means `sent` here
        Some("sent" | "done") => "sent".to_string(),
        Some(s @ ("failed" | "retry")) => s.to_string(),
        _ => {
            return Err(bad(
                "status",
                "status must be sent (or done), failed or retry",
                "report sent, failed (giving up) or retry (trying again later)",
            ));
        }
    };
    let at = match str_param(params, "at") {
        None => host.now(),
        Some(s) => DateTime::parse_from_rfc3339(&s)
            .map_err(|_| {
                bad(
                    "at",
                    "at is not an RFC 3339 time",
                    "for example 2026-11-29T19:00:00Z",
                )
            })?
            .with_timezone(&Utc),
    };
    let not_dispatcher = || {
        error(
            "mail.not_dispatcher",
            "the mail is not queued for you",
            json!({ "id": id, "hint": "report only mails taken from the filter readyToSend, as the sending drone" }),
        )
    };
    let view = host.get(&id).map_err(|_| not_dispatcher())?;
    let attrs = part(&view, MAIL).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": id, "hint": "give the id of a mail:Mail" }),
        )
    })?;
    let current = attr_str(attrs, "sendStatus");
    // a mail cancelled while the drone held it: only that it went out is recorded (it did); a
    // failure or retry of it is not, it stays cancelled
    // only one that was in the window when cancelled (or queued before the window) can have been
    // handed to the drone
    let went_out_cancelled = current.as_deref() == Some("cancelled")
        && status == "sent"
        && attrs.get("inWindow").and_then(Value::as_bool) != Some(false);
    if current.as_deref() != Some("queued") && !went_out_cancelled {
        return Err(error(
            "mail.not_queued",
            "the mail is not queued for sending",
            json!({ "id": id, "sendStatus": current, "hint": "nothing to report: it was reported already, cancelled or never queued" }),
        ));
    }
    // the sending drone reports on mails in its work room (`reportable`: queued in the window, or
    // cancelled from it); a report on a mail that left it comes late
    match crate::work::report(host, &id, crate::work::WORK_SMTP)? {
        crate::work::Report::Ok => {}
        crate::work::Report::NotWaiting => {
            return Err(crate::work::not_waiting(&id, crate::work::WORK_SMTP));
        }
        crate::work::Report::Denied => return Err(not_dispatcher()),
    }
    let mb = refs(&view, "mailbox")
        .into_iter()
        .next()
        .or_else(|| attr_str(attrs, "queueMailbox"));
    // a mail `sendJob` refused because its campaign is paused was not tried: its retry neither
    // counts nor escalates the wait (checked against the campaign, not taken from the drone)
    // the drone names the refusal in `errorId` and starts `error` with it ("<id>: <text>")
    let paused_id = params.get("errorId").and_then(Value::as_str) == Some(PAUSED_ID)
        || params
            .get("error")
            .and_then(Value::as_str)
            .is_some_and(|e| e.trim_start().starts_with(PAUSED_ID));
    let paused_retry = status == "retry"
        && paused_id
        && match (attr_str(attrs, "campaign"), &mb) {
            (Some(c), Some(m)) => {
                crate::campaign::find_campaign(host, &c, m)?.is_some_and(|k| k.paused)
            }
            _ => false,
        };
    let attempts = attrs
        .get("sendAttempts")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        + u64::from(!paused_retry);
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
            let wait = if paused_retry {
                retry_wait(1)
            } else {
                retry_wait(attempts)
            };
            a.insert("retryAfter".into(), json!(stamp(host.now() + wait)));
        }
    }
    if let Some(e) = params
        .get("error")
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty() && !paused_retry)
    {
        a.insert("sendError".into(), json!(clean::cut_bytes(&e, 2000)));
    }
    if let Some(r) = params
        .get("smtpResponse")
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty())
    {
        a.insert("smtpResponse".into(), json!(clean::cut_bytes(&r, 2000)));
    }
    // every report takes the mail out of the send window; the oldest waiting mails of its mailbox
    // (a retried one among them) take the free places
    let mut promoted = Vec::new();
    if let Some(mb) = &mb {
        // every report takes the mail out of the window; a retried one goes to the back of the
        // queue, so an unreachable domain rotates instead of holding places
        a.insert("inWindow".into(), json!(false));
        if status == "retry" {
            a.insert("queuedAt".into(), json!(stamp(host.now())));
        }
        a.insert("queueMailbox".into(), json!(mb));
        // a retried mail takes part as the newest of the queue: after the waiting mails, it takes
        // a place still free (in a quiet mailbox at once) and waits for retryAfter in the filter,
        // as long as fewer than half the window is parked so
        // a mail of a campaign that does not move on (paused, cancelled) waits outside, as in a
        // fill, and asks for no place
        let moves_on = attr_str(attrs, "campaign")
            .is_none_or(|c| crate::window::campaign_moves_on(host, &c, mb));
        let retry = usize::from(status == "retry" && moves_on);
        let f = crate::window::fill(
            host,
            mb,
            crate::window::size_of(host, mb),
            &[id.as_str()],
            retry,
            None,
        )?;
        if retry == 1 && f.entering == 1 && f.may_park && moves_on {
            a.insert("inWindow".into(), json!(true));
        }
        promoted = f.promoted;
    }
    let mut list = vec![json!({ "op": "update", "id": id, "types": { MAIL: a } })];
    list.extend(promoted);
    let mut warnings: Vec<Value> = vec![];
    if status == "sent" {
        let (ops, w) = settle_sent_ops(host, &id)?;
        list.extend(ops);
        warnings = w;
    }
    let ops = Value::Array(list);
    // two drones holding the same mail (an expired lock) must not both count: the second report
    // finds the mail changed and fails with `version.changed`
    match view.get("_version").and_then(Value::as_i64) {
        Some(v) => host.order_as_system(&json!({ "ops": ops, "expectVersions": { &id: v } }))?,
        None => host.order_as_system(&ops)?,
    };
    let new_status = if status == "retry" {
        "queued"
    } else {
        status.as_str()
    };
    let mut out = json!({ "mail": id, "sendStatus": new_status, "sendAttempts": attempts });
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// What every mail reported sent gets, as the carrier, in the order of the report: the link to
/// its letterhead ends (the mail keeps the name in `letterheadName`), and its archive order is
/// attached when its archive PDF is wanted (`inbox::archive_wanted`). The mail stays open until
/// its send log is closed and its archive PDF is made (filter `readyToFreeze`). Returns the
/// operations and the warnings (`mail.cannot_freeze` where the carrier may not freeze the mail).
pub(crate) fn settle_sent_ops(
    host: &dyn Host,
    id: &str,
) -> Result<(Vec<Value>, Vec<Value>), String> {
    let mut list = vec![];
    let sv = host.get_as_system(id)?;
    // a mail stored without a folder (a finished original given to `compose`) lies in `Sent` now
    if part(&sv, MAIL).is_some_and(|a| attr_str(a, "folder").is_none()) {
        list.push(
            json!({ "op": "update", "id": id, "types": { MAIL: { "folder": FOLDER_SENT } } }),
        );
    }
    if !refs(&sv, "letterhead").is_empty() {
        list.push(
            json!({ "op": "unlink", "id": id, "end": "letterhead", "reference": LINK_LETTERHEAD }),
        );
    }
    if !refs(&sv, "letterheadSeries").is_empty() {
        list.push(
            json!({ "op": "unlink", "id": id, "end": "letterheadSeries", "reference": LINK_LETTERHEAD_SERIES }),
        );
    }
    if crate::inbox::archive_wanted(&sv) {
        list.push(crate::inbox::order_op(
            host,
            id,
            crate::inbox::ARCHIVE_ORDER,
        ));
    }
    // the report is recorded either way; a mail the carrier may not freeze stays open for good.
    // Asked on the mail's own type: the order still attached here (never frozen) is detached in
    // the same order, so asking on the whole object would always answer no
    let mut warnings = vec![];
    if !host.may_as_system(id, crate::freeze::FREEZE_MAIL)? {
        warnings.push(crate::freeze::freeze_warning(id));
    }
    Ok((list, warnings))
}

/// The note at a TNEF attachment of a sent mail: it is not unpacked.
pub const SENT_TNEF_NOTE: &str = "sent mail";

/// `cancelSend {id}`: the same as `withdrawSending`, kept for callers of earlier versions.
pub fn cancel_send(host: &dyn Host, params: &Value) -> Result<Value, String> {
    crate::order::withdraw_sending(host, params)
}

/// `cancelSend` of a mail of earlier versions that is `queued` (no `mail:SendOrder` yet): taken out
/// of the queue as before, for a caller who may write it (a queued mail is fixed otherwise) and may
/// send from its mailbox (`mail:SendRight` at its room, else `mail.not_sender`): as the carrier it
/// becomes `failed` with the error `cancelSend`, leaves the send window (the oldest waiting mails
/// of its mailbox take the free place) and the work room of the sending drone. A mail the drone
/// sends already still goes out; its report then comes late (`mail.not_waiting`).
/// `mail.not_queued` for a mail that is not queued.
pub(crate) fn cancel_send_stock(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the queued mail")?;
    let view = host.get(&id).map_err(|_| {
        error(
            "mail.not_a_mail",
            "the mail cannot be read",
            json!({ "id": id, "hint": "give the id of a queued mail you may write" }),
        )
    })?;
    let attrs = part(&view, MAIL).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": id, "hint": "give the id of a mail:Mail" }),
        )
    })?;
    if !host.may(&id, "write@mail:Mail")? {
        return Err(crate::protect::or_refused(
            host,
            &id,
            "write@mail:Mail",
            error(
                "mail.not_a_mail",
                "the mail cannot be written",
                json!({ "id": id, "hint": "give the id of a queued mail you may write" }),
            ),
        ));
    }
    let current = attr_str(attrs, "sendStatus");
    if current.as_deref() != Some("queued") {
        return Err(error(
            "mail.not_queued",
            "the mail is not queued for sending",
            json!({ "id": id, "sendStatus": current, "hint": "nothing to cancel" }),
        ));
    }
    // taking a mail back is sending too: a drafter who may write it may not; a mailbox the caller
    // cannot see is read as the carrier, and a mail of no mailbox is taken back by nobody but the
    // module
    let mb = mailbox_of_mail(host, &id, &view)?.ok_or_else(|| no_mailbox(&id))?;
    if !may_send_from(host, &mb, false)? {
        return Err(not_sender(&mb));
    }
    let mut a = Map::new();
    a.insert("sendStatus".into(), json!("failed"));
    a.insert("sendError".into(), json!("cancelSend"));
    a.insert("retryAfter".into(), Value::Null);
    a.insert("inWindow".into(), json!(false));
    let mut list = vec![];
    let f = crate::window::fill(
        host,
        &mb,
        crate::window::size_of(host, &mb),
        &[id.as_str()],
        0,
        None,
    )?;
    list.extend(f.promoted);
    list.insert(0, json!({ "op": "update", "id": id, "types": { MAIL: a } }));
    let ops = Value::Array(list);
    match view.get("_version").and_then(Value::as_i64) {
        Some(v) => host.order_as_system(&json!({ "ops": ops, "expectVersions": { &id: v } }))?,
        None => host.order_as_system(&ops)?,
    };
    Ok(json!({ "mail": id, "sendStatus": "failed" }))
}

/// Mails per minute a mailbox sends when it names no `sendRate`.
pub const DEFAULT_SEND_RATE: i64 = 30;

/// The kernel's refusal to hand module code a content above its limit, as `mail.too_large`.
pub(crate) fn too_large(e: String) -> String {
    let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
    if kernel.get("error_id").and_then(Value::as_str) == Some("module.content_too_large") {
        error(
            "mail.too_large",
            "an attachment is larger than module code can read",
            json!({ "limit": MAX_ORIGINAL, "hint": "send large files as links" }),
        )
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
/// `{eml, rcpt, from, messageId, contentHash}`. With `original` it builds nothing and stores the
/// finished message given (`original::compose_original`).
pub fn compose(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("original").is_some_and(|o| !o.is_null()) {
        return crate::original::compose_original(host, params);
    }
    let mb = str_param(params, "mailbox").ok_or_else(|| {
        bad(
            "mailbox",
            "mailbox is required",
            "give the id of the mailbox to send from",
        )
    })?;
    let (mb_attrs, _) = mailbox(host, &mb)?;
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let (to, cc, bcc) = (
        addresses(params, "to")?,
        addresses(params, "cc")?,
        addresses(params, "bcc")?,
    );
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error(
            "mail.no_recipient",
            "a message needs at least one recipient",
            json!({ "param": "to", "hint": "give to, cc or bcc" }),
        ));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error(
            "mail.bad_params",
            "too many recipients",
            json!({ "param": "to", "limit": MAX_RECIPIENTS, "hint": "send one message per recipient" }),
        ));
    }
    let subject = params
        .get("subject")
        .and_then(Value::as_str)
        .map(clean::line)
        .unwrap_or_default();
    let markdown = params
        .get("markdown")
        .and_then(Value::as_str)
        .map(clean::text)
        .unwrap_or_default();
    let reply_to = addresses(params, "replyTo")?;
    let from_name = params
        .get("fromName")
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.trim().is_empty());
    let in_reply_to = str_param(params, "inReplyTo")
        .map(|s| s.trim_matches(['<', '>']).to_string())
        .filter(|i| id_ok(i));
    let references: Vec<String> = match params.get("references") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .ok_or_else(|| {
                bad(
                    "references",
                    "references must be a list of message ids",
                    "for example [\"m-1@example.org\"]",
                )
            })?
            .iter()
            .filter_map(Value::as_str)
            .map(|r| clean::line(r).trim_matches(['<', '>']).to_string())
            .filter(|r| id_ok(r))
            .collect(),
    };
    let list = match params.get("attachments") {
        None => Vec::new(),
        Some(v) => v.as_array().cloned().ok_or_else(|| {
            bad(
                "attachments",
                "attachments must be a list",
                "give [{document}] or [{upload, filename, mediaType}]",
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
    let mut size = markdown.len();
    for (i, a) in list.iter().enumerate() {
        let doc = a
            .get("document")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let upload = a
            .get("upload")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let file = match (doc, upload) {
            (Some(d), None) => {
                // the caller must be able to read the attachment itself, not only the module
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
                let name = a
                    .get("filename")
                    .and_then(Value::as_str)
                    .or_else(|| c.get("filename").and_then(Value::as_str))
                    .and_then(clean::filename)
                    .unwrap_or_else(|| format!("attachment-{}", i + 1));
                let media_type = c
                    .get("mediaType")
                    .and_then(Value::as_str)
                    .unwrap_or("application/octet-stream")
                    .to_string();
                File {
                    name,
                    media_type: Some(media_type),
                    data: host.content(d).map_err(too_large)?,
                }
            }
            (None, Some(u)) => {
                let media = a.get("mediaType").and_then(Value::as_str).map(clean::line).filter(|s| s.contains('/'))
                    .ok_or_else(|| bad("attachments", "an uploaded attachment needs mediaType", "for example {\"upload\": \"…\", \"filename\": \"offer.pdf\", \"mediaType\": \"application/pdf\"}"))?;
                let name = a
                    .get("filename")
                    .and_then(Value::as_str)
                    .and_then(clean::filename)
                    .unwrap_or_else(|| {
                        format!("attachment-{}.{}", i + 1, clean::extension(&media))
                    });
                let data = host.upload(u).map_err(too_large)?;
                File {
                    name,
                    media_type: Some(media),
                    data,
                }
            }
            _ => {
                return Err(bad(
                    "attachments",
                    "every attachment needs either document or upload",
                    "give {\"document\": \"<id>\"} or {\"upload\": \"…\", \"mediaType\": \"…\"}",
                ));
            }
        };
        size += file.data.len() / 3 * 4 + 200;
        if size > MAX_COMPOSE {
            return Err(error(
                "mail.too_large",
                "the message would be larger than module code can write",
                json!({ "limit": MAX_COMPOSE, "hint": "send large files as links" }),
            ));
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
    let seed = format!(
        "{mb}|{}|{}|{}",
        to.iter().chain(&cc).cloned().collect::<Vec<_>>().join(","),
        subject,
        crate::hash::sha256_hex(markdown.as_bytes())
    );
    let mid = message_id(&seed, now, &from);
    let eml = build_message(&Outgoing {
        from: &from,
        from_name: from_name.as_deref(),
        reply_to: &reply_to,
        to: &to,
        cc: &cc,
        bcc: &bcc,
        write_bcc: false,
        subject: &subject,
        date: now,
        message_id: &mid,
        in_reply_to: in_reply_to.as_deref(),
        references: &references,
        body: &markdown,
        files: &files,
        extra: &[],
        frame: None,
    })?
    .eml;
    if eml.len() > MAX_ORIGINAL {
        return Err(error(
            "mail.too_large",
            "the message would be larger than module code can write",
            json!({ "limit": MAX_ORIGINAL, "size": eml.len(), "hint": "send large files as links" }),
        ));
    }
    let key = parse::parse(&eml, Some(now))?.mail.key;
    let rcpt = envelope(&to, &cc, &bcc);
    Ok(
        json!({ "eml": B64.encode(&eml), "rcpt": rcpt, "from": from, "messageId": mid, "contentHash": key }),
    )
}
