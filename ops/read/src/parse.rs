//! Reading a message: header data, bodies, attachments and nested messages, with the limits and
//! cleaning that untrusted input needs. Nothing here talks to the kernel.

use std::borrow::Cow;
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use mail_parser::{
    Address, AddressList, MessageParser, MessagePart, MessageRef, PartId, PartKind, PartRole,
};
use serde_json::json;

use crate::{clean, error, hash, html};

/// Most objects (attachments, inline parts and nested mails over all levels) one import creates.
pub const MAX_OBJECTS: usize = 100;
/// Most nested mails one import creates.
pub const MAX_EMBEDDED: usize = 20;
/// Deepest nested mail stored as a mail; deeper ones stay attachments.
pub const MAX_LEVEL: usize = 3;

/// The limits of one reading: most objects (attachments, inline parts and nested mails over all
/// levels), most nested mails, and the deepest nested mail stored as a mail (deeper ones stay
/// attachments). The module reads with [`Limits::MODULE`]; a reader outside it may allow more
/// objects and nested mails. A different `level` changes which nested mails become mails, and with
/// it the key: keep it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub objects: usize,
    pub embedded: usize,
    pub level: usize,
}

impl Limits {
    /// The limits of the mail module.
    pub const MODULE: Limits = Limits {
        objects: MAX_OBJECTS,
        embedded: MAX_EMBEDDED,
        level: MAX_LEVEL,
    };

    /// The limits of the cutting drone, which cuts mails beyond the module's limits: more objects
    /// and nested mails, the same `level` (so the same nested mails become mails).
    pub const CUT: Limits = Limits {
        objects: 10_000,
        embedded: 1_000,
        level: MAX_LEVEL,
    };

    /// Nesting depth the parser follows (multiparts and nested messages count); deeper nested
    /// mails than `level` are cut by `read`, this only bounds the parser.
    fn parser_depth(&self) -> usize {
        4 * (self.level + 2)
    }

    /// Parts the parser splits; a message reaching this many is refused (bodies and containers
    /// count too, so it is well above `objects`).
    fn parser_parts(&self) -> usize {
        self.objects.saturating_mul(4)
    }
}

/// Subject used as title when the message has none.
pub const NO_SUBJECT: &str = "(no subject)";

/// A part that is not a body.
#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    /// Cleaned file name, unique within its mail; also the title.
    pub name: String,
    pub media_type: String,
    pub data: Vec<u8>,
    pub content_id: Option<String>,
    pub inline: bool,
    /// MIME path in IMAP style (`1`, `2.1`), as the importer names large parts.
    pub path: String,
    /// A part uploaded by the importer: its upload handle, decoded size and SHA-256 (hex); `data` is
    /// then the empty body of the stripped copy.
    pub external: Option<External>,
}

/// A large part the importer uploaded separately (`parts` of `import`).
#[derive(Debug, Clone, PartialEq)]
pub struct External {
    pub upload: String,
    pub size: u64,
    pub sha256: String,
}

impl Attachment {
    /// Size and SHA-256 (hex) of the part as it enters the duplicate key and `contentHash`.
    pub fn size_and_hash(&self) -> (u64, String) {
        match &self.external {
            Some(e) => (e.size, e.sha256.clone()),
            None => (hash::len(&self.data), hash::sha256_hex(&self.data)),
        }
    }
}

/// A warning for the caller; the import still succeeds.
#[derive(Debug, Clone, PartialEq)]
pub struct Warning {
    pub id: &'static str,
    pub detail: String,
}

/// Header data of one mail, cleaned.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Header {
    pub subject: Option<String>,
    pub from: Option<String>,
    pub from_name: Option<String>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub reply_to: Vec<String>,
    pub sent_at: Option<DateTime<Utc>>,
    pub date_as_written: Option<String>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub content_type: Option<String>,
    /// The addresses of the `Delivered-To` headers (the mailboxes the message was delivered to);
    /// not stored, read for the direction of the mail.
    pub delivered_to: Vec<String>,
}

impl Header {
    /// Title of the mail as a document.
    pub fn title(&self) -> String {
        self.subject
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| NO_SUBJECT.to_string())
    }

    /// `sender` of the document: the display name, else the address.
    pub fn sender(&self) -> Option<String> {
        self.from_name
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| self.from.clone())
    }

    /// `to`, `cc` and `bcc` without duplicates (case-insensitive), in this order.
    pub fn recipients(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for a in self.to.iter().chain(&self.cc).chain(&self.bcc) {
            if !out.iter().any(|r| r.eq_ignore_ascii_case(a)) {
                out.push(a.clone());
            }
        }
        out
    }
}

