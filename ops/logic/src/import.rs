//! `import`: stores an original message as a mail with its header data, texts, attachments and
//! nested mails, in the caller's identity and in one order. Duplicates are found by `contentHash`:
//! in the same room the import is refused, in other rooms the new mail points to the original.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use std::collections::HashMap;

use crate::parse::{self, External, Mail, Parsed};
use crate::{
    ATTACHMENT, Host, LINK_ATTACHMENT, LINK_CARRIER, LINK_DUPLICATE, LINK_MAILBOX, MAIL, MAILBOX,
    TEXT_HTML, TEXT_MD, TEXT_TXT, clean, error,
};

/// Largest original read by module code, in bytes; also the largest message `send` and `compose`
/// build.
pub const MAX_ORIGINAL: usize = 16 * 1024 * 1024;
/// Page size of the duplicate search.
pub(crate) const PAGE: usize = 100;
/// Most pages of the duplicate search (hits beyond `PAGE` × `MAX_PAGES` are not looked at).
pub(crate) const MAX_PAGES: usize = 50;

fn str_param<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// The attribute part of an object view for one type.
pub fn part<'a>(view: &'a Value, t: &str) -> Option<&'a Map<String, Value>> {
    view.get("parts")?
        .as_array()?
        .iter()
        .find(|p| p.get("type").and_then(Value::as_str) == Some(t))?
        .get("attributes")?
        .as_object()
}

pub(crate) fn items(found: &Value) -> (Vec<Value>, Option<String>) {
    match found {
        Value::Array(a) => (a.clone(), None),
        Value::Object(o) => (
            o.get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            o.get("next").and_then(Value::as_str).map(String::from),
        ),
        _ => (Vec::new(), None),
    }
}

fn id_of(v: &Value) -> Option<String> {
    v.get("id").and_then(Value::as_str).map(String::from)
}

fn duplicate_of(view: &Value) -> Option<String> {
    view.get("references")?
        .get("duplicateOf")?
        .as_array()?
        .first()?
        .as_str()
        .map(String::from)
}

