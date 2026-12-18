//! Reading a message: header data, bodies, attachments and nested messages, with the limits and
//! cleaning that untrusted input needs. Nothing here talks to the kernel.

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

/// An attachment as found: name as in the part, media type, data, Content-ID, inline, MIME path.
type RawPart = (
    Option<String>,
    String,
    Vec<u8>,
    Option<String>,
    bool,
    String,
);

struct Counter {
    objects: usize,
    embedded: usize,
}

/// What `read` needs besides the message: MIME paths of all leaf parts and the large parts the
/// importer uploaded separately, by path.
struct Context<'a> {
    limits: Limits,
    paths: HashMap<PartId, String>,
    externals: &'a HashMap<String, External>,
    used: Vec<String>,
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
    }
}

fn join(parts: Vec<String>) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().filter(|p| !p.trim().is_empty()).collect();
    if parts.is_empty() {
        None
    } else {
        Some(clean::text(&parts.join("\n\n")))
    }
}

/// Reads one mail (the imported message or a nested one) at nesting `level` (0 = imported).
fn read(
    m: MessageRef<'_>,
    level: usize,
    received_at: DateTime<Utc>,
    counter: &mut Counter,
    ctx: &mut Context<'_>,
    warnings: &mut Vec<Warning>,
) -> Result<Mail, String> {
    let header = header(&m);

    let mut texts = Vec::new();
    let mut htmls = Vec::new();
    let mut raw_attachments: Vec<RawPart> = Vec::new();
    // (name as in the part, nested message) for nested mails
    let mut nested: Vec<(Option<String>, MessageRef<'_>)> = Vec::new();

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
        if let (PartKind::Message(inner), false) = (kind, cut) {
            if level < ctx.limits.level {
                counter.embedded += 1;
                if counter.embedded > ctx.limits.embedded {
                    return Err(too_many("nested mails", ctx.limits.embedded));
                }
                nested.push((name, inner));
                continue;
            }
            warnings.push(Warning {
                id: "mail.depth_exceeded",
                detail: format!(
                    "a nested mail deeper than {} levels is kept as an attachment",
                    ctx.limits.level
                ),
            });
            let path = ctx.paths.get(&part.id()).cloned().unwrap_or_default();
            raw_attachments.push((
                name,
                "message/rfc822".to_string(),
                inner.raw().to_vec(),
                None,
                false,
                path,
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
        let path = ctx.paths.get(&part.id()).cloned().unwrap_or_default();
        raw_attachments.push((
            name,
            mt,
            part.decoded().into_owned(),
            cid,
            part.is_inline(),
            path,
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
    for (i, (name, _)) in nested.iter().enumerate() {
        names.push(
            name.as_deref()
                .and_then(clean::filename)
                .unwrap_or_else(|| format!("attachment-{}.eml", raw_attachments.len() + i + 1)),
        );
    }
    let names = clean::unique(&names);

    let txt = join(texts);
    let html_body = join(htmls);

    // Content-ID → path of the attachment's file in the view; used inline when referenced
    let mut files: HashMap<String, String> = HashMap::new();
    for ((_, _, _, cid, _, _), name) in raw_attachments.iter().zip(&names) {
        if let Some(c) = cid {
            let enc = clean::percent(name);
            files
                .entry(c.clone())
                .or_insert_with(|| format!("attachments/{enc}/{enc}"));
        }
    }

    let md = match &html_body {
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
    };

    let referenced: Vec<String> = html_body
        .as_deref()
        .map(referenced_cids)
        .unwrap_or_default();
    let mut attachments = Vec::with_capacity(raw_attachments.len());
    for ((_, mt, data, cid, inline, path), name) in raw_attachments.into_iter().zip(&names) {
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
            if !data.iter().all(u8::is_ascii_whitespace) {
                return Err(error(
                    "mail.bad_params",
                    "a part named in parts still has its body in stripped",
                    json!({ "param": "parts", "part": path, "hint": "leave the body of every part named in parts empty in stripped" }),
                ));
            }
            ctx.used.push(path.clone());
        }
        attachments.push(Attachment {
            name: name.clone(),
            media_type: mt,
            data,
            content_id: cid,
            inline: inline || used,
            path,
            external,
        });
    }

    let mut embedded = Vec::with_capacity(nested.len());
    for ((_, inner), name) in nested.into_iter().zip(names.iter().skip(attachments.len())) {
        let mail = read(inner, level + 1, received_at, counter, ctx, warnings)?;
        embedded.push(Embedded {
            name: name.clone(),
            mail,
        });
    }

    let key = if level == 0 {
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
        let input = hash::KeyInput {
            message_id: header.message_id.as_deref(),
            subject: header.subject.as_deref(),
            from: header.from.as_deref(),
            to: &header.to,
            date: header.sent_at,
            text: txt.as_deref(),
            html: html_body.as_deref(),
            parts,
        };
        Some(format!("{}{}", hash::PREFIX, hash::mail_key(&input)))
    } else {
        None
    };

    // the imported mail keeps the original as given; `parse` sets it without a second copy here
    let raw = if level == 0 {
        Vec::new()
    } else {
        m.raw().to_vec()
    };
    Ok(Mail {
        header,
        received_at,
        txt,
        html: html_body,
        md,
        attachments,
        embedded,
        key,
        raw,
    })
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
    let root = message.root();
    let received_at = received_at
        .or_else(|| root.received().and_then(|r| r.date()).and_then(from_parser))
        .or_else(|| root.date().and_then(from_parser))
        .ok_or_else(|| {
            error(
                "mail.no_date",
                "the message has neither a Received nor a Date field",
                json!({ "hint": "give receivedAt (for example the time the server received it)" }),
            )
        })?;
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
    };
    let mut mail = read(root, 0, received_at, &mut counter, &mut ctx, &mut warnings)?;
    if let Some(unknown) = externals.keys().find(|p| !ctx.used.contains(p)) {
        return Err(error(
            "mail.bad_params",
            "a part named in parts is not an attachment of the message",
            json!({ "param": "parts", "part": unknown, "hint": "name parts by their MIME path as in IMAP BODYSTRUCTURE" }),
        ));
    }
    mail.raw = raw.to_vec();
    Ok(Parsed { mail, warnings })
}