/// One mail read from a message (the imported one or a nested one).
#[derive(Debug, Clone, PartialEq)]
pub struct Mail {
    pub header: Header,
    pub received_at: DateTime<Utc>,
    pub txt: Option<String>,
    pub html: Option<String>,
    pub md: Option<String>,
    pub attachments: Vec<Attachment>,
    pub embedded: Vec<Embedded>,
    /// `contentHash` (with prefix); `None` for nested mails.
    pub key: Option<String>,
    /// Bytes of this mail (for the imported mail the bytes that were parsed: the original, or its
    /// stripped copy).
    pub raw: Vec<u8>,
}

/// A nested mail with the file name it had as a part.
#[derive(Debug, Clone, PartialEq)]
pub struct Embedded {
    pub name: String,
    pub mail: Mail,
}

/// Result of reading a message.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub mail: Mail,
    pub warnings: Vec<Warning>,
}

/// Day of a time in UTC, as `documentDate`.
pub fn day(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d").to_string()
}

impl Mail {
    /// `documentDate`: the day of `sentAt`, else of `receivedAt`.
    pub fn document_date(&self) -> String {
        day(self.header.sent_at.unwrap_or(self.received_at))
    }
}

/// Where the bytes of an attachment come from: the decoded body of a part, or the bytes of a nested
/// message kept as an attachment. Bytes are only taken when needed, one part at a time.
#[derive(Clone, Copy)]
enum Source<'m> {
    Decoded(MessagePart<'m>),
    Raw(&'m [u8]),
}

impl<'m> Source<'m> {
    fn bytes(&self) -> Cow<'m, [u8]> {
        match self {
            Source::Decoded(p) => p.decoded(),
            Source::Raw(r) => Cow::Borrowed(r),
        }
    }
}

/// An attachment as found: name as in the part, media type, where its bytes are, Content-ID,
/// inline, MIME path, transfer encoding.
type RawPart<'m> = (
    Option<String>,
    String,
    Source<'m>,
    Option<String>,
    bool,
    String,
    Option<String>,
);

/// An attachment as read, with its bytes not yet taken.
struct PartNode<'m> {
    name: String,
    media_type: String,
    source: Source<'m>,
    content_id: Option<String>,
    inline: bool,
    path: String,
    encoding: Option<String>,
    external: Option<External>,
}

/// A nested mail as read: the name and MIME path of its part, its transfer encoding, its bytes.
struct EmbeddedNode<'m> {
    name: String,
    path: String,
    encoding: Option<String>,
    raw: &'m [u8],
    mail: MailNode<'m>,
}

/// One mail as read, before its attachment bytes are taken (by `collect` into a [`Mail`], or by
/// `read_streaming` into a callback). Both modes share this reading, so they cannot drift apart.
struct MailNode<'m> {
    header: Header,
    txt: Option<String>,
    html: Option<String>,
    md: Option<String>,
    attachments: Vec<PartNode<'m>>,
    embedded: Vec<EmbeddedNode<'m>>,
}

struct Counter {
    objects: usize,
    embedded: usize,
}

/// What `read` needs besides the message: MIME paths of all leaf parts, the large parts the
/// importer uploaded separately (by path), and whether Markdown is made from HTML.
struct Context<'a> {
    limits: Limits,
    paths: HashMap<PartId, String>,
    externals: &'a HashMap<String, External>,
    used: Vec<String>,
    markdown: bool,
}

/// The transfer encoding of a part as written, cleaned and lower case; `None` when absent.
fn transfer_encoding(part: &MessagePart<'_>) -> Option<String> {
    part.content_transfer_encoding()
        .map(|e| clean::line(e).to_ascii_lowercase())
        .filter(|e| !e.is_empty())
}

/// MIME paths in IMAP style for every leaf part: the children of a multipart are numbered from 1
/// below the multipart's own number (the top multipart has none); a message without multipart has
/// `1`; the message nested in a `message/rfc822` part numbered N is numbered below N (`N.1`, …).
fn imap_paths(root: MessageRef<'_>, max_depth: usize) -> HashMap<PartId, String> {
    let mut out = HashMap::new();
    number(root.root_part(), String::new(), &mut out, 0, max_depth);
    out
}

fn number(
    part: MessagePart<'_>,
    n: String,
    out: &mut HashMap<PartId, String>,
    depth: usize,
    max_depth: usize,
) {
    if depth > max_depth * 2 {
        return;
    }
    if part.is_multipart() {
        for (i, child) in part.children().enumerate() {
            let c = if n.is_empty() {
                format!("{}", i + 1)
            } else {
                format!("{n}.{}", i + 1)
            };
            number(child, c, out, depth + 1, max_depth);
        }
        return;
    }
    let own = if n.is_empty() { "1".to_string() } else { n };
    out.insert(part.id(), own.clone());
    if let Some(nested) = part.nested() {
        let r = nested.root_part();
        if r.is_multipart() {
            number(r, own, out, depth + 1, max_depth);
        } else {
            number(r, format!("{own}.1"), out, depth + 1, max_depth);
        }
    }
}