fn created_at(v: &Value) -> String {
    v.get("created_at")
        .or_else(|| v.get("_createdAt"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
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

/// Looks for mails with `key` (`contentHash`); `room` is the target room (a hit that lies in it is
/// the duplicate in the room). It searches `mail:Mail` only, so no other document with the same
/// value counts. With `system` (an import into a mailbox, whose caller may read no mails) the mail in
/// the target room is looked for as the carrier; originals elsewhere are always looked for among
/// the mails the caller reads, so no id of another mail leaks.
pub fn duplicates(
    host: &dyn Host,
    key: &str,
    room: &str,
    system: bool,
) -> Result<Duplicates, String> {
    duplicates_where(host, key, room, system, &|_: &Value| true)
}

/// `duplicates` among the mails that are no replaced ones: a mail another mail `replaces` (the
/// old mail of a re-check that found a difference) is no duplicate of anything any more, so the
/// cut of its replacement (stage 2 of the duplicate check) does not point to it. Whether a mail is
/// replaced is read as the carrier.
pub fn duplicates_unreplaced(
    host: &dyn Host,
    key: &str,
    room: &str,
    system: bool,
) -> Result<Duplicates, String> {
    let keep = |v: &Value| {
        id_of(v)
            .and_then(|i| host.get_as_system(&i).ok())
            .is_none_or(|s| crate::freeze::refs(&s, "replacedBy").is_empty())
    };
    duplicates_where(host, key, room, system, &keep)
}

/// `duplicates` among the hits `keep` keeps.
fn duplicates_where(
    host: &dyn Host,
    key: &str,
    room: &str,
    system: bool,
    keep: &dyn Fn(&Value) -> bool,
) -> Result<Duplicates, String> {
    if key.contains('\'') {
        return Ok(Duplicates::None);
    }
    // the same mail in this room, found as the carrier when the module writes as the carrier (a
    // fetching drone reads no mails); it names only the id
    if system {
        let mut same = None;
        search(host, key, true, |page| {
            same = page
                .iter()
                .find(|v| crate::work::lies_in(v, room) && keep(v))
                .cloned();
            same.is_none()
        })?;
        if let Some(v) = same {
            return Ok(Duplicates::SameRoom(id_of(&v).unwrap_or_default()));
        }
    }
    // originals elsewhere only among the mails the caller reads: no id of another mail leaks
    let mut hits: Vec<Value> = Vec::new();
    let mut same = None;
    search(host, key, false, |page| {
        let page: Vec<Value> = page.iter().filter(|v| keep(v)).cloned().collect();
        if !system {
            // where a mail lies is read as the carrier: the caller's view lists only the rooms whose
            // room object it reads
            same = page
                .iter()
                .find(|v| {
                    id_of(v)
                        .and_then(|i| host.get_as_system(&i).ok())
                        .map_or_else(
                            || crate::work::lies_in(v, room),
                            |s| crate::work::lies_in(&s, room),
                        )
                })
                .cloned();
            if same.is_some() {
                return false;
            }
        }
        hits.extend(page.iter().cloned());
        true
    })?;
    if let Some(v) = same {
        return Ok(Duplicates::SameRoom(id_of(&v).unwrap_or_default()));
    }
    if hits.is_empty() {
        return Ok(Duplicates::None);
    }
    Ok(Duplicates::Elsewhere(original(host, &hits)?))
}

/// Pages through the mails with key `key` (as the carrier with `system`), handing each page to
/// `f` until it answers false.
fn search(
    host: &dyn Host,
    key: &str,
    system: bool,
    mut f: impl FnMut(&[Value]) -> bool,
) -> Result<(), String> {
    let mut after: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut filter = json!({ "where": format!("contentHash = '{key}'"), "limit": PAGE });
        if let Some(a) = &after {
            filter["after"] = json!(a);
        }
        let found = if system {
            host.query_as_system(MAIL, &filter)?
        } else {
            host.query(MAIL, &filter)?
        };
        let (page, next) = items(&found);
        if !f(&page) {
            return Ok(());
        }
        match next {
            Some(n) => after = Some(n),
            None => return Ok(()),
        }
    }
    Ok(())
}

/// The original among mails with the same key (duplicates all point to one original): the oldest
/// readable hit without `duplicateOf`; else the readable target (itself without `duplicateOf`) of a
/// hit's `duplicateOf`, oldest hit first; else the oldest readable hit. Hits are sorted here by the
/// creation time the query reports (as time, then id), so `get` runs only until the original is
/// found.
fn original(host: &dyn Host, hits: &[Value]) -> Result<Option<String>, String> {
    let get = |id: &str| host.get(id);
    let mut ordered: Vec<(DateTime<Utc>, String)> = hits
        .iter()
        .filter_map(|h| {
            let id = id_of(h)?;
            let t = DateTime::parse_from_rfc3339(&created_at(h))
                .map(|t| t.with_timezone(&Utc))
                .unwrap_or(DateTime::<Utc>::MAX_UTC);
            Some((t, id))
        })
        .collect();
    ordered.sort();
    let mut readable: Vec<(String, Option<String>)> = Vec::new(); // (id, duplicateOf), oldest first
    for (_, id) in &ordered {
        let Ok(view) = get(id) else { continue };
        let dup = duplicate_of(&view);
        if dup.is_none() {
            return Ok(Some(id.clone()));
        }
        readable.push((id.clone(), dup));
    }
    for (_, target) in &readable {
        if let Some(t) = target
            && let Ok(view) = get(t)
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

pub(crate) fn mail_attributes(m: &Mail, extra: &Map<String, Value>) -> Map<String, Value> {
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
    put(
        &mut a,
        "dateAsWritten",
        h.date_as_written.clone().map(Value::from),
    );
    a.insert("receivedAt".into(), json!(stamp(m.received_at)));
    put(&mut a, "messageId", h.message_id.clone().map(Value::from));
    put(&mut a, "inReplyTo", h.in_reply_to.clone().map(Value::from));
    put(&mut a, "references", list(&h.references));
    put(
        &mut a,
        "contentType",
        h.content_type.clone().map(Value::from),
    );
    for (k, v) in extra {
        a.insert(k.clone(), v.clone());
    }
    a
}

fn texts(ops: &mut Vec<Value>, r: &str, m: &Mail) {
    for (t, v) in [(TEXT_TXT, &m.txt), (TEXT_HTML, &m.html), (TEXT_MD, &m.md)] {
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
    /// attachments with a part uploaded by the importer, to check after the order
    external: Vec<(String, External)>,
    /// TNEF attachments (`winmail.dat`) of the mail and its nested mails
    tnef: Vec<String>,
}

/// Where a mail goes: room and mailbox; how contents are written.
struct Target<'a> {
    room: &'a str,
    mailbox: Option<&'a str>,
    host: &'a dyn Host,
    system: bool,
    /// what the heuristic of the direction knows of the mailbox (for the nested mails)
    mine: &'a crate::direction::Mine,
}

/// A `content` operation: an upload handle when the kernel offers them (the importer's handle for
/// a separately uploaded part, else one made with `put_upload`), base64 otherwise.
fn content_op(
    to: &Target<'_>,
    r: &str,
    media_type: &str,
    filename: &str,
    data: &[u8],
    handle: Option<&str>,
) -> Result<Value, String> {
    let mut op = json!({ "op": "content", "id": r, "mediaType": media_type, "filename": filename });
    match handle {
        Some(h) => op["upload"] = json!(h),
        None if to.host.uploads() => {
            op["upload"] = json!(if to.system {
                to.host.put_upload_as_system(data, media_type, filename)?
            } else {
                to.host.put_upload(data, media_type, filename)?
            })
        }
        None => op["base64"] = json!(B64.encode(data)),
    }
    Ok(op)
}

/// One mail to write: its local name, extra attributes, file name and, for the imported mail, the
/// upload handle of the original.
struct One<'a> {
    r: &'a str,
    extra: &'a Map<String, Value>,
    filename: &'a str,
    original: Option<&'a str>,
}

/// The operations for one mail (`r` is its local name) and, recursively, its nested mails. Nested
/// mails go to the same room and mailbox; they get no folder, flags or `duplicateOf`; their
/// direction is the heuristic's from their own header (without a folder).
fn mail_ops(
    ops: &mut Vec<Value>,
    refs: &mut Refs,
    m: &Mail,
    one: &One<'_>,
    to: &Target<'_>,
) -> Result<(), String> {
    let (room, mailbox) = (to.room, to.mailbox);
    let (r, extra, filename, original) = (one.r, one.extra, one.filename, one.original);
    let mut attrs = mail_attributes(m, extra);
    if !attrs.contains_key("direction") {
        attrs.extend(heuristic(m, None, None, to.mine));
    }
    ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { MAIL: attrs } }));
    ops.push(content_op(
        to,
        r,
        "message/rfc822",
        filename,
        &m.raw,
        original,
    )?);
    texts(ops, r, m);
    if let Some(mb) = mailbox {
        ops.push(json!({ "op": "link", "reference": LINK_MAILBOX, "from": r, "to": mb }));
    }
    let date = m.document_date();
    for (i, a) in m.attachments.iter().enumerate() {
        let ar = format!("{r}_a{}", i + 1);
        let (_, sha) = a.size_and_hash();
        let mut attrs = Map::new();
        attrs.insert("title".into(), json!(a.name));
        attrs.insert("documentDate".into(), json!(date));
        attrs.insert("contentHash".into(), json!(format!("sha256:{sha}")));
        attrs.insert("inline".into(), json!(a.inline));
        put(
            &mut attrs,
            "contentId",
            a.content_id.clone().map(Value::from),
        );
        ops.push(
            json!({ "op": "create", "ref": ar, "room": room, "types": { ATTACHMENT: attrs } }),
        );
        ops.push(json!({ "op": "link", "reference": LINK_ATTACHMENT, "from": ar, "to": r }));
        ops.push(content_op(
            to,
            &ar,
            &a.media_type,
            &a.name,
            &a.data,
            a.external.as_ref().map(|e| e.upload.as_str()),
        )?);
        if let Some(e) = &a.external {
            refs.external.push((ar.clone(), e.clone()));
        }
        if crate::tnef::tnef_by_media(&a.media_type, Some(&a.name)) {
            refs.tnef.push(ar.clone());
        }
        refs.attachments.push(ar);
    }
    for (i, e) in m.embedded.iter().enumerate() {
        let er = format!("{r}_e{}", i + 1);
        let mut inner = Refs::default();
        mail_ops(
            ops,
            &mut inner,
            &e.mail,
            &One {
                r: &er,
                extra: &Map::new(),
                filename: &e.name,
                original: None,
            },
            to,
        )?;
        ops.push(json!({ "op": "link", "reference": LINK_CARRIER, "from": er, "to": r }));
        refs.embedded.push(er);
        refs.embedded.extend(inner.embedded);
        refs.tnef.extend(inner.tnef);
        // attachments of nested mails are reported with their mail, not at the top
    }
    Ok(())
}

