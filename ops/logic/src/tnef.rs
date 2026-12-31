//! TNEF (`winmail.dat`): Outlook packs attachments and an RTF body into one attachment. A worker
//! outside the module unpacks it; the module hands out the job (`tnefJob`), stores the unpacked
//! files as attachments of the same mail (`addTnefParts`), which ends the attachment's order
//! (`mail:TnefOrder`); failed attempts the worker reports to the kernel. It never parses TNEF
//! itself.

use serde_json::{Map, Value, json};

use crate::archive::{bad, order_checked, short, stamp, str_param};
use crate::import::part;
use crate::inbox::TNEF_ORDER;
use crate::{
    ATTACHMENT, DOCUMENT, Host, LINK_ATTACHMENT, LINK_FROM_TNEF, MAIL, TEXT_HTML, TEXT_MD,
    TEXT_TXT, clean, error,
};

/// Most parts stored in one call.
pub const MAX_PARTS: usize = 100;
/// Most attachments a mail gets in all through TNEF parts: none are stored beyond this count of
/// attachments (also the most the kernel lists per reference end, so the parts of one TNEF
/// attachment can always be compared).
pub const MAX_MAIL_ATTACHMENTS: usize = 100;
/// Depth from which a TNEF part is not unpacked again (as in the filter `needsTnef`).
pub const MAX_DEPTH: u64 = 2;
/// Largest body text taken, in bytes.
const MAX_BODY: usize = 4 * 1024 * 1024;

const TNEF_TYPES: [&str; 3] = [
    "application/ms-tnef",
    "application/vnd.ms-tnef",
    "application/x-tnef",
];