fn too_many(what: &str, limit: usize) -> String {
    error(
        "mail.too_many_parts",
        &format!("the message has more {what} than one import stores ({limit})"),
        json!({ "limit": limit, "hint": "store the message as a file; it cannot be split into a mail with attachments" }),
    )
}

fn from_parser(d: mail_parser::DateTime) -> Option<DateTime<Utc>> {
    if !d.is_valid() {
        return None;
    }
    DateTime::from_timestamp(d.to_timestamp(), 0)
}

fn addresses(list: Option<AddressList<'_>>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(list) = list else { return out };
    for item in list.iter() {
        match item {
            Address::Mailbox(m) => out.extend(m.address().map(clean::line)),
            Address::Group(g) => {
                out.extend(g.mailboxes().filter_map(|m| m.address().map(clean::line)))
            }
        }
        if out.len() >= clean::MAX_ADDRESSES {
            break;
        }
    }
    out.retain(|a| !a.is_empty());
    out.truncate(clean::MAX_ADDRESSES);
    out
}

/// The addresses of the `From` and of the `Sender` header of a message's top level, for a caller
/// that holds a message to one sender (empty lists for a message that cannot be read).
pub fn originators(raw: &[u8]) -> (Vec<String>, Vec<String>) {
    match MessageParser::default().parse(raw) {
        Some(m) => {
            let root = m.root();
            (addresses(root.from()), addresses(root.sender()))
        }
        None => (vec![], vec![]),
    }
}

fn first_mailbox(list: Option<AddressList<'_>>) -> Option<(Option<String>, Option<String>)> {
    let m = list?.first()?;
    Some((clean::opt_line(m.address()), clean::opt_line(m.name())))
}

fn strip_brackets(s: &str) -> String {
    clean::line(s.trim().trim_start_matches('<').trim_end_matches('>'))
}

fn media_type(ct: Option<mail_parser::ContentType<'_>>, fallback: &str) -> String {
    match ct {
        Some(c) => match c.subtype() {
            Some(s) => clean::line(&format!("{}/{}", c.ctype(), s).to_ascii_lowercase()),
            None => clean::line(&c.ctype().to_ascii_lowercase()),
        },
        None => fallback.to_string(),
    }
}