/// Where the imported mail goes and what is stored with it.
pub struct Placement<'a> {
    pub room: &'a str,
    pub mailbox: Option<&'a str>,
    pub folder: Option<&'a str>,
    /// The folder's special-use marker the importer gave (`folderUse`).
    pub folder_use: Option<&'a str>,
    /// The direction the importer gave (`importer`) or the module knows (`module`): `(direction,
    /// directionBy)`; the heuristic's when `None`.
    pub direction: Option<(&'a str, &'a str)>,
    /// What the heuristic knows of the mailbox.
    pub mine: &'a crate::direction::Mine,
    pub flags: &'a [String],
    pub filename: &'a str,
    /// Upload handle of the complete original, set as the mail's content without reading it again.
    pub original_upload: Option<&'a str>,
    /// The original to point to as `duplicateOf`.
    pub duplicate_of: Option<&'a str>,
    /// Whether the order is written as the carrier (contents made on the way are then the
    /// carrier's uploads).
    pub system: bool,
}

/// The operations of one order that store a parsed message.
pub struct Ops {
    pub ops: Value,
    /// local names of the attachments of the imported mail
    pub top: Vec<String>,
    /// local names of all nested mails
    pub embedded: Vec<String>,
    /// local names of attachments with a part uploaded by the importer, with what it declared
    pub external: Vec<(String, External)>,
    /// local names of the TNEF attachments of the mail and its nested mails
    pub tnef: Vec<String>,
}

/// `direction` and `directionBy` (`heuristic`) of a parsed mail found in `folder`.
pub(crate) fn heuristic(
    m: &Mail,
    folder: Option<&str>,
    folder_use: Option<&str>,
    mine: &crate::direction::Mine,
) -> Map<String, Value> {
    let h = &m.header;
    let d = crate::direction::guess(
        &crate::direction::Seen {
            folder,
            folder_use,
            from: h.from.as_deref(),
            to: &h.to,
            cc: &h.cc,
            delivered_to: &h.delivered_to,
        },
        mine,
    );
    crate::direction::attrs(d, crate::direction::BY_HEURISTIC)
}