/// The TNEF attachment with its attributes, readable by the caller: those of `mail:MailAttachment`
/// and, where it has none of the name, those of its document part (`title`, `documentDate`).
fn attachment(host: &dyn Host, id: &str) -> Result<(Value, Map<String, Value>), String> {
    let view = host.get(id)?;
    let mut attrs = part(&view, ATTACHMENT).cloned().ok_or_else(|| error("mail.not_tnef", "the object is not an attachment of a mail", json!({ "id": id, "hint": "give the id of a mail:MailAttachment taken from the filter readyToTnef" })))?;
    if let Some(doc) = part(&view, DOCUMENT) {
        for (k, v) in doc {
            attrs.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok((view, attrs))
}

fn media(view: &Value) -> String {
    view.get("content")
        .and_then(|c| c.get("mediaType"))
        .and_then(Value::as_str)
        .map(|m| {
            m.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default()
}

/// Whether the attachment is TNEF as the filter `needsTnef` sees it: by media type, or as
/// `application/octet-stream` named `winmail.dat`.
fn is_tnef(view: &Value, attrs: &Map<String, Value>) -> bool {
    tnef_by_media(&media(view), attrs.get("title").and_then(Value::as_str))
}

/// `is_tnef` for a media type (without parameters, lower case or not) and a file name.
pub(crate) fn tnef_by_media(media: &str, title: Option<&str>) -> bool {
    let m = media
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    TNEF_TYPES.contains(&m.as_str())
        || (m == "application/octet-stream"
            && title.is_some_and(|t| matches!(t, "winmail.dat" | "WINMAIL.DAT" | "Winmail.dat")))
}

/// Whether an attachment (its view, read as the carrier) waited for the TNEF worker the way earlier
/// versions let it wait: TNEF, not unpacked (or only in part), not too deep, and no order yet.
pub(crate) fn stock_waits(view: &Value) -> bool {
    let Some(mut attrs) = part(view, ATTACHMENT).cloned() else {
        return false;
    };
    if let Some(doc) = part(view, DOCUMENT) {
        for (k, v) in doc {
            attrs.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    let unpacked = matches!(
        attrs.get("tnefStatus").and_then(Value::as_str),
        Some("ok" | "skipped")
    );
    let deep = attrs.get("tnefDepth").and_then(Value::as_u64).unwrap_or(0) >= MAX_DEPTH;
    is_tnef(view, &attrs) && !unpacked && !deep && !waits(view)
}

fn depth(attrs: &Map<String, Value>) -> u64 {
    attrs.get("tnefDepth").and_then(Value::as_u64).unwrap_or(0)
}

/// Whether an attachment waits for the TNEF worker: it carries `mail:TnefOrder`.
pub(crate) fn waits(view: &Value) -> bool {
    part(view, TNEF_ORDER).is_some()
}

fn not_waiting(id: &str, attrs: &Map<String, Value>) -> String {
    error(
        "mail.not_waiting",
        "the attachment does not wait for the TNEF worker",
        json!({ "id": id, "tnefStatus": attrs.get("tnefStatus"), "hint": "nothing to report: it carries no order to unpack it (unpacked, or its failure was discarded)" }),
    )
}

/// The right of the TNEF worker at an attachment: it locks the order by it.
pub const MAY_LOCK: &str = "write@mail:TnefOrder";

/// The caller must be the TNEF worker of the attachment: the attachment is TNEF, carries its order
/// (`mail.not_waiting` otherwise), and the caller holds `write` on the order (profile
/// `tnefReader`, which holds it only to lock it).
fn check_worker(
    host: &dyn Host,
    id: &str,
    view: &Value,
    attrs: &Map<String, Value>,
) -> Result<(), String> {
    if !is_tnef(view, attrs) {
        return Err(error(
            "mail.not_tnef",
            "the attachment is not TNEF",
            json!({ "id": id, "mediaType": media(view), "hint": "give an attachment taken from the filter readyToTnef" }),
        ));
    }
    let sv = host.get_as_system(id).unwrap_or_else(|_| view.clone());
    if !waits(&sv) {
        return Err(not_waiting(id, attrs));
    }
    if !host.may(id, MAY_LOCK)? {
        return Err(crate::protect::or_refused(
            host,
            id,
            MAY_LOCK,
            error(
                "mail.not_tnef_worker",
                "the attachment does not wait for parts from you",
                json!({ "id": id, "hint": "report only attachments taken from the filter readyToTnef, as the TNEF worker" }),
            ),
        ));
    }
    Ok(())
}

/// The mail the TNEF attachment belongs to and its top mail, read as carrier `system` (the checks
/// must not depend on what the caller reads).
struct Owner {
    mail: String,
    mail_view: Value,
    top: String,
    top_view: Value,
}

/// The mail the TNEF attachment belongs to, read as carrier `system`, with its top mail. Only the
/// attachments of received mails are unpacked (`mail.not_waiting` otherwise, as the filter
/// `tnefOpen`): those of drafts, queued and failed mails are the sender's, and a sent mail's are
/// left at `sent`.
fn owning_mail(host: &dyn Host, id: &str, view: &Value) -> Result<Owner, String> {
    // an attachment that points to two mails (in the middle of an order) is unpacked for neither
    let mail = crate::freeze::one_ref(view, "mail")
        .map_err(|_| {
            error(
                "mail.not_tnef",
                "the attachment points to more than one mail",
                json!({ "id": id, "end": "mail", "hint": "try again once the order that links it has ended" }),
            )
        })?
        .ok_or_else(|| {
            error(
                "mail.not_tnef",
                "the attachment belongs to no mail",
                json!({ "id": id, "hint": "give an attachment of a mail" }),
            )
        })?;
    let mail_view = host.get_as_system(&mail)?;
    if part(&mail_view, MAIL).is_none() {
        return Err(error(
            "mail.not_tnef",
            "the attachment belongs to no mail",
            json!({ "id": id, "mail": mail, "hint": "give an attachment of a mail" }),
        ));
    }
    let (top, top_view) = crate::freeze::top_mail(host, &mail)?;
    if crate::freeze::mail_attr(&top_view, "sendStatus").is_some()
        || crate::freeze::is_frozen(&top_view)
    {
        return Err(error(
            "mail.not_waiting",
            "the mail is not a received mail waiting for its TNEF parts",
            json!({ "id": id, "hint": "only TNEF attachments of received mails are unpacked, before the mail is frozen" }),
        ));
    }
    Ok(Owner {
        mail,
        mail_view,
        top,
        top_view,
    })
}

/// After a report on TNEF attachment `id` (`still`: it waits further; `new_waiting`: local names
/// of new parts that are TNEF themselves): the operations that detach the attachment's order once
/// it is done, give the new TNEF parts orders of their own, and, when no inbox work of the top mail
/// is left, give the mail its archive order (`inbox::inbox_done_ops`; the mail freezes later, by
/// the module's schedule). Answers the operations and whether the inbox work of the mail is done.
fn after_report(
    host: &dyn Host,
    id: &str,
    owner: &Owner,
    still: bool,
    new_waiting: &[String],
) -> Result<(Vec<Value>, bool), String> {
    let mut ops = vec![];
    if !still {
        ops.push(json!({ "op": "detach", "id": id, "type": TNEF_ORDER }));
    }
    for r in new_waiting {
        ops.push(crate::inbox::order_op(host, r, TNEF_ORDER));
    }
    let others = crate::inbox::inbox_pending(host, &owner.top, &owner.top_view, &[id])?;
    if still || !new_waiting.is_empty() || others {
        return Ok((ops, false));
    }
    ops.extend(crate::inbox::inbox_done_ops(
        host,
        &owner.top,
        &owner.top_view,
        false,
    ));
    Ok((ops, true))
}

fn sha_of(view: &Value) -> Option<String> {
    view.get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// `tnefJob {id}`: `{worker: "tnef", task: {}, inputs: [{name: "tnef", object, sha256}]}` for a TNEF
/// attachment the caller can read that still waits (else `mail.not_waiting`). It reads only.
pub fn tnef_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the TNEF attachment) is required",
            "give the id of an attachment from readyToTnef",
        )
    })?;
    let (view, attrs) = attachment(host, &id)?;
    if !is_tnef(&view, &attrs) {
        return Err(error(
            "mail.not_tnef",
            "the attachment is not TNEF",
            json!({ "id": id, "mediaType": media(&view), "hint": "give an attachment taken from the filter readyToTnef" }),
        ));
    }
    if !waits(&host.get_as_system(&id).unwrap_or_else(|_| view.clone())) {
        return Err(not_waiting(&id, &attrs));
    }
    owning_mail(host, &id, &view)?;
    let sha = sha_of(&view).ok_or_else(|| {
        error(
            "mail.no_content",
            "the attachment has no content",
            json!({ "final": true, "id": id, "hint": "only attachments with content can be unpacked" }),
        )
    })?;
    Ok(
        json!({ "worker": "tnef", "task": {}, "inputs": [ { "name": "tnef", "object": id, "sha256": sha } ] }),
    )
}

/// One part as given: upload handle, cleaned file name, media type, sha256 (lower case).
struct Part {
    upload: String,
    filename: String,
    media_type: String,
    sha256: String,
}

/// Without the controls that turn the direction of text (a name such as `invoice\u{202E}fdp.exe`
/// would show as `invoiceexe.pdf`).
fn no_bidi(s: &str) -> String {
    s.chars().filter(|c| !matches!(*c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')).collect()
}

/// Whether a stored part name stands for the given one: the same, or made unique from it
/// (`name_2.ext`).
fn same_name(stored: &str, given: &str) -> bool {
    if stored.eq_ignore_ascii_case(given) {
        return true;
    }
    let split = |n: &str| match n.rfind('.') {
        Some(i) if i > 0 => (n[..i].to_string(), n[i..].to_string()),
        _ => (n.to_string(), String::new()),
    };
    let ((ss, se), (gs, ge)) = (split(stored), split(given));
    // `unique` may have cut the stem to keep `stem_n.ext` within MAX_FILENAME
    let cut = stored.len() + 8 >= clean::MAX_FILENAME;
    se.eq_ignore_ascii_case(&ge)
        && ss.rsplit_once('_').is_some_and(|(s, n)| {
            !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_digit())
                && (s.eq_ignore_ascii_case(&gs)
                    || (cut && gs.to_lowercase().starts_with(&s.to_lowercase())))
        })
}

fn parts(params: &Value) -> Result<Vec<Part>, String> {
    let list = match params.get("parts") {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(Value::Array(l)) => l,
        Some(_) => {
            return Err(bad(
                "parts",
                "parts must be a list",
                "give a list of {upload, filename, mediaType, size, sha256}",
            ));
        }
    };
    if list.len() > MAX_PARTS {
        return Err(error(
            "mail.too_many_parts",
            "too many parts in one call",
            json!({ "limit": MAX_PARTS, "hint": "store the first ones with outcome partial and the rest in a further call" }),
        ));
    }
    let mut out = Vec::new();
    for (i, p) in list.iter().enumerate() {
        let upload = p
            .get("upload")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .ok_or_else(|| {
                bad(
                    &format!("parts[{i}].upload"),
                    "each part needs its upload handle",
                    "upload the file and give its handle unchanged",
                )
            })?;
        // stored as the kernel compares media types: lower case, without parameters
        let media_type = p
            .get("mediaType")
            .and_then(Value::as_str)
            .map(|m| clean::line(m.split(';').next().unwrap_or("")).to_ascii_lowercase())
            .filter(|s| s.contains('/') && s.len() <= 200)
            .unwrap_or_else(|| "application/octet-stream".into());
        let sha256 = p
            .get("sha256")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| {
                bad(
                    &format!("parts[{i}].sha256"),
                    "each part needs the sha256 of its file (64 hex digits)",
                    "give the hash of the unpacked file",
                )
            })?;
        // a part without a usable name is named by its hash, so a continued call names it alike
        let filename = p
            .get("filename")
            .and_then(Value::as_str)
            .map(no_bidi)
            .as_deref()
            .and_then(clean::filename)
            .unwrap_or_else(|| format!("part-{}", &sha256[..8]));
        out.push(Part {
            upload,
            filename,
            media_type,
            sha256,
        });
    }
    Ok(out)
}

/// Whether the object has a body text (`txt`, `html` or `md`). A text that does not exist reads as
/// `text.none` (`object.not_found` from older kernels).
/// Read as the caller: the worker reads the mail and its texts (profile `tnefReader`).
fn has_body(host: &dyn Host, id: &str) -> Result<bool, String> {
    for t in [TEXT_TXT, TEXT_HTML, TEXT_MD] {
        match host.text(id, t) {
            Ok(s) if !s.trim().is_empty() => return Ok(true),
            Ok(_) => {}
            Err(e)
                if matches!(
                    crate::mailbox::error_id(&e).as_deref(),
                    Some("text.none" | "object.not_found")
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// `addTnefParts {id, status: "done", sha256, outcome, parts: [{upload, filename, mediaType?,
/// size?, sha256}], body?: {md}, note?, toolVersion?}`: stores each part as a `mail:MailAttachment`
/// of the TNEF attachment's mail, in the mail's room, with `fromTnef` and `tnefDepth`; a part with
/// the same file name and sha256 that the TNEF attachment already has is skipped (a repeated or
/// continued call). `body.md` (the RTF body) becomes the text `md` of the TNEF
/// attachment, and of the mail when it has none of `txt`, `html` and `md`. `outcome` (`ok`,
/// `partial`, `skipped`) goes to `tnefStatus`, `note` to `tnefNote`; `ok` and `skipped` detach the
/// attachment's `mail:TnefOrder`, `partial` keeps it; a `partial` report that adds no new part
/// and no new body is refused with `mail.no_progress` (report that attempt with the kernel's
/// `fail`). A new part that is TNEF itself (depth below
/// 2) gets an order of its own. When no inbox work of the top mail is left, the same order gives
/// it its archive order (`inboxDone`); the mail freezes later, by the module's schedule. `sha256` is the hash
/// of the TNEF the parts come from; when the attachment's content has changed since, nothing is
/// stored (`mail.content_changed`). Written as carrier `system` in one order, expecting the version
/// of the attachment it checked, and of the mail when the order writes to it or links parts to it; the order assigns the caller's
/// uploads itself, which uses them up. A name another part has already gets `_2`, `_3`; a mail gets
/// parts only up to MAX_MAIL_ATTACHMENTS attachments, parts beyond are counted in `dropped` and end
/// the unpacking (`ok`, with a note). The caller holds `write` on the order (profile `tnefReader`).
/// Returns `{id, mail, parts, skipped, outcome, bodyToMail, frozen: false, inboxDone, dropped}`.
pub fn add_tnef_parts(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id")
        .or_else(|| str_param(params, "tnef"))
        .ok_or_else(|| {
            bad(
                "id",
                "id (the TNEF attachment) is required",
                "give the id of the attachment the job was for",
            )
        })?;
    if let Some(s) = str_param(params, "status")
        && s != "done"
    {
        return Err(bad(
            "status",
            "status must be done",
            "report failed attempts to the kernel (fail on mail:TnefOrder)",
        ));
    }
    let outcome = match str_param(params, "outcome").as_deref() {
        Some(o @ ("ok" | "partial" | "skipped")) => o.to_string(),
        None => "ok".into(),
        Some(_) => {
            return Err(bad(
                "outcome",
                "outcome must be ok, partial or skipped",
                "give ok, partial (parts missing) or skipped (no TNEF to unpack)",
            ));
        }
    };
    let from = str_param(params, "sha256").ok_or_else(|| {
        bad(
            "sha256",
            "sha256 (of the TNEF the parts come from) is required",
            "give the sha256 tnefJob gave",
        )
    })?;
    let given = parts(params)?;
    let (view, attrs) = attachment(host, &id)?;
    // the mail first: a draft's attachment is not waiting, whoever asks
    let owner = owning_mail(host, &id, &view)?;
    let (mail, mail_view) = (owner.mail.clone(), owner.mail_view.clone());
    check_worker(host, &id, &view, &attrs)?;
    let current = sha_of(&view);
    if !current
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case(&from))
    {
        return Err(error(
            "mail.content_changed",
            "the TNEF changed after the job was handed out",
            json!({ "id": id, "sha256": from, "current": current, "hint": "take a new job with tnefJob" }),
        ));
    }
    let room = crate::freeze::room_of_mail(host, &mail_view).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the mail has no room",
            json!({ "id": mail, "hint": "give an attachment of a mail you can read" }),
        )
    })?;
    let mut handles: Vec<&str> = given.iter().map(|p| p.upload.as_str()).collect();
    handles.sort_unstable();
    if handles.windows(2).any(|w| w[0] == w[1]) {
        return Err(bad(
            "parts",
            "an upload handle is given twice",
            "upload each part on its own",
        ));
    }

    // room left at the mail (read as system): a mail gets TNEF parts only up to
    // MAX_MAIL_ATTACHMENTS attachments in all, which also keeps the parts of one TNEF attachment
    // within what the kernel lists
    let truncated = |v: &Value, end: &str| {
        v.get("referencesTruncated")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|e| e.as_str() == Some(end)))
    };
    let count = mail_view
        .get("references")
        .and_then(|r| r.get("attachments"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let mut free = if truncated(&mail_view, "attachments") {
        0
    } else {
        MAX_MAIL_ATTACHMENTS.saturating_sub(count)
    };
    // parts there already, by file name and sha256 (the ids from the attachment as the caller
    // reads it, each part read as system)
    let mut have: Vec<(String, String)> = Vec::new();
    let earlier: Vec<String> = view
        .get("references")
        .and_then(|r| r.get("tnefParts"))
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    if truncated(&view, "tnefParts") {
        free = 0;
    }
    for p in earlier.iter().filter(|_| !given.is_empty()) {
        let v = host.get_as_system(p)?;
        let c = v.get("content");
        let name = c
            .and_then(|c| c.get("filename"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let sha = c
            .and_then(|c| c.get("sha256"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        have.push((name, sha));
    }

    let date = attrs.get("documentDate").cloned();
    let level = depth(&attrs) + 1;
    let mut ops: Vec<Value> = Vec::new();
    let mut made: Vec<String> = Vec::new();
    let mut new_waiting: Vec<String> = Vec::new();
    let mut skipped = 0usize;
    let mut dropped = 0usize;
    for (i, p) in given.iter().enumerate() {
        if have
            .iter()
            .any(|(n, s)| same_name(n, &p.filename) && *s == p.sha256)
        {
            skipped += 1;
            continue;
        }
        if free == 0 {
            dropped += 1;
            continue;
        }
        free -= 1;
        // a name another part of this TNEF attachment has already gets `_2`, `_3`, ...
        let mut names: Vec<String> = have.iter().map(|(n, _)| n.clone()).collect();
        names.push(p.filename.clone());
        let name = clean::unique(&names)
            .pop()
            .unwrap_or_else(|| p.filename.clone());
        have.push((name.clone(), p.sha256.clone()));
        let r = format!("t{}", i + 1);
        let mut a = Map::new();
        a.insert("title".into(), json!(name));
        if let Some(d) = &date {
            a.insert("documentDate".into(), d.clone());
        }
        a.insert("inline".into(), json!(false));
        a.insert("tnefDepth".into(), json!(level));
        ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { ATTACHMENT: a } }));
        ops.push(json!({ "op": "link", "reference": LINK_ATTACHMENT, "from": r, "to": mail }));
        ops.push(json!({ "op": "link", "reference": LINK_FROM_TNEF, "from": r, "to": id }));
        ops.push(json!({ "op": "content", "id": r, "mediaType": p.media_type, "filename": name, "upload": p.upload }));
        // a TNEF part of a TNEF attachment waits itself, unless it lies too deep
        if level < MAX_DEPTH && tnef_by_media(&p.media_type, Some(&name)) {
            new_waiting.push(r.clone());
        }
        made.push(r);
    }

    let md = params
        .get("body")
        .and_then(|b| b.get("md"))
        .and_then(Value::as_str)
        .map(clean::text)
        .filter(|s| !s.trim().is_empty());
    let mut body_to_mail = false;
    // the body counts as progress only when it is new at the attachment
    let mut new_body = false;
    if let Some(md) = &md {
        let md = clean::cut_bytes(md, MAX_BODY).to_string();
        new_body = match host.text(&id, TEXT_MD) {
            Ok(old) => old != md,
            Err(e)
                if matches!(
                    crate::mailbox::error_id(&e).as_deref(),
                    Some("text.none" | "object.not_found")
                ) =>
            {
                true
            }
            Err(e) => return Err(e),
        };
        ops.push(json!({ "op": "text", "id": id, "textType": TEXT_MD, "content": md }));
        if !has_body(host, &mail)? {
            body_to_mail = true;
            ops.push(json!({ "op": "text", "id": mail, "textType": TEXT_MD, "content": md }));
        }
    }

    // a partial report that adds nothing (no new part, no new body) is no progress: refused, so
    // that the order is not kept waiting for ever; the worker reports the attempt to the kernel
    if outcome == "partial" && made.is_empty() && !new_body && dropped == 0 {
        return Err(error(
            "mail.no_progress",
            "the partial report adds no new part and no new body",
            json!({ "id": id, "skipped": skipped, "hint": "report the failed attempt with the kernel's fail on mail:TnefOrder (final when nothing more can be unpacked), or report ok or skipped" }),
        ));
    }
    let now = host.now();
    // parts over the limit are not stored, now or later: the unpacking ends here, and says so
    let mut note = short(params, "note");
    let outcome = if dropped > 0 {
        let limit = format!(
            "{dropped} parts not stored: a mail gets TNEF parts only up to {MAX_MAIL_ATTACHMENTS} attachments"
        );
        note = Some(
            clean::cut_bytes(
                &note.map(|n| format!("{limit}; {n}")).unwrap_or(limit),
                2000,
            )
            .to_string(),
        );
        "ok".to_string()
    } else {
        outcome
    };
    let mut a = Map::new();
    a.insert("tnefStatus".into(), json!(outcome));
    a.insert("tnefAt".into(), json!(stamp(now)));
    a.insert("tnefFromSha256".into(), json!(current));
    a.insert(
        "tnefNote".into(),
        note.map(Value::from).unwrap_or(Value::Null),
    );
    a.insert("tnefError".into(), Value::Null);
    a.insert("tnefTries".into(), Value::Null);
    a.insert("tnefRetryAfter".into(), Value::Null);
    // the attachment waits further while it is `partial`: its order stays
    let still = outcome == "partial";
    ops.push(json!({ "op": "update", "id": id, "types": { ATTACHMENT: a } }));
    let (more, done) = after_report(host, &id, &owner, still, &new_waiting)?;
    ops.extend(more);
    // the mail is changed through the new parts' links too: expect the version it was read at, so
    // that a concurrent body write is not lost; the top mail too when it gets its archive order
    let created = if body_to_mail || done || !made.is_empty() {
        // two TNEF attachments of one mail: the later write must not overwrite the earlier one
        let mut list: Vec<(&str, &Value)> = vec![(id.as_str(), &view), (mail.as_str(), &mail_view)];
        if done && owner.top != mail {
            list.push((owner.top.as_str(), &owner.top_view));
        }
        let expect = crate::freeze::versions(&list);
        host.order_as_system(&json!({ "ops": ops, "expectVersions": expect }))?
    } else {
        order_checked(host, &view, &id, ops)?
    };
    let ids: Vec<Value> = made
        .iter()
        .map(|r| created.get(r).cloned().unwrap_or(Value::Null))
        .collect();
    Ok(
        json!({ "id": id, "mail": mail, "parts": ids, "skipped": skipped, "outcome": outcome, "bodyToMail": body_to_mail, "frozen": false, "inboxDone": done, "dropped": dropped }),
    )
}

/// The attributes that record the unpacking of a TNEF attachment.
const TNEF_FIELDS: [&str; 8] = [
    "tnefStatus",
    "tnefAt",
    "tnefTries",
    "tnefError",
    "tnefRetryAfter",
    "tnefFromSha256",
    "tnefNote",
    "tnefDepth",
];

/// `checkAttachment` (hook on `mail:MailAttachment`): the TNEF worker's write right (profile
/// `tnefReader`) is a plain one, so the module guards what it must not use it for.
/// - phase `before` on `update`: an update that sets any of the TNEF attributes needs the right to
///   write the attachment's mail (the module's own carrier `system` has it, and so do drafters);
///   else `mail.tnef_fields`. So the worker cannot clear its tries or the depth of a part.
/// - phase `before` on `link` of `mail:MailAttachment.mail`: refused (`mail.attachment_fixed`) for
///   anyone but the module when the attachment already points to another mail.
/// - phase `commit` on `unlink` of `mail:MailAttachment.mail`: refused (`mail.attachment_fixed`)
///   unless the attachment is gone by the end of the order; an attachment stays with the mail it
///   was made for (deleting it, or the mail, runs no hook).
/// - phase `commit` on `link` or `unlink` of `mail:MailAttachment.fromTnef` (at the part's end; a commit
///   hook runs as the caller of the whole call, not as `system`, so it checks the result instead of
///   rights): a link only for a part with `tnefDepth` (set in an update only by those who may
///   write the mail; whoever may create attachments, such as the importer, can create one with it)
///   of the same mail as the TNEF attachment, no unlink unless one of the two is deleted (or no longer readable as `system`, which the kernel answers
///   alike)
///   (`mail.tnef_fields`). So the worker cannot add foreign parts to a TNEF attachment's list or
///   take its parts away.
pub fn check_attachment(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if crate::guard::kernel_resolves(host, params) {
        return Ok(json!({}));
    }
    // a clone of an attachment (alone, or along with its mail): only one of an ordinary draft; a
    // clone of it alone would hang at the source's mail. Any other create runs no check here
    if params.get("on").and_then(Value::as_str) == Some("create") {
        let Some(src) = crate::guard::cloned_from(params) else {
            return Ok(json!({}));
        };
        if params.get("phase").and_then(Value::as_str) != Some("before") {
            return Ok(json!({}));
        }
        // a source the kernel does not know is left to the kernel; any other failure to read it
        // refuses the clone, as for the mail (`unreadable`)
        let mail = match host.get_as_system(src) {
            Ok(v) => crate::freeze::refs(&v, "mail").into_iter().next(),
            Err(e) if crate::mailbox::error_id(&e).as_deref() == Some("object.not_found") => None,
            Err(_) => return Err(crate::guard::not_clonable(src, "unreadable")),
        };
        if let Some(m) = mail
            && let Some(why) = crate::guard::clone_refusal(host, &m)
        {
            return Err(crate::guard::not_clonable(src, why));
        }
        return Ok(json!({}));
    }
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the attachment) is required",
            "this operation runs as a hook",
        )
    })?;
    let phase = params.get("phase").and_then(Value::as_str);
    let on = params.get("on").and_then(Value::as_str);
    let link_at_mail = phase == Some("before")
        && on == Some("link")
        && params.get("end").and_then(Value::as_str) == Some("mail");
    if crate::guard::new_end(params) == Some("id") {
        // a new attachment hanging at the wholes of a model object (`create` with `sameWholeAs`)
        // or the attachment of a clone: the kernel asks before it exists (`new` names it), so
        // the mail it is linked to (`other`, which the caller reads) is guarded as for an
        // explicit link, and the attachment itself is not read
        let other = params.get("other").and_then(Value::as_str);
        if link_at_mail
            && let Some(m) = other
            && host.get(m).is_ok()
            && !host.is_system()?
            && crate::guard::guard_of(host, m) != crate::guard::Guard::None
        {
            return Err(crate::guard::fixed(&json!(id), "link"));
        }
        return Ok(json!({}));
    }
    // only about objects the caller reads (as a hook the caller always does; called directly it
    // must not tell what exists or how it is linked). An attachment deleted with a whole of
    // another module or of the kernel (`deletedWith`) is guarded also when the caller cannot read
    // it: the kernel runs the hook for it, and answers a refusal over a part the caller cannot
    // read with its generic `delete.part_refused`
    let co_deleted = on == Some("delete") && crate::guard::deleted_with(params).is_some();
    if !co_deleted && host.get(&id).is_err() {
        return Ok(json!({}));
    }
    // an attachment of a protected mail (received or sent and not frozen yet, of a campaign,
    // placed for sending, or waiting for a drone; also through a nested mail) is written only by
    // the module: no update of its own attributes (`mail:MailAttachment`, `dms:Document`; but the
    // key `dms` derives from the content; part types of other modules stay free), delete, new content, message text, or link at its own ends; a new attachment is
    // refused when it is linked to such a mail
    if phase == Some("before")
        && matches!(
            on,
            Some("update" | "delete" | "content" | "text" | "link" | "unlink")
        )
        && !(on == Some("text")
            && !crate::guard::message_text(params.get("textType").and_then(Value::as_str)))
        && !(on == Some("update") && crate::guard::attachment_update_free(params))
        && !host.is_system()?
    {
        let mail =
            if on == Some("link") && params.get("end").and_then(Value::as_str) == Some("mail") {
                params
                    .get("other")
                    .and_then(Value::as_str)
                    .map(String::from)
            } else {
                host.get_as_system(&id)
                    .ok()
                    .and_then(|v| crate::freeze::refs(&v, "mail").into_iter().next())
            };
        let g = mail.map_or(crate::guard::Guard::None, |m| {
            crate::guard::guard_of(host, &m)
        });
        // an unsent mail of a campaign may be deleted, with its attachments
        let campaign_delete = g == crate::guard::Guard::Campaign && on == Some("delete");
        if g != crate::guard::Guard::None && !campaign_delete {
            return Err(crate::guard::fixed(&json!(id), on.unwrap_or("update")));
        }
    }
    // an attachment stays with the mail it was made for: a link at `mail` while it has one (to
    // another mail) is refused for everyone but the module, also in the middle of an order (a
    // defence beside the kernel's own check of the end at each link)
    if phase == Some("before")
        && on == Some("link")
        && params.get("end").and_then(Value::as_str) == Some("mail")
        && !host.is_system()?
    {
        let other = params.get("other").and_then(Value::as_str);
        let has = host
            .get_as_system(&id)
            .map(|v| crate::freeze::refs(&v, "mail"))
            .unwrap_or_default();
        if has.iter().any(|m| Some(m.as_str()) != other) {
            return Err(error(
                "mail.attachment_fixed",
                "an attachment stays with its mail",
                json!({ "id": id, "end": "mail", "hint": "create a new attachment at the other mail" }),
            ));
        }
    }
    // an object the module keeps (a protected mail, or a record of the module, given the type of
    // an attachment) does not become a part of another mail: deleting that mail would delete it
    // without its own delete hooks
    if link_at_mail && !host.is_system()? && crate::guard::kept_part(host, &id) {
        return Err(crate::guard::kept_part_error(&id, "mail"));
    }
    match (phase, on) {
        (Some("before"), Some("update")) => {
            let types = params
                .get("op")
                .and_then(|o| o.get("types"))
                .and_then(Value::as_object);
            let touches = types.is_some_and(|t| {
                t.values()
                    .filter_map(Value::as_object)
                    .any(|a| a.keys().any(|k| TNEF_FIELDS.contains(&k.as_str())))
            });
            if !touches {
                return Ok(json!({}));
            }
            let view = host.get_as_system(&id)?;
            let mail = view
                .get("references")
                .and_then(|r| r.get("mail"))
                .and_then(Value::as_array)
                .and_then(|l| l.first())
                .and_then(Value::as_str)
                .map(String::from);
            match mail {
                Some(m) if host.may(&m, "write@mail:Mail")? => Ok(json!({})),
                _ => Err(error(
                    "mail.tnef_fields",
                    "the unpacking state of a TNEF attachment is written by the module",
                    json!({ "id": id, "hint": "report with addTnefParts" }),
                )),
            }
        }
        (Some("commit"), _) => {
            let one = [params.clone()];
            let triggers = params
                .get("triggers")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&one);
            // the attachment as it stands at the end of the order; gone (deleted) is fine
            let view = match host.get_as_system(&id) {
                Ok(v) => v,
                Err(e) if crate::mailbox::error_id(&e).as_deref() == Some("object.not_found") => {
                    return Ok(json!({}));
                }
                Err(e) => return Err(e),
            };
            for t in triggers {
                let reference = t.get("reference").and_then(Value::as_str);
                let on = t.get("on").and_then(Value::as_str);
                if reference == Some(LINK_ATTACHMENT) && on == Some("unlink") {
                    return Err(error(
                        "mail.attachment_fixed",
                        "an attachment stays with its mail",
                        json!({ "id": id, "hint": "delete the attachment instead" }),
                    ));
                }
                if reference == Some(LINK_FROM_TNEF) {
                    let refused = || {
                        error(
                            "mail.tnef_fields",
                            "the parts of a TNEF attachment are linked by the module",
                            json!({ "id": id, "hint": "report with addTnefParts" }),
                        )
                    };
                    let Some(other) = t.get("other").and_then(Value::as_str) else {
                        return Err(refused());
                    };
                    let other_view = match host.get_as_system(other) {
                        Ok(v) => v,
                        Err(e)
                            if crate::mailbox::error_id(&e).as_deref()
                                == Some("object.not_found") =>
                        {
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                    if on != Some("link") {
                        return Err(refused());
                    }
                    // which of the two is the part: the one whose fromTnef names the other
                    let names = |v: &Value, o: &str| {
                        v.get("references")
                            .and_then(|r| r.get("fromTnef"))
                            .and_then(Value::as_array)
                            .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(o)))
                    };
                    let (part, tnef) = if names(&view, other) {
                        (&view, &other_view)
                    } else if names(&other_view, &id) {
                        (&other_view, &view)
                    } else {
                        return Err(refused());
                    };
                    let mail_of = |v: &Value| {
                        v.get("references")
                            .and_then(|r| r.get("mail"))
                            .and_then(Value::as_array)
                            .and_then(|l| l.first())
                            .and_then(Value::as_str)
                            .map(String::from)
                    };
                    let part_depth = part_attrs(part)
                        .and_then(|a| a.get("tnefDepth"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    if part_depth == 0 || mail_of(part).is_none() || mail_of(part) != mail_of(tnef)
                    {
                        return Err(refused());
                    }
                }
            }
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}

#[cfg(test)]
pub(crate) fn same_name_for_tests(stored: &str, given: &str) -> bool {
    same_name(stored, given)
}

fn part_attrs(view: &Value) -> Option<&Map<String, Value>> {
    part(view, ATTACHMENT)
}