fn header(m: &MessageRef<'_>) -> Header {
    let (from, from_name) = first_mailbox(m.from())
        .or_else(|| first_mailbox(m.sender()))
        .unwrap_or((None, None));
    let sent_at = m.date().and_then(from_parser);
    let date_as_written = if sent_at.is_none() {
        m.headers()
            .get("Date")
            .map(|h| clean::line(&String::from_utf8_lossy(h.raw_value())))
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let mut references: Vec<String> = m
        .references()
        .map(|l| {
            l.iter()
                .map(strip_brackets)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    references.truncate(clean::MAX_ADDRESSES);
    Header {
        subject: clean::opt_line(m.subject()),
        from,
        from_name,
        to: addresses(m.to()),
        cc: addresses(m.cc()),
        bcc: addresses(m.bcc()),
        reply_to: addresses(m.reply_to()),
        sent_at,
        date_as_written,
        message_id: m.message_id().map(strip_brackets).filter(|s| !s.is_empty()),
        in_reply_to: m
            .in_reply_to()
            .and_then(|l| l.first().map(strip_brackets))
            .filter(|s| !s.is_empty()),
        references,
        content_type: m
            .content_type()
            .map(|c| media_type(Some(c), ""))
            .filter(|s| !s.is_empty()),
        delivered_to: delivered_to(m),
    }
}

/// The addresses of the `Delivered-To` headers of a message (bare, lower case as written), at
/// most `clean::MAX_ADDRESSES`.
fn delivered_to(m: &MessageRef<'_>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in m.headers().all("Delivered-To") {
        let raw = String::from_utf8_lossy(h.raw_value());
        let a = strip_brackets(&raw);
        if a.contains('@') && !out.iter().any(|o| o.eq_ignore_ascii_case(&a)) {
            out.push(a);
        }
        if out.len() >= clean::MAX_ADDRESSES {
            break;
        }
    }
    out
}

fn join(parts: Vec<String>) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().filter(|p| !p.trim().is_empty()).collect();
    if parts.is_empty() {
        None
    } else {
        Some(clean::text(&parts.join("\n\n")))
    }
}

/// Reads one mail (the imported message or a nested one) at nesting `level` (0 = imported): header
/// data, texts, names and structure. Attachment bytes are not taken here (except to check the
/// empty body of an uploaded part).
fn read<'m>(
    m: MessageRef<'m>,
    level: usize,
    counter: &mut Counter,
    ctx: &mut Context<'_>,
    warnings: &mut Vec<Warning>,
) -> Result<MailNode<'m>, String> {
    let header = header(&m);

    let mut texts = Vec::new();
    let mut htmls = Vec::new();
    let mut raw_attachments: Vec<RawPart<'m>> = Vec::new();
    // (name as in the part, MIME path, transfer encoding, nested message) for nested mails
    let mut nested: Vec<(Option<String>, String, Option<String>, MessageRef<'m>)> = Vec::new();

    for part in m.parts() {
        let kind = part.kind();
        if matches!(kind, PartKind::Multipart) {
            continue;
        }
        let role = part.role();
        // a part the importer cut is an attachment, whatever the parser makes of its empty body
        let cut = ctx
            .paths
            .get(&part.id())
            .is_some_and(|p| ctx.externals.contains_key(p));
        match (kind, role) {
            _ if cut => {}
            (PartKind::Text, PartRole::TextBody | PartRole::CopiedBody) if part.in_text_body() => {
                texts.push(part.text().map(|t| t.into_owned()).unwrap_or_default());
                continue;
            }
            (PartKind::Html, PartRole::HtmlBody | PartRole::CopiedBody) if part.in_html_body() => {
                htmls.push(part.text().map(|t| t.into_owned()).unwrap_or_default());
                continue;
            }
            (PartKind::Text, PartRole::CopiedBody) | (PartKind::Html, PartRole::CopiedBody) => {
                continue;
            }
            _ => {}
        }
        counter.objects += 1;
        if counter.objects > ctx.limits.objects {
            return Err(too_many("parts", ctx.limits.objects));
        }
        let name = part.attachment_name().map(String::from);
        let path = ctx.paths.get(&part.id()).cloned().unwrap_or_default();
        let encoding = transfer_encoding(&part);
        if let (PartKind::Message(inner), false) = (kind, cut) {
            if level < ctx.limits.level {
                counter.embedded += 1;
                if counter.embedded > ctx.limits.embedded {
                    return Err(too_many("nested mails", ctx.limits.embedded));
                }
                nested.push((name, path, encoding, inner));
                continue;
            }
            warnings.push(Warning {
                id: "mail.depth_exceeded",
                detail: format!(
                    "a nested mail deeper than {} levels is kept as an attachment",
                    ctx.limits.level
                ),
            });
            raw_attachments.push((
                name,
                "message/rfc822".to_string(),
                Source::Raw(inner.raw()),
                None,
                false,
                path,
                encoding,
            ));
            continue;
        }
        let fallback = if part.is_message() {
            "message/rfc822"
        } else {
            "application/octet-stream"
        };
        let mt = media_type(part.content_type(), fallback);
        let cid = part
            .content_id()
            .map(clean::content_id)
            .filter(|c| !c.is_empty());
        raw_attachments.push((
            name,
            mt,
            Source::Decoded(part),
            cid,
            part.is_inline(),
            path,
            encoding,
        ));
    }

    // names: cleaned, fallback by position, unique over attachments and nested mails together
    let total = raw_attachments.len() + nested.len();
    let mut names = Vec::with_capacity(total);
    for (i, (name, mt, ..)) in raw_attachments.iter().enumerate() {
        names.push(
            name.as_deref()
                .and_then(clean::filename)
                .unwrap_or_else(|| format!("attachment-{}.{}", i + 1, clean::extension(mt))),
        );
    }
    for (i, (name, ..)) in nested.iter().enumerate() {
        names.push(
            name.as_deref()
                .and_then(clean::filename)
                .unwrap_or_else(|| format!("attachment-{}.eml", raw_attachments.len() + i + 1)),
        );
    }
    let names = clean::unique(&names);

    let txt = join(texts);
    let html_body = join(htmls);

    let md = if ctx.markdown {
        // Content-ID → path of the attachment's file in the view; used inline when referenced
        let mut files: HashMap<String, String> = HashMap::new();
        for ((_, _, _, cid, ..), name) in raw_attachments.iter().zip(&names) {
            if let Some(c) = cid {
                let enc = clean::percent(name);
                files
                    .entry(c.clone())
                    .or_insert_with(|| format!("attachments/{enc}/{enc}"));
            }
        }
        match &html_body {
            Some(h) => match html::to_markdown(h, &files) {
                Ok(c) => {
                    for u in c.unresolved {
                        warnings.push(Warning {
                            id: "mail.cid_unresolved",
                            detail: u,
                        });
                    }
                    Some(c.markdown)
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| txt.clone())
                }
                Err(skip) => {
                    if txt.is_none() {
                        warnings.push(Warning {
                            id: "mail.html_not_rendered",
                            detail: format!("{skip:?}"),
                        });
                    }
                    txt.clone()
                }
            },
            None => txt.clone(),
        }
    } else {
        None
    };

    let referenced: Vec<String> = html_body
        .as_deref()
        .map(referenced_cids)
        .unwrap_or_default();
    let mut attachments = Vec::with_capacity(raw_attachments.len());
    for ((_, mt, source, cid, inline, path, encoding), name) in
        raw_attachments.into_iter().zip(&names)
    {
        let used = cid.as_ref().is_some_and(|c| referenced.contains(c));
        let external = ctx.externals.get(&path).cloned();
        if external.is_some() && level > 0 {
            // the bytes of the nested mail would be incomplete and its key would differ
            return Err(error(
                "mail.bad_params",
                "a part inside a forwarded mail is named in parts",
                json!({ "param": "parts", "part": path, "hint": "cut the whole message/rfc822 part that contains it and name that part instead" }),
            ));
        }
        if external.is_some() {
            // the stripped copy must have left the body of this part empty
            if !source.bytes().iter().all(u8::is_ascii_whitespace) {
                return Err(error(
                    "mail.bad_params",
                    "a part named in parts still has its body in stripped",
                    json!({ "param": "parts", "part": path, "hint": "leave the body of every part named in parts empty in stripped" }),
                ));
            }
            ctx.used.push(path.clone());
        }
        attachments.push(PartNode {
            name: name.clone(),
            media_type: mt,
            source,
            content_id: cid,
            inline: inline || used,
            path,
            encoding,
            external,
        });
    }

    let mut embedded = Vec::with_capacity(nested.len());
    for ((_, path, encoding, inner), name) in
        nested.into_iter().zip(names.iter().skip(attachments.len()))
    {
        let mail = read(inner, level + 1, counter, ctx, warnings)?;
        embedded.push(EmbeddedNode {
            name: name.clone(),
            path,
            encoding,
            raw: inner.raw(),
            mail,
        });
    }

    Ok(MailNode {
        header,
        txt,
        html: html_body,
        md,
        attachments,
        embedded,
    })
}