/// Builds the operations of one order that store a parsed message; contents not given as a handle
/// are uploaded on the way when the kernel offers upload handles.
pub fn import_ops(host: &dyn Host, p: &Parsed, at: &Placement<'_>) -> Result<Ops, String> {
    let mut extra = Map::new();
    put(&mut extra, "folder", at.folder.map(Value::from));
    put(&mut extra, "folderUse", at.folder_use.map(Value::from));
    put(&mut extra, "flags", list(at.flags));
    extra.extend(match at.direction {
        Some((d, by)) => crate::direction::attrs(d, by),
        None => heuristic(&p.mail, at.folder, at.folder_use, at.mine),
    });
    let mut ops = Vec::new();
    let mut refs = Refs::default();
    let to = Target {
        room: at.room,
        mailbox: at.mailbox,
        host,
        system: at.system,
        mine: at.mine,
    };
    mail_ops(
        &mut ops,
        &mut refs,
        &p.mail,
        &One {
            r: "m",
            extra: &extra,
            filename: at.filename,
            original: at.original_upload,
        },
        &to,
    )?;
    if let Some(o) = at.duplicate_of {
        ops.push(json!({ "op": "link", "reference": LINK_DUPLICATE, "from": "m", "to": o }));
    }
    let top: Vec<String> = refs
        .attachments
        .into_iter()
        .filter(|r| r.starts_with("m_a"))
        .collect();
    Ok(Ops {
        ops: Value::Array(ops),
        top,
        embedded: refs.embedded,
        external: refs.external,
        tnef: refs.tnef,
    })
}

/// After the order: the size and SHA-256 the importer declared for each separately uploaded part
/// must match the content the kernel stored; otherwise the whole order is refused (an error aborts
/// it). A part the caller cannot read back is not checked.
fn check_external(
    host: &dyn Host,
    created: &Value,
    external: &[(String, External)],
    system: bool,
) -> Result<(), String> {
    for (r, e) in external {
        let Some(id) = created.get(r).and_then(Value::as_str) else {
            continue;
        };
        let view = if system {
            host.get_as_system(id)
        } else {
            host.get(id)
        };
        let Ok(view) = view else { continue };
        let Some(content) = view.get("content") else {
            continue;
        };
        let sha = content
            .get("sha256")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase);
        let size = content.get("size").and_then(Value::as_u64);
        if sha.as_deref().is_some_and(|s| s != e.sha256) || size.is_some_and(|s| s != e.size) {
            return Err(error(
                "mail.bad_params",
                "size or sha256 of a part does not match its upload",
                json!({ "param": "parts", "upload": e.upload, "declared": { "size": e.size, "sha256": e.sha256 }, "stored": { "size": size, "sha256": sha }, "hint": "give size and sha256 of the decoded bytes of each part" }),
            ));
        }
    }
    Ok(())
}

/// The large parts of `parts`: `[{part, upload, size, sha256}]`, by MIME path.
fn externals(params: &Value) -> Result<HashMap<String, External>, String> {
    let mut out = HashMap::new();
    let Some(list) = params.get("parts") else {
        return Ok(out);
    };
    let list = list.as_array().ok_or_else(|| {
        bad(
            "parts",
            "parts must be a list",
            "give [{part, upload, size, sha256}]",
        )
    })?;
    if list.len() > parse::MAX_OBJECTS {
        return Err(error(
            "mail.too_many_parts",
            "more large parts than one import stores",
            json!({ "limit": parse::MAX_OBJECTS, "hint": "store the message as a file" }),
        ));
    }
    for p in list {
        let path = p.get("part").and_then(Value::as_str).filter(|s| {
            !s.is_empty()
                && s.split('.')
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        });
        let upload = p
            .get("upload")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let size = p.get("size").and_then(Value::as_u64);
        let sha = p
            .get("sha256")
            .and_then(Value::as_str)
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        let (Some(path), Some(upload), Some(size), Some(sha)) = (path, upload, size, sha) else {
            return Err(bad(
                "parts",
                "every entry of parts needs part (MIME path), upload, size and sha256 (hex)",
                "for example {\"part\": \"2\", \"upload\": \"…\", \"size\": 1234, \"sha256\": \"…\"}",
            ));
        };
        if out
            .insert(
                path.to_string(),
                External {
                    upload: upload.to_string(),
                    size,
                    sha256: sha.to_ascii_lowercase(),
                },
            )
            .is_some()
        {
            return Err(bad(
                "parts",
                "a part is named twice in parts",
                "name every part once",
            ));
        }
    }
    Ok(out)
}