/// The key of the imported mail from its header data, texts and the descriptors of its parts
/// (attachments and nested mails).
fn mail_key(
    header: &Header,
    txt: Option<&str>,
    html: Option<&str>,
    parts: Vec<hash::PartKey<'_>>,
) -> String {
    let input = hash::KeyInput {
        message_id: header.message_id.as_deref(),
        subject: header.subject.as_deref(),
        from: header.from.as_deref(),
        to: &header.to,
        date: header.sent_at,
        text: txt,
        html,
        parts,
    };
    format!("{}{}", hash::PREFIX, hash::mail_key(&input))
}

/// A mail as read, with all attachment bytes copied: the result of [`parse_limited`].
fn collect(node: MailNode<'_>, level: usize, received_at: DateTime<Utc>) -> Mail {
    let attachments: Vec<Attachment> = node
        .attachments
        .into_iter()
        .map(|a| Attachment {
            name: a.name,
            media_type: a.media_type,
            data: a.source.bytes().into_owned(),
            content_id: a.content_id,
            inline: a.inline,
            path: a.path,
            external: a.external,
        })
        .collect();
    let embedded: Vec<Embedded> = node
        .embedded
        .into_iter()
        .map(|e| {
            let mut mail = collect(e.mail, level + 1, received_at);
            mail.raw = e.raw.to_vec();
            Embedded { name: e.name, mail }
        })
        .collect();
    let key = (level == 0).then(|| {
        let mut parts: Vec<hash::PartKey<'_>> = attachments
            .iter()
            .map(|a| {
                let (size, sha256_hex) = a.size_and_hash();
                hash::PartKey {
                    name: &a.name,
                    media_type: &a.media_type,
                    size,
                    sha256_hex,
                }
            })
            .collect();
        parts.extend(embedded.iter().map(|e| hash::PartKey {
            name: &e.name,
            media_type: "message/rfc822",
            size: hash::len(&e.mail.raw),
            sha256_hex: hash::sha256_hex(&e.mail.raw),
        }));
        mail_key(
            &node.header,
            node.txt.as_deref(),
            node.html.as_deref(),
            parts,
        )
    });
    // the imported mail keeps the original as given; `parse_limited` sets it without a copy here
    Mail {
        header: node.header,
        received_at,
        txt: node.txt,
        html: node.html,
        md: node.md,
        attachments,
        embedded,
        key,
        raw: Vec::new(),
    }
}

/// Normalised Content-IDs referenced as `cid:` in an HTML body (`src` or `href`).
fn referenced_cids(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower.get(from..).and_then(|r| r.find("cid:")) {
        let start = from + i;
        let end = lower
            .get(start..)
            .and_then(|r| {
                r.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '>' | ')'))
            })
            .map_or(lower.len(), |j| start + j);
        if let Some(raw) = html.get(start..end) {
            out.push(clean::content_id(raw));
        }
        from = end.max(start + 4);
    }
    out
}

/// Reads a message. `received_at` (from the importer) overrides the time taken from the message
/// (the topmost `Received` field, else `Date`); nested mails get the same time.
pub fn parse(raw: &[u8], received_at: Option<DateTime<Utc>>) -> Result<Parsed, String> {
    parse_with(raw, received_at, &HashMap::new())
}

/// Reads a message whose large parts were uploaded separately: `raw` is the stripped copy,
/// `externals` names the uploaded parts by MIME path. Every named part must be a leaf of `raw`
/// outside nested mails, with an empty body in `raw`.
pub fn parse_with(
    raw: &[u8],
    received_at: Option<DateTime<Utc>>,
    externals: &HashMap<String, External>,
) -> Result<Parsed, String> {
    parse_limited(raw, received_at, externals, Limits::MODULE)
}

/// Reads a message as [`parse_with`] does, with limits of the caller's own (a reader outside the
/// module, such as a drone that cuts mails too large for the module). With [`Limits::MODULE`] it
/// is [`parse_with`].
pub fn parse_limited(
    raw: &[u8],
    received_at: Option<DateTime<Utc>>,
    externals: &HashMap<String, External>,
    limits: Limits,
) -> Result<Parsed, String> {
    let message = parse_message(raw, limits)?;
    let root = message.root();
    let received_at = received(root, received_at)?;
    let (node, warnings) = read_root(root, externals, limits, true)?;
    let mut mail = collect(node, 0, received_at);
    mail.raw = raw.to_vec();
    Ok(Parsed { mail, warnings })
}

/// Splits a message into parts within `limits`.
fn parse_message(raw: &[u8], limits: Limits) -> Result<mail_parser::Message<'_>, String> {
    let message = MessageParser::default()
        .max_depth(limits.parser_depth())
        .max_parts(limits.parser_parts())
        .parse(raw)
        .ok_or_else(|| {
            error(
                "mail.unparsable",
                "the original is not an RFC 822 message",
                json!({ "hint": "check that the upload is a complete message (.eml)" }),
            )
        })?;
    // the parser stops splitting at its part limit and keeps the rest unsplit: refuse instead
    if message.parts().len() >= limits.parser_parts() {
        return Err(too_many("parts", limits.objects));
    }
    Ok(message)
}

/// The time of receipt: as given, else from the topmost `Received` field that carries a date,
/// else from `Date`.
fn received(
    root: MessageRef<'_>,
    received_at: Option<DateTime<Utc>>,
) -> Result<DateTime<Utc>, String> {
    received_at
        // the topmost field (document order: the newest hop, at the receiving server) with a
        // date; `received()` would give the last, oldest one
        .or_else(|| {
            root.all_received()
                .find_map(|r| r.date().and_then(from_parser))
        })
        .or_else(|| root.date().and_then(from_parser))
        .ok_or_else(|| {
            error(
                "mail.no_date",
                "the message has neither a Received nor a Date field",
                json!({ "hint": "give receivedAt (for example the time the server received it)" }),
            )
        })
}

/// Reads the imported mail and checks that every uploaded part was found.
fn read_root<'m>(
    root: MessageRef<'m>,
    externals: &HashMap<String, External>,
    limits: Limits,
    markdown: bool,
) -> Result<(MailNode<'m>, Vec<Warning>), String> {
    let mut counter = Counter {
        objects: 0,
        embedded: 0,
    };
    let mut warnings = Vec::new();
    let mut ctx = Context {
        limits,
        paths: imap_paths(root, limits.parser_depth()),
        externals,
        used: Vec::new(),
        markdown,
    };
    let node = read(root, 0, &mut counter, &mut ctx, &mut warnings)?;
    if let Some(unknown) = externals.keys().find(|p| !ctx.used.contains(p)) {
        return Err(error(
            "mail.bad_params",
            "a part named in parts is not an attachment of the message",
            json!({ "param": "parts", "part": unknown, "hint": "name parts by their MIME path as in IMAP BODYSTRUCTURE" }),
        ));
    }
    Ok((node, warnings))
}