/// `import {mailbox | room, upload | base64, filename?, receivedAt?, folder?, flags?, messageId?}`:
/// returns `{mail, attachments, embedded, duplicateOf, frozen, waiting, warnings}`. `attachments`
/// are those of the imported mail, `embedded` all nested mails. An `upload` may have any size: an
/// original the module cannot read or cut itself is stored uncut (`cut: "pending"`). `stripped`
/// and `parts` (only together and with `upload`) are a transition for earlier importers that cut
/// large mails themselves; they are not part of the contract for importers.
///
/// Into a mailbox that is a channel of `dms`, the caller must be allowed to deliver into it
/// (`dms:mayIngest`, in the caller's identity: create mails and attachments in every room of the
/// channel's `ingestRooms`; no read right needed, an importer may be blind); into one not adopted
/// yet, the caller must read it and may create mails and attachments beside it. A refused caller
/// who cannot read the mailbox gets `mail.not_a_mailbox`, as for an unknown id; one who can gets
/// `mail.not_importer`. Rights are checked before the state: a `paused` channel answers
/// `dms.channel_paused`, a `retired` one `dms.channel_retired` (both 409), as the `import` of `dms`.
pub fn import(host: &dyn Host, params: &Value) -> Result<Value, String> {
    // when the call began: the reading of a delivery report counts from here
    let started = host.now();
    let (room, target) = match (str_param(params, "mailbox"), str_param(params, "room")) {
        (Some(_), Some(_)) => {
            return Err(bad(
                "room",
                "give either mailbox or room, not both",
                "the mail goes to the room of the mailbox; leave out room",
            ));
        }
        (Some(mb), None) => {
            // read as the carrier: an importer may be blind (deliver without reading the mailbox).
            // A caller who cannot read the mailbox learns nothing from a refusal: unknown, not a
            // mailbox and not allowed answer alike
            let mine = host.get(mb).ok();
            let readable = mine.as_ref().is_some_and(|v| part(v, MAILBOX).is_some());
            let unknown = || {
                error(
                    "mail.not_a_mailbox",
                    "the mailbox cannot be read",
                    json!({ "id": mb, "hint": "give the id of a mailbox you can read" }),
                )
            };
            let view = host
                .get_as_system(mb)
                .or_else(|_| host.get(mb))
                .map_err(|_| unknown())?;
            if part(&view, MAILBOX).is_none() {
                if mine.is_none() {
                    return Err(unknown());
                }
                return Err(error(
                    "mail.not_a_mailbox",
                    "the object is not a mailbox",
                    json!({ "id": mb, "hint": "give the id of a mail:Mailbox" }),
                ));
            }
            let refused = || {
                if readable {
                    error(
                        "mail.not_importer",
                        "you may not store mails in this mailbox",
                        json!({ "id": mb, "hint": "ask for the profile importer (or fetcher) in the room of the mailbox" }),
                    )
                } else {
                    unknown()
                }
            };
            // written as the carrier below. The rights come first, then the state. A mailbox that
            // is a channel of `dms`: the caller must be allowed to deliver into it (`dms:mayIngest`
            // in the caller's identity, the same check as the channel lists of `dms`: create mails
            // and attachments in every room the import creates in; no read right needed). A
            // mailbox not adopted yet: the caller must read it and be allowed to create mails and
            // attachments in its room (profile importer or fetcher there)
            let channel = part(&view, crate::channel::CHANNEL).is_some();
            let allowed = if channel && host.offers(crate::channel::MAY_INGEST) {
                let id = view.get("id").and_then(Value::as_str).unwrap_or(mb);
                host.call(crate::channel::MAY_INGEST, &json!({ "channel": id }))?
                    .get("ok")
                    .and_then(Value::as_bool)
                    == Some(true)
            } else {
                // asked at the mailbox's room, not beside the mailbox (which since WIT 0.10 means
                // every room it lies in, its work room included)
                readable
                    && crate::work::may_create_at_mailbox(host, mb, "create@mail:Mail")?
                    && crate::work::may_create_at_mailbox(host, mb, "create@mail:MailAttachment")?
            };
            if !allowed {
                // a reader refused by a protection of the mailbox's room gets the kernel's
                // `room.protected`, not `mail.not_importer`
                // (for a mailbox of a mailbox connection also `mail-private`, where its mails
                // are created)
                if readable
                    && let Some(e) =
                        crate::protect::mailbox_refusal(host, mb, &view, "create@mail:Mail", mb)
                {
                    return Err(e);
                }
                return Err(refused());
            }
            crate::channel::refuse_import(mb, crate::channel::state(&view).as_deref())?;
            // the room as the carrier reads it: the kernel hides it from a caller without an
            // assignment in it
            let room = crate::work::mailbox_home(host, mb, &view).ok_or_else(|| {
                error(
                    "mail.not_a_mailbox",
                    "the mailbox has no room",
                    json!({ "id": mb, "hint": "ask a mailbox administrator to link the mailbox to its room (linkMailboxRoom)" }),
                )
            })?;
            // the mailbox of a mailbox connection lies in its room below the connection's room
            // and in `mail-private`; its mails are created in `mail-private` and placed in its room
            let private = part(&view, MAILBOX)
                .and_then(|a| a.get("connection"))
                .and_then(Value::as_str)
                .is_some_and(|c| !c.is_empty());
            (room, Some((mb.to_string(), private)))
        }
        (None, Some(r)) => (r.to_string(), None),
        (None, None) => {
            return Err(bad(
                "mailbox",
                "mailbox (or room) is required",
                "give the id of the target mailbox",
            ));
        }
    };
    let upload = str_param(params, "upload");
    let stripped = str_param(params, "stripped");
    let parts = externals(params)?;
    if upload.is_some() && str_param(params, "base64").is_some() {
        return Err(bad(
            "base64",
            "give either upload or base64, not both",
            "send the original once, preferably as upload",
        ));
    }
    if stripped.is_some() && parts.is_empty() {
        return Err(bad(
            "parts",
            "stripped needs parts (the large parts uploaded separately)",
            "name the cut parts in parts, or send the complete original as upload without stripped",
        ));
    }
    {
        let mut handles: Vec<&str> = upload.into_iter().chain(stripped).collect();
        handles.extend(parts.values().map(|e| e.upload.as_str()));
        let mut sorted = handles.clone();
        sorted.sort_unstable();
        sorted.dedup();
        if sorted.len() != handles.len() {
            return Err(bad(
                "parts",
                "the same upload handle is given twice",
                "every upload (original, stripped copy, each part) needs its own handle",
            ));
        }
    }
    if !parts.is_empty() && stripped.is_none() {
        return Err(bad(
            "stripped",
            "parts need stripped (the original without the bodies of the large parts)",
            "upload the stripped copy and give its handle",
        ));
    }
    if stripped.is_some() && upload.is_none() {
        return Err(bad(
            "upload",
            "stripped needs upload (the complete original)",
            "upload the complete original and give its handle",
        ));
    }
    let received_at = match str_param(params, "receivedAt") {
        None => None,
        Some(s) => Some(
            DateTime::parse_from_rfc3339(s)
                .map_err(|_| {
                    bad(
                        "receivedAt",
                        "receivedAt is not an RFC 3339 time",
                        "for example 2026-11-26T09:00:00Z",
                    )
                })?
                .with_timezone(&Utc),
        ),
    };
    let filename = str_param(params, "filename")
        .and_then(clean::filename)
        .unwrap_or_else(|| "mail.eml".to_string());
    let folder = str_param(params, "folder")
        .map(clean::line)
        .filter(|s| !s.is_empty());
    let folder_use = crate::direction::folder_use_param(params)?;
    crate::source::origin_param(params)?;
    let given = crate::direction::direction_param(params)?;
    let flags: Vec<String> = params
        .get("flags")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(clean::line)
                .filter(|s| !s.is_empty())
                .take(clean::MAX_ADDRESSES)
                .collect()
        })
        .unwrap_or_default();

    let mailbox = target.as_ref().map(|(m, _)| m.clone());
    let private = target.as_ref().is_some_and(|(_, p)| *p);
    let create_room = if private {
        crate::work::room_id(host, crate::work::PRIVATE_ROOM)?
    } else {
        room.clone()
    };
    let system = mailbox.is_some();
    let mine = crate::direction::mine_at(host, mailbox.as_deref());
    let direction = given.map(|d| (d, crate::direction::BY_IMPORTER));
    let message_id = str_param(params, "messageId")
        .map(clean::line)
        .filter(|s| !s.is_empty());
    // an original the module cannot read or cut itself is stored uncut for the cutting drone
    // (only a complete original given as upload: its ticket is attached as it is)
    let uncut = |ticket: &str| {
        crate::uncut::import_uncut(
            host,
            &crate::uncut::Uncut {
                create_room: &create_room,
                room: &room,
                also: private.then_some(room.as_str()),
                mailbox: mailbox.as_deref(),
                system,
                ticket,
                filename: &filename,
                folder: folder.as_deref(),
                folder_use,
                direction,
                mine: &mine,
                flags: &flags,
                received_at,
                message_id: message_id.as_deref(),
            },
            params,
        )
    };
    let original: Vec<u8> = match (upload, stripped, str_param(params, "base64")) {
        (Some(_), Some(s), _) => read_upload(host, s)?,
        (Some(u), None, _) => match read_upload(host, u) {
            Ok(b) if b.len() > MAX_ORIGINAL => return uncut(u),
            Ok(b) => b,
            Err(e) if crate::uncut::cut_by_drone(&e) => return uncut(u),
            Err(e) => return Err(e),
        },
        (None, _, Some(encoded)) => {
            let cleaned: String = encoded
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect();
            if cleaned.len() / 4 * 3 > MAX_ORIGINAL + 3 {
                return Err(too_large(None));
            }
            B64.decode(cleaned.as_bytes()).map_err(|e| {
                error(
                    "mail.bad_base64",
                    "base64 cannot be decoded",
                    json!({ "reason": e.to_string(), "hint": "send standard base64 (RFC 4648)" }),
                )
            })?
        }
        (None, _, None) => {
            return Err(bad(
                "upload",
                "upload (the handle of the original) or base64 is required",
                "upload the message and give its handle",
            ));
        }
    };
    if original.len() > MAX_ORIGINAL {
        return Err(too_large(Some(original.len())));
    }
    // a message without Received and Date is taken with the time of its import (a warning), not
    // refused: the importer could not have done better
    let read = match parse::parse_with(&original, received_at, &parts) {
        Err(e)
            if received_at.is_none()
                && crate::mailbox::error_id(&e).as_deref() == Some("mail.no_date") =>
        {
            parse::parse_with(&original, Some(host.now()), &parts).map(|mut p| {
                p.warnings.push(parse::Warning {
                    id: "mail.no_date",
                    detail: "neither Received nor Date: the time of the import counts".into(),
                });
                p
            })
        }
        other => other,
    };
    // what the module's own reading cannot take (unparsable, too many parts, too deep) is stored
    // uncut for the cutting drone; an original given as base64 gets an upload of its own first
    let parsed = match read {
        Ok(p) => p,
        Err(e) if stripped.is_none() && crate::uncut::cut_by_drone(&e) => match upload {
            Some(u) => return uncut(u),
            None if host.uploads() => {
                let ticket = if system {
                    host.put_upload_as_system(&original, "message/rfc822", &filename)?
                } else {
                    host.put_upload(&original, "message/rfc822", &filename)?
                };
                return uncut(&ticket);
            }
            None => return Err(e),
        },
        Err(e) => return Err(e),
    };
    let key = parsed.mail.key.clone().unwrap_or_default();
    let dup = duplicates(host, &key, &room, system)?;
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

    let placement = Placement {
        room: &create_room,
        mailbox: mailbox.as_deref(),
        folder: folder.as_deref(),
        folder_use,
        direction,
        mine: &mine,
        flags: &flags,
        filename: &filename,
        original_upload: upload,
        duplicate_of: original_id.as_deref(),
        system,
    };
    let Ops {
        ops,
        top,
        embedded,
        external,
        tnef,
    } = import_ops(host, &parsed, &placement)?;
    let ops = if system {
        parts_follow(ops, &create_room, private.then_some(room.as_str()))
    } else {
        ops
    };
    // The check above catches every duplicate stored before; an import of the same mail running
    // at the same moment is not seen (the key is not declared unique per room, as a mail also
    // lies in work rooms shared by mailboxes). Into a mailbox the module writes as the carrier,
    // after the right check above: the caller may be a fetching drone that reads no mails.
    let created = if system {
        host.order_as_system(&ops)?
    } else {
        host.order(&ops)?
    };
    check_external(host, &created, &external, system)?;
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
    let warnings: Vec<Value> = parsed
        .warnings
        .iter()
        .map(|w| json!({ "error_id": w.id, "params": { "detail": w.detail } }))
        .collect();
    let mail = id("m")?;
    let tnef = tnef.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()?;
    let settled = settle(
        host,
        params,
        &Settle {
            mail: &mail,
            room: &create_room,
            mailbox: mailbox.as_deref(),
            folder: folder.as_deref(),
            filename: &filename,
            tnef: &tnef,
            recheck: stripped.is_some(),
            uncut: false,
        },
    )?;
    let mut out = json!({
        "mail": mail,
        "attachments": top.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()?,
        "embedded": embedded.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()?,
        "duplicateOf": original_id,
        "frozen": false,
        "waiting": settled.waiting,
        "warnings": warnings,
    });
    if stripped.is_some() {
        out["recheck"] = json!(mail);
    }
    // a delivery status notification arriving in a mailbox: its bounces are recorded at the mail
    // it reports on, when the module sent that mail from this mailbox
    if let Some(mb) = mailbox.as_deref()
        && let Some(d) = crate::dsn::record(host, &original, mb, &mail, started)
    {
        out["dsn"] = d;
    }
    if let Some(p) = settled.archive_pdf {
        out["archivePdf"] = json!(p);
    }
    Ok(out)
}

/// What `settle` needs of an import.
pub(crate) struct Settle<'a> {
    pub mail: &'a str,
    /// the room the mail was created in (its archive PDF, when one comes along, goes there too)
    pub room: &'a str,
    pub mailbox: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub filename: &'a str,
    /// the TNEF attachments the import stored (ids)
    pub tnef: &'a [String],
    /// read from a stripped copy: the mail is re-checked against its original
    pub recheck: bool,
    /// stored uncut, with its cut record
    pub uncut: bool,
}

/// What `settle` did: what the mail waits for (`cut`, `tnef`, `recheck` or `archive`, its work),
/// and the archive PDF the importer brought.
pub(crate) struct Settled {
    pub waiting: Option<&'static str>,
    pub archive_pdf: Option<String>,
}

/// After the import's order, as the carrier in a further order of the same operation (atomic with
/// the store: any error returned here aborts the whole import). The mail stays open (it freezes
/// when its work is done, by the module's schedule) and gets: `mail:Imported` (the way `origin`,
/// the mailbox's account, the folder or file name, the time); `archive` as the importer gives it
/// (`archive: false`, else missing: wanted); a `mail:TnefOrder` at each TNEF attachment; a
/// `mail:RecheckOrder` when it was read from a stripped copy; and, when no such work is left (in
/// every folder), its `mail:ArchiveOrder`, unless the importer brought the
/// archive PDF (`archivePdf {ticket, sha256}`), which is stored at once.
pub(crate) fn settle(host: &dyn Host, params: &Value, s: &Settle<'_>) -> Result<Settled, String> {
    // free text (checked by `import` before anything was stored); `import` when it names none
    let via = crate::source::origin_param(params)?.unwrap_or_else(|| "import".to_string());
    let account = s.mailbox.and_then(|mb| {
        host.get_as_system(mb).ok().and_then(|v| {
            part(&v, MAILBOX)
                .and_then(|a| a.get("account"))
                .and_then(Value::as_str)
                .map(String::from)
        })
    });
    let path = match s.folder {
        Some(f) => f.to_string(),
        None => s.filename.to_string(),
    };
    let archive_flag = match params.get("archive") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => {
            return Err(bad(
                "archive",
                "archive must be true or false",
                "leave it out to have an archive PDF made",
            ));
        }
    };
    let brought = crate::archive::brought_pdf(params)?;
    // a mail that will freeze must lie where the carrier may freeze it, or it would stay open for
    // good: refused, which aborts the whole import (nothing stays stored)
    if !host.may_as_system(s.mail, crate::freeze::FREEZE_MAIL)? {
        return Err(crate::freeze::cannot_freeze(s.mail));
    }
    let mut ops = vec![crate::inbox::imported_op(
        host,
        s.mail,
        &via,
        account.as_deref(),
        Some(&path),
    )];
    if archive_flag == Some(false) {
        ops.push(json!({ "op": "update", "id": s.mail, "types": { MAIL: { "archive": false } } }));
    }
    for a in s.tnef {
        ops.push(crate::inbox::order_op(host, a, crate::inbox::TNEF_ORDER));
    }
    if s.recheck {
        ops.push(crate::inbox::order_op(
            host,
            s.mail,
            crate::inbox::RECHECK_ORDER,
        ));
    }
    let pending = s.uncut || s.recheck || !s.tnef.is_empty();
    let mut waiting = if s.uncut {
        Some("cut")
    } else if !s.tnef.is_empty() {
        Some("tnef")
    } else if s.recheck {
        Some("recheck")
    } else {
        None
    };
    // a mail stored now has its original and is neither frozen nor rendered: with nothing else
    // to wait for, it gets its archive order in the same order (unless a PDF came along)
    if brought.is_none() && !pending && archive_flag != Some(false) {
        ops.push(crate::inbox::order_op(
            host,
            s.mail,
            crate::inbox::ARCHIVE_ORDER,
        ));
        waiting = Some("archive");
    }
    if let Some(b) = &brought {
        ops.extend(crate::archive::brought_ops(host, s.mail, s.room, b)?);
    }
    let created = host.order_as_system(&Value::Array(ops))?;
    let archive_pdf = brought.as_ref().and_then(|_| {
        created
            .get(crate::archive::brought_ref(s.mail))
            .and_then(Value::as_str)
            .map(String::from)
    });
    Ok(Settled {
        waiting,
        archive_pdf,
    })
}