/// Options of [`read_streaming`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamOptions {
    /// Make Markdown (`md`) from the HTML body. Converting HTML is expensive; without it `md` is
    /// `None` in every mail, and the warnings that only the conversion gives
    /// (`mail.cid_unresolved`, `mail.html_not_rendered`) are missing. Everything else, the key
    /// included, stays the same.
    pub markdown: bool,
}

impl Default for StreamOptions {
    fn default() -> Self {
        StreamOptions { markdown: true }
    }
}

/// What an [`Entry`] stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// An attachment or inline part (in [`Mail::attachments`]); its bytes are the decoded body. A
    /// nested mail deeper than the limits allow is such a part too, with media type
    /// `message/rfc822` and the bytes of the nested message.
    Part,
    /// A nested mail stored as a mail (in [`Mail::embedded`]); its bytes are the raw bytes of the
    /// nested message, as [`Mail::raw`] of the nested mail holds them.
    Mail,
}

/// The descriptor of one entry of a message read by [`read_streaming`]: an attachment or a nested
/// mail, with everything the mail module stores about it except its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: EntryKind,
    /// MIME path in IMAP style (`1`, `2.1`), as the module computes it.
    pub path: String,
    /// Cleaned file name, unique within its mail, exactly as the module names the part (for a
    /// nested mail: the name of its `.eml`).
    pub name: String,
    /// Media type; `message/rfc822` for a nested mail.
    pub media_type: String,
    /// Whether the part is inline (by its disposition, or referenced as `cid:` from the HTML
    /// body); `false` for a nested mail.
    pub inline: bool,
    /// Normalised Content-ID (see [`clean::content_id`]); `None` for a nested mail.
    pub content_id: Option<String>,
    /// `Content-Transfer-Encoding` of the part as written in the original, cleaned and lower case;
    /// `None` when the part has none. It describes the original only: the bytes given to the
    /// callback are always decoded (for a nested mail: the message itself, not its encoding).
    pub transfer_encoding: Option<String>,
    /// Length of the bytes given to the callback (decoded body, or the bytes of a nested mail).
    pub size: u64,
    /// SHA-256 (lower-case hex) of the bytes given to the callback.
    pub sha256: String,
}

/// One mail read by [`read_streaming`]: a [`Mail`] without bytes. `attachments` and `embedded`
/// are in the order of [`Mail::attachments`] and [`Mail::embedded`].
#[derive(Clone, Debug, PartialEq)]
pub struct StreamedMail {
    pub header: Header,
    pub received_at: DateTime<Utc>,
    pub txt: Option<String>,
    pub html: Option<String>,
    /// `None` when Markdown is switched off ([`StreamOptions::markdown`]).
    pub md: Option<String>,
    pub attachments: Vec<Entry>,
    pub embedded: Vec<StreamedEmbedded>,
    /// `contentHash` (with prefix) of the imported mail; `None` for nested mails.
    pub key: Option<String>,
}

/// A nested mail read by [`read_streaming`]: its entry (path, name, size and SHA-256 of its raw
/// bytes) and the mail read from it.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamedEmbedded {
    pub entry: Entry,
    pub mail: StreamedMail,
}

/// Result of [`read_streaming`].
#[derive(Clone, Debug, PartialEq)]
pub struct Streamed {
    pub mail: StreamedMail,
    pub warnings: Vec<Warning>,
}