/// The operations of an import, followed by taking the attachments and nested mails (parts of the
/// mail) out of the room they were created in, so they lie only where their mail lies and follow
/// it when it moves; with `also`, the mail is placed in that room too (its parts follow).
pub(crate) fn parts_follow(ops: Value, created_in: &str, also: Option<&str>) -> Value {
    let mut list = match ops {
        Value::Array(a) => a,
        other => return other,
    };
    let parts: Vec<Value> = list
        .iter()
        .filter(|o| o["op"] == "create")
        .filter_map(|o| o["ref"].as_str())
        .filter(|r| *r != "m")
        .map(|r| json!({ "op": "remove", "id": r, "room": created_in }))
        .collect();
    if let Some(room) = also {
        list.push(json!({ "op": "place", "id": "m", "room": room }));
    }
    list.extend(parts);
    Value::Array(list)
}

/// The bytes behind an upload handle. Errors of the kernel about the handle (`upload.not_found`,
/// `upload.consumed`, …) come back unchanged, so they keep their status and hint; a handle larger
/// than module code may read becomes `mail.too_large` with the way out for large mails.
fn read_upload(host: &dyn Host, handle: &str) -> Result<Vec<u8>, String> {
    host.upload(handle).map_err(|e| {
        let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
        if kernel.get("error_id").and_then(Value::as_str) == Some("module.content_too_large") {
            return too_large(None);
        }
        e
    })
}

/// An original to parse larger than the module reads, given inline as `base64` (or a `stripped`
/// copy of the transition): only a complete upload can be stored uncut for the cutting drone, so
/// the hint names `upload` (which takes any size).
fn too_large(size: Option<usize>) -> String {
    error(
        "mail.too_large",
        "the original to parse is larger than module code can read",
        json!({ "limit": MAX_ORIGINAL, "size": size, "hint": "upload the original and give its handle as upload: an upload takes any size" }),
    )
}