/// Reads a message as [`parse_limited`] does (without uploaded parts), for messages too large to
/// hold all part bytes in memory twice: instead of copying the bytes of every part into the
/// result, it hands them to `each`, one entry after the other, and returns descriptors.
///
/// How a reader outside the module (such as a drone that cuts large mails) uses it:
///
/// - `limits` as in [`parse_limited`]; keep `level` at [`Limits::MODULE`]'s value, since it decides
///   which nested mails become mails, and with them the key.
/// - `each` is called once per [`Entry`], in the order of the MIME paths (segments compared as
///   numbers, a nested mail before its own parts), with the entry and its bytes: the decoded body
///   of a part, the raw bytes of a nested mail. Store or upload the bytes there; they are not kept.
///   An error returned from `each` stops reading and is returned as it is.
/// - The result holds header data, texts, the descriptors and the key of the imported mail. For a
///   message within [`Limits::MODULE`] the key, paths, names, media types, `inline`, Content-IDs,
///   the nested-mail structure, sizes and SHA-256 of all bytes are the same as [`parse_with`]
///   gives (with empty `externals`), since both share one reader. Errors about the message (limits,
///   unreadable, no date) are the same; the errors about uploaded parts do not arise.
/// - Only parts of the imported mail itself ([`EntryKind::Part`] at the top level) may be given to
///   the module as uploaded parts of a stripped copy (`parts`): a nested mail named there would be
///   read as an attachment, not as a mail, and the key would differ.
///
/// The parser still holds the message and the decoded bytes of transfer-encoded nested mails; what
/// is saved is the copy of every part at once. Each part is decoded when its turn comes and dropped
/// after `each` returns.
pub fn read_streaming<F>(
    raw: &[u8],
    received_at: Option<DateTime<Utc>>,
    limits: Limits,
    options: StreamOptions,
    mut each: F,
) -> Result<Streamed, String>
where
    F: FnMut(&Entry, &[u8]) -> Result<(), String>,
{
    let message = parse_message(raw, limits)?;
    let root = message.root();
    let received_at = received(root, received_at)?;
    let (node, warnings) = read_root(root, &HashMap::new(), limits, options.markdown)?;

    // every entry with its bytes' source, numbered in the order `streamed` walks the tree
    let mut jobs: Vec<(Entry, Source<'_>)> = Vec::new();
    entries(&node, &mut jobs);
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by_cached_key(|&i| path_key(jobs.get(i).map_or("", |(e, _)| e.path.as_str())));
    for i in order {
        let Some((entry, source)) = jobs.get_mut(i) else {
            continue;
        };
        let bytes = source.bytes();
        entry.size = hash::len(&bytes);
        entry.sha256 = hash::sha256_hex(&bytes);
        each(entry, &bytes)?;
    }
    let handed = jobs.len();
    let mut done = jobs.into_iter().map(|(e, _)| e);
    let mail = streamed(node, 0, received_at, &mut done);
    // the descriptors must be exactly the entries handed out; a mismatch would give a wrong
    // structure and key, so it is an error, never a silent result
    if done.next().is_some() || count(&mail) != handed {
        return Err(error(
            "mail.read_inconsistent",
            "the entries read do not match the structure of the message",
            json!({ "hint": "report this message to the maintainers of mail-read" }),
        ));
    }
    Ok(Streamed { mail, warnings })
}

/// Entries of a mail as read: its parts, its nested mails and theirs.
fn count(m: &StreamedMail) -> usize {
    m.attachments.len() + m.embedded.iter().map(|e| 1 + count(&e.mail)).sum::<usize>()
}

/// A MIME path as numbers for sorting (`2` before `2.1` before `10`).
fn path_key(path: &str) -> Vec<u64> {
    path.split('.')
        .map(|s| s.parse::<u64>().unwrap_or(u64::MAX))
        .collect()
}

/// The entries of a mail in tree order (its attachments, then each nested mail followed by its
/// own entries), size and SHA-256 not yet known.
fn entries<'m>(node: &MailNode<'m>, out: &mut Vec<(Entry, Source<'m>)>) {
    for a in &node.attachments {
        out.push((
            Entry {
                kind: EntryKind::Part,
                path: a.path.clone(),
                name: a.name.clone(),
                media_type: a.media_type.clone(),
                inline: a.inline,
                content_id: a.content_id.clone(),
                transfer_encoding: a.encoding.clone(),
                size: 0,
                sha256: String::new(),
            },
            a.source,
        ));
    }
    for e in &node.embedded {
        out.push((
            Entry {
                kind: EntryKind::Mail,
                path: e.path.clone(),
                name: e.name.clone(),
                media_type: "message/rfc822".to_string(),
                inline: false,
                content_id: None,
                transfer_encoding: e.encoding.clone(),
                size: 0,
                sha256: String::new(),
            },
            Source::Raw(e.raw),
        ));
        entries(&e.mail, out);
    }
}

/// A mail as read, with the entries of `done` (in the order of [`entries`]) in place of bytes.
fn streamed(
    node: MailNode<'_>,
    level: usize,
    received_at: DateTime<Utc>,
    done: &mut impl Iterator<Item = Entry>,
) -> StreamedMail {
    let attachments: Vec<Entry> = done.by_ref().take(node.attachments.len()).collect();
    let mut embedded = Vec::with_capacity(node.embedded.len());
    for e in node.embedded {
        let Some(entry) = done.next() else { break };
        let mail = streamed(e.mail, level + 1, received_at, done);
        embedded.push(StreamedEmbedded { entry, mail });
    }
    let key = (level == 0).then(|| {
        let parts = attachments
            .iter()
            .chain(embedded.iter().map(|e| &e.entry))
            .map(|e| hash::PartKey {
                name: &e.name,
                media_type: &e.media_type,
                size: e.size,
                sha256_hex: e.sha256.clone(),
            })
            .collect();
        mail_key(
            &node.header,
            node.txt.as_deref(),
            node.html.as_deref(),
            parts,
        )
    });
    StreamedMail {
        header: node.header,
        received_at,
        txt: node.txt,
        html: node.html,
        md: node.md,
        attachments,
        embedded,
        key,
    }
}
