//! Archive PDF: a faithful PDF/A copy of a mail (header, body with its inline images, list of
//! attachments), made by a worker outside the module from the mail's original and stored as a
//! `mail:ArchivePdf` of its own that points to the mail (`source`) and freezes with its PDF. The
//! work is the order `mail:ArchiveOrder` at the open mail, before it freezes; for a mail frozen
//! before its PDF was made, an open `mail:ArchivePdf` (`state` `open`) is the work instead. The
//! module only hands out the job (`archiveJob`) and stores the result (`storeArchivePdf`,
//! `attachArchivePdf` and `import` for PDFs made elsewhere); failed attempts the worker reports to
//! the kernel. It never renders anything itself. Archive PDFs stored by earlier versions stay
//! parts of their mail (`mail`).

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::freeze::refs;
use crate::import::part;
use crate::inbox::ARCHIVE_ORDER;
use crate::{ARCHIVE, Host, LINK_ARCHIVE_SOURCE, MAIL, clean, error};

/// Most pages taken from a report; a larger number is no page count.
const MAX_PAGES: u64 = 1_000_000;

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

pub(crate) fn short(params: &Value, key: &str) -> Option<String> {
    str_param(params, key).map(|s| clean::cut_bytes(&s, 2000).to_string())
}

/// What an archiving worker works on: the order at an open mail, or the open archive PDF of a mail
/// frozen before its PDF was made (read as the carrier).
enum Target {
    /// an open mail carrying `mail:ArchiveOrder`
    Order { mail: String, view: Value },
    /// a `mail:ArchivePdf` with `state` `open` and its mail
    Stock {
        pdf: String,
        view: Value,
        mail: String,
    },
}

impl Target {
    fn mail(&self) -> &str {
        match self {
            Target::Order { mail, .. } | Target::Stock { mail, .. } => mail,
        }
    }
}

fn no_work(id: &str) -> String {
    error(
        "mail.not_waiting",
        "no archive PDF waits to be made for this mail",
        json!({ "id": id, "hint": "nothing to do: the mail is archived, it wants no archive PDF, or its failure was discarded" }),
    )
}

fn not_archiver(id: &str) -> String {
    error(
        "mail.not_archiver",
        "the archive work does not wait for you",
        json!({ "id": id, "hint": "report only work taken from readyToArchive or needsArchiveStock, as the archiving worker" }),
    )
}

fn is_open_pdf(view: &Value) -> bool {
    part(view, ARCHIVE)
        .and_then(|a| a.get("state"))
        .and_then(Value::as_str)
        == Some("open")
}

/// The open archive PDF of a frozen mail, if it has one (its id and view).
fn open_pdf_of(host: &dyn Host, mail_view: &Value) -> Option<(String, Value)> {
    refs(mail_view, "archiveCopies").into_iter().find_map(|p| {
        host.get_as_system(&p)
            .ok()
            .filter(is_open_pdf)
            .map(|v| (p, v))
    })
}

/// Whether a mail has its archive PDF already (one of its own with content, or a part of an
/// earlier version).
fn has_pdf(host: &dyn Host, mail_view: &Value) -> bool {
    !refs(mail_view, "archivePdf").is_empty()
        || refs(mail_view, "archiveCopies").into_iter().any(|p| {
            host.get_as_system(&p)
                .is_ok_and(|v| !is_open_pdf(&v) && v.get("content").is_some_and(Value::is_object))
        })
}

/// The work `id` names: an open mail with its order, an open archive PDF, or a frozen mail with
/// its open archive PDF. `mail.not_waiting` when there is none.
fn target(host: &dyn Host, id: &str) -> Result<Target, String> {
    let view = host.get_as_system(id).map_err(|_| no_work(id))?;
    if part(&view, ARCHIVE).is_some() {
        if !is_open_pdf(&view) {
            return Err(no_work(id));
        }
        let mail = refs(&view, "source")
            .into_iter()
            .next()
            .ok_or_else(|| no_work(id))?;
        return Ok(Target::Stock {
            pdf: id.to_string(),
            view,
            mail,
        });
    }
    if part(&view, MAIL).is_none() {
        return Err(error(
            "mail.not_a_mail",
            "the object is neither a mail nor an archive PDF",
            json!({ "id": id, "hint": "give the id of a mail from readyToArchive, or of an archive PDF from needsArchiveStock" }),
        ));
    }
    if part(&view, ARCHIVE_ORDER).is_some() {
        return Ok(Target::Order {
            mail: id.to_string(),
            view,
        });
    }
    if crate::freeze::is_frozen(&view)
        && let Some((pdf, pv)) = open_pdf_of(host, &view)
    {
        return Ok(Target::Stock {
            pdf,
            view: pv,
            mail: id.to_string(),
        });
    }
    Err(no_work(id))
}

/// The caller must be the archiving worker of the work: `write` on the order at the mail, or on
/// the open archive PDF (profile `archiver`, which holds it only to lock them).
fn check_archiver(host: &dyn Host, t: &Target) -> Result<(), String> {
    let (id, art) = match t {
        Target::Order { mail, .. } => (mail.as_str(), format!("write@{ARCHIVE_ORDER}")),
        Target::Stock { pdf, .. } => (pdf.as_str(), format!("write@{ARCHIVE}")),
    };
    if host.may(id, &art)? {
        Ok(())
    } else {
        // a protected room answers as the kernel would, `room.protected`
        Err(crate::protect::or_refused(
            host,
            id,
            &art,
            not_archiver(t.mail()),
        ))
    }
}

/// An order as carrier `system` that expects the object unchanged since it was read: of two workers
/// holding the same task (an expired lock) only the first one writes, the second gets
/// `version.changed`.
pub(crate) fn order_checked(
    host: &dyn Host,
    view: &Value,
    id: &str,
    ops: Vec<Value>,
) -> Result<Value, String> {
    match view.get("_version").and_then(Value::as_i64) {
        Some(v) => host.order_as_system(&json!({ "ops": ops, "expectVersions": { id: v } })),
        None => host.order_as_system(&Value::Array(ops)),
    }
}

/// The sha256 of a mail's original, from its view.
fn sha_of(view: &Value) -> Option<String> {
    view.get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// `archiveJob {id}` (`id` an open mail with its order, an open archive PDF, or a frozen mail):
/// what the worker needs: `{worker, task, archiveOrder?, archivePdf?, inputs: [{name: "eml",
/// object, sha256}]}`. `object` is the mail, `sha256` the hash of its original. For a mail frozen
/// before its PDF was made, the first job makes its open archive PDF (`state` `open`, `source` the
/// mail) as the carrier, idempotently, and names it in `archivePdf`: the worker then locks that
/// one (`needsArchiveStock`) and reports on it. The caller holds `write` on the order, or on archive
/// PDFs at the mail (profile `archiver`), else `mail.not_archiver`; a mail with an archive PDF or
/// without original is `mail.not_waiting` or `mail.no_content`.
pub fn archive_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the mail or its open archive PDF) is required",
            "give the id of a mail from readyToArchive, or of an archive PDF from needsArchiveStock",
        )
    })?;
    let t = match target(host, &id) {
        Ok(t) => t,
        Err(e) => {
            // a frozen mail without its archive PDF: the job makes the open one
            let sv = host.get_as_system(&id).map_err(|_| e.clone())?;
            if part(&sv, MAIL).is_none()
                || !crate::freeze::is_frozen(&sv)
                || has_pdf(host, &sv)
                || !refs(&sv, "carrier").is_empty()
            {
                return Err(e);
            }
            if !host.may(&id, &format!("write@{ARCHIVE}"))? {
                return Err(crate::protect::or_refused(
                    host,
                    &id,
                    &format!("write@{ARCHIVE}"),
                    not_archiver(&id),
                ));
            }
            let room = crate::freeze::room_of_mail(host, &sv).ok_or_else(|| no_work(&id))?;
            let p = crate::local_name("pdf", &id);
            let created = host.order_as_system(&json!([
                { "op": "create", "ref": p, "room": room, "types": { ARCHIVE: { "state": "open" } } },
                { "op": "link", "reference": LINK_ARCHIVE_SOURCE, "from": p, "to": id },
            ]))?;
            let pdf = created
                .get(&p)
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| no_work(&id))?;
            Target::Stock {
                pdf,
                view: Value::Null,
                mail: id.clone(),
            }
        }
    };
    check_archiver(host, &t)?;
    let mail = t.mail().to_string();
    let view = host.get(&mail)?;
    let sha = sha_of(&view).ok_or_else(|| {
        error(
            "mail.no_content",
            "the mail has no original",
            json!({ "final": true, "id": mail, "hint": "only mails with their .eml can be archived" }),
        )
    })?;
    let mut out = json!({ "worker": "archive-pdf", "task": {}, "inputs": [ { "name": "eml", "object": mail, "sha256": sha } ] });
    match &t {
        Target::Order { .. } => out["archiveOrder"] = json!(mail),
        Target::Stock { pdf, .. } => out["archivePdf"] = json!(pdf),
    }
    Ok(out)
}

/// The kernel's refusal to hand module code an upload above its limit.
fn too_large_to_read(e: &str) -> bool {
    serde_json::from_str::<Value>(e)
        .ok()
        .and_then(|k| k.get("error_id").and_then(Value::as_str).map(String::from))
        .as_deref()
        == Some("module.content_too_large")
}

/// Checks that an upload is a PDF when module code may read it (a larger one is taken unread):
/// `mail.not_a_pdf` otherwise; with `sha256`, the PDF must have that hash (`mail.content_changed`).
fn check_pdf(host: &dyn Host, upload: &str, sha256: Option<&str>) -> Result<(), String> {
    match host.upload(upload) {
        Ok(data) if !data.starts_with(b"%PDF-") => Err(error(
            "mail.not_a_pdf",
            "the upload is not a PDF",
            json!({ "upload": upload, "hint": "upload the PDF file the worker made" }),
        )),
        Ok(data) => {
            if let Some(want) = sha256 {
                let have = crate::hash::sha256_hex(&data);
                if !have.eq_ignore_ascii_case(want) {
                    return Err(error(
                        "mail.content_changed",
                        "the upload is not the PDF the sha256 names",
                        json!({ "upload": upload, "sha256": want, "hint": "upload the PDF again and give its sha256" }),
                    ));
                }
            }
            Ok(())
        }
        Err(e) if too_large_to_read(&e) => Ok(()),
        Err(e) => Err(e),
    }
}

/// The kernel's refusal of the carrier to assign the caller's upload, made readable.
fn kernel_too_old(host: &dyn Host, upload: &str, e: String) -> String {
    let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
    if kernel.get("error_id").and_then(Value::as_str) == Some("upload.not_found")
        && host
            .upload(upload)
            .map_or_else(|e| too_large_to_read(&e), |_| true)
    {
        error(
            "mail.kernel_too_old",
            "the kernel refused the worker's upload for the carrier",
            json!({ "needs": "kernel 0.12 or later", "upload": upload, "cause": kernel, "hint": "do not report a try: release the lock, and stop archiving until the operator has updated the kernel" }),
        )
    } else {
        e
    }
}

/// The operations that give `mail` (its view `sv`, read as the carrier) its archive PDF from
/// `upload` with the attributes `a`: into its open archive PDF (`open`: id), else as a new one
/// (its local name from `local_name`) in the room of the mail, pointing to it; frozen with its PDF; the mail's
/// archive order, if it carries one, detached.
fn pdf_ops(
    host: &dyn Host,
    mail: &str,
    sv: &Value,
    open: Option<&str>,
    mut a: Map<String, Value>,
    upload: &str,
    filename: &str,
) -> Result<(Vec<Value>, String), String> {
    let mut ops = vec![];
    let pdf = match open {
        Some(p) => {
            a.insert("state".into(), json!("done"));
            ops.push(json!({ "op": "update", "id": p, "types": { ARCHIVE: a } }));
            p.to_string()
        }
        None => {
            let room = crate::freeze::room_of_mail(host, sv).ok_or_else(|| {
                error(
                    "mail.not_a_mail",
                    "the mail has no room",
                    json!({ "id": mail, "hint": "give the id of a mail in a room of the module" }),
                )
            })?;
            let p = crate::local_name("pdf", mail);
            ops.push(json!({ "op": "create", "ref": p, "room": room, "types": { ARCHIVE: a } }));
            ops.push(
                json!({ "op": "link", "reference": LINK_ARCHIVE_SOURCE, "from": p, "to": mail }),
            );
            p
        }
    };
    // the caller's own upload, handed to this operation: the kernel lets the carrier assign it,
    // which uses it up
    ops.push(json!({ "op": "content", "id": pdf, "mediaType": "application/pdf", "filename": filename, "upload": upload }));
    ops.push(json!({ "op": "freeze", "id": pdf }));
    if part(sv, ARCHIVE_ORDER).is_some() {
        ops.push(json!({ "op": "detach", "id": mail, "type": ARCHIVE_ORDER }));
    }
    Ok((ops, pdf))
}

/// The id of the archive PDF an order created (`pdf` its local name) or updated (`pdf` its id).
fn pdf_id(created: &Value, pdf: &str) -> Result<String, String> {
    if !pdf.starts_with("pdf:") {
        return Ok(pdf.to_string());
    }
    created
        .get(pdf)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.order_result",
                "the kernel did not report the archive PDF",
                json!({ "hint": "report this to the operator of the instance" }),
            )
        })
}

/// `storeArchivePdf {id, status: "done", upload, mediaType?, filename?, sha256?, tool?, toolVersion?,
/// pdfA?, pages?, warnings?, metrics?}` (`id` the mail with its order, the open archive PDF, or its
/// frozen mail): stores the PDF as the mail's `mail:ArchivePdf` (`source` the mail, frozen with its
/// PDF) and detaches the mail's archive order, or fills the open archive PDF of a mail frozen before
/// (`state` `done`). The mail itself does not change; it may freeze afterwards. `sha256` is the hash
/// of the original the PDF was made from (as `archiveJob` gave it); when it is not the original's,
/// the PDF is refused (`mail.content_changed`). The upload must be a PDF (`mail.not_a_pdf`; one
/// larger than module code reads is taken unread). Written as carrier `system` in one order
/// expecting the version of the mail (or of the open PDF) it checked, after the caller is found to
/// be the worker (`mail.not_archiver`); a repeated report finds no work (`mail.not_waiting`). Of
/// `metrics` only `pages` is used, when `pages` is missing. Returns `{mail, archivePdf}`.
pub fn store_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the mail or its open archive PDF) is required",
            "give the id of the mail or of the archive PDF",
        )
    })?;
    if str_param(params, "status").as_deref() != Some("done") {
        return Err(bad(
            "status",
            "status must be done",
            "report failed attempts to the kernel (fail on mail:ArchiveOrder or mail:ArchivePdf)",
        ));
    }
    let upload = upload_param(params, "upload")?;
    let media = str_param(params, "mediaType").unwrap_or_else(|| "application/pdf".into());
    // compared without parameters, as the kernel stores media types
    if !media
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/pdf")
    {
        return Err(bad(
            "mediaType",
            "the archive must be a PDF",
            "give application/pdf",
        ));
    }
    let t = target(host, &id)?;
    check_archiver(host, &t)?;
    let mail = t.mail().to_string();
    let sv = host.get_as_system(&mail)?;
    let current = sha_of(&sv);
    if let Some(from) = str_param(params, "sha256")
        && !current
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(&from))
    {
        return Err(error(
            "mail.content_changed",
            "the PDF was not made from this mail's original",
            json!({ "id": mail, "sha256": from, "current": current, "hint": "take the job again with archiveJob" }),
        ));
    }
    check_pdf(host, &upload, None)?;
    let filename = str_param(params, "filename")
        .and_then(|f| clean::filename(&f))
        .unwrap_or_else(|| "archive.pdf".into());
    let mut a = Map::new();
    for key in ["tool", "toolVersion", "pdfA"] {
        if let Some(v) = short(params, key) {
            a.insert(key.into(), json!(v));
        }
    }
    // a worker that reports only its metrics gives the page count there; 4.0 counts as 4
    let pages = |v: Option<&Value>| {
        v.and_then(|v| {
            v.as_u64().or_else(|| {
                v.as_f64()
                    .filter(|f| f.fract() == 0.0 && *f >= 0.0)
                    .map(|f| f as u64)
            })
        })
        .filter(|p| *p <= MAX_PAGES)
    };
    if let Some(p) = pages(params.get("pages"))
        .or_else(|| pages(params.get("metrics").and_then(|m| m.get("pages"))))
    {
        a.insert("pages".into(), json!(p));
    }
    let warnings: Vec<String> = params
        .get("warnings")
        .and_then(Value::as_array)
        .map(|w| {
            w.iter()
                .filter_map(Value::as_str)
                .map(clean::line)
                .filter(|s| !s.is_empty())
                .map(|s| clean::cut_bytes(&s, 2000).to_string())
                .take(100)
                .collect()
        })
        .unwrap_or_default();
    if !warnings.is_empty() {
        a.insert("warnings".into(), json!(warnings));
    }
    if let Some(sha) = &current {
        a.insert("fromSha256".into(), json!(sha));
    }
    let (ops, pdf, expect_id, expect_view) = match &t {
        Target::Order { view, .. } => {
            let (ops, pdf) = pdf_ops(host, &mail, &sv, None, a, &upload, &filename)?;
            (ops, pdf, mail.clone(), view.clone())
        }
        Target::Stock { pdf, view, .. } => {
            let (ops, p) = pdf_ops(host, &mail, &Value::Null, Some(pdf), a, &upload, &filename)?;
            (ops, p, pdf.clone(), view.clone())
        }
    };
    let created = order_checked(host, &expect_view, &expect_id, ops)
        .map_err(|e| kernel_too_old(host, &upload, e))?;
    let pdf = pdf_id(&created, &pdf)?;
    Ok(json!({ "mail": mail, "archivePdf": pdf }))
}

/// An upload handle parameter, exactly as the kernel gave it (the kernel lets the carrier assign
/// only the handle exactly as it was handed in).
fn upload_param(params: &Value, key: &str) -> Result<String, String> {
    let upload = str_param(params, key).ok_or_else(|| {
        bad(
            key,
            "the handle of the PDF is required",
            "upload the PDF and give its handle",
        )
    })?;
    if params.get(key).and_then(Value::as_str) != Some(upload.as_str()) {
        return Err(bad(
            key,
            "the upload must be the handle exactly as the kernel gave it",
            "give the handle unchanged, without added spaces or other characters",
        ));
    }
    Ok(upload)
}

/// An archive PDF an importer brought: the ticket (upload handle) and the sha256 of the PDF.
pub(crate) struct Brought {
    ticket: String,
    sha256: String,
}

/// `archivePdf {ticket, sha256}` of `import`, if given.
pub(crate) fn brought_pdf(params: &Value) -> Result<Option<Brought>, String> {
    let Some(p) = params.get("archivePdf").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let ticket = upload_param(p, "ticket")?;
    let sha256 = str_param(p, "sha256")
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| {
            bad(
                "archivePdf.sha256",
                "archivePdf needs the sha256 of the PDF (64 hex digits)",
                "give archivePdf as {ticket, sha256}",
            )
        })?;
    Ok(Some(Brought { ticket, sha256 }))
}

/// Stores the archive PDF an importer brought for `mail` (its view `sv`, read as the carrier), as
/// the carrier: into its open archive PDF, else as a new one; nothing when it has one with its PDF
/// already (answers that one). Answers the id of the archive PDF.
pub(crate) fn store_brought(
    host: &dyn Host,
    mail: &str,
    sv: &Value,
    b: &Brought,
) -> Result<String, String> {
    if let Some(existing) = refs(sv, "archiveCopies").into_iter().find(|p| {
        host.get_as_system(p)
            .is_ok_and(|v| !is_open_pdf(&v) && v.get("content").is_some_and(Value::is_object))
    }) {
        return Ok(existing);
    }
    check_pdf(host, &b.ticket, Some(&b.sha256))?;
    let open = open_pdf_of(host, sv);
    let mut a = Map::new();
    if let Some(sha) = sha_of(sv) {
        a.insert("fromSha256".into(), json!(sha));
    }
    a.insert("tool".into(), json!("import"));
    let (ops, pdf) = pdf_ops(
        host,
        mail,
        sv,
        open.as_ref().map(|(p, _)| p.as_str()),
        a,
        &b.ticket,
        "archive.pdf",
    )?;
    let created = host
        .order_as_system(&Value::Array(ops))
        .map_err(|e| kernel_too_old(host, &b.ticket, e))?;
    pdf_id(&created, &pdf)
}

/// The operations that give a mail stored in this import (`mail`, created in `room`) the archive
/// PDF that came along (local name `brought_ref(mail)`), frozen with its PDF, after checking the
/// upload.
pub(crate) fn brought_ops(
    host: &dyn Host,
    mail: &str,
    room: &str,
    b: &Brought,
) -> Result<Vec<Value>, String> {
    check_pdf(host, &b.ticket, Some(&b.sha256))?;
    let ap = brought_ref(mail);
    Ok(vec![
        json!({ "op": "create", "ref": ap, "room": room, "types": { ARCHIVE: { "tool": "import" } } }),
        json!({ "op": "link", "reference": LINK_ARCHIVE_SOURCE, "from": ap, "to": mail }),
        json!({ "op": "content", "id": ap, "mediaType": "application/pdf", "filename": "archive.pdf", "upload": b.ticket }),
        json!({ "op": "freeze", "id": ap }),
    ])
}

/// The local name of the archive PDF that came along with the import of `mail`.
pub(crate) fn brought_ref(mail: &str) -> String {
    crate::local_name("pdf", mail)
}

/// `attachArchivePdf {mail, ticket, sha256}`: an archive PDF made elsewhere (an importer of a
/// mail archive) for a mail already stored, also a frozen one, for a caller who may import into
/// its room (it reads the mail and holds `create@mail:Mail` there, profile `importer`; else
/// `mail.not_importer`, or `mail.not_a_mail` for a mail it cannot read). `ticket` is the upload of
/// the PDF, `sha256` its hash (`mail.content_changed` when the PDF is another). The PDF goes into
/// the mail's open archive PDF, else into a new one (frozen with its PDF, `source` the mail), and
/// an open mail's archive order is detached; a mail that has its archive PDF keeps it (`existing:
/// true`). Written as the carrier. Answers `{mail, archivePdf, existing}`.
pub fn attach_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mail = str_param(params, "mail").ok_or_else(|| {
        bad(
            "mail",
            "mail is required",
            "give the id of the mail the PDF belongs to",
        )
    })?;
    let caller = host.get(&mail).map_err(|_| {
        error(
            "mail.not_a_mail",
            "the mail cannot be read",
            json!({ "id": mail, "hint": "give the id of a mail you can read" }),
        )
    })?;
    if part(&caller, MAIL).is_none() {
        return Err(error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": mail, "hint": "give the id of a mail:Mail" }),
        ));
    }
    if !host.may(&mail, "create@mail:Mail")? {
        return Err(crate::protect::or_refused(
            host,
            &mail,
            "create@mail:Mail",
            error(
                "mail.not_importer",
                "you may not import into the room of this mail",
                json!({ "id": mail, "hint": "ask for the profile importer in the room of the mailbox" }),
            ),
        ));
    }
    let b = brought_pdf(&json!({ "archivePdf": { "ticket": params.get("ticket"), "sha256": params.get("sha256") } }))?
        .ok_or_else(|| bad("ticket", "ticket and sha256 are required", "give the upload of the PDF and its sha256"))?;
    let sv = host.get_as_system(&mail)?;
    if !refs(&sv, "carrier").is_empty() {
        return Err(error(
            "mail.not_a_mail",
            "a nested mail has no archive PDF of its own",
            json!({ "id": mail, "hint": "give the id of its top mail" }),
        ));
    }
    let before = has_pdf(host, &sv) && refs(&sv, "archivePdf").is_empty();
    if !refs(&sv, "archivePdf").is_empty() {
        let old = refs(&sv, "archivePdf").into_iter().next();
        return Ok(json!({ "mail": mail, "archivePdf": old, "existing": true }));
    }
    let pdf = store_brought(host, &mail, &sv, &b)?;
    Ok(json!({ "mail": mail, "archivePdf": pdf, "existing": before }))
}

/// `checkModuleOnly` (hook before `create`, `update`, `delete`, `link` and `unlink` of
/// `mail:ArchiveTask`, `mail:Source`, `mail:Recheck` and `mail:DeliveryEvent`, `create`, `update`,
/// `delete` of `mail:CutRecord`, `mail:Imported`, `mail:TnefOrder`, `mail:ArchiveOrder` and
/// `mail:RecheckOrder`, `update` and `content` of `mail:ArchivePdf`, `create`, `update`, `delete`
/// and `link` of `mail:Campaign`, `create`, `update` and `delete` of `mail:SendOrder` and
/// `mail:SendLog`, and `create` of the markers `mail:OwnMailbox`, `mail:SendRight`,
/// `mail:CampaignWrite` and `mail:DeliveryReport`): only the module writes them, as its carrier (`mail.module_only`). An
/// order to send may be attached by others with `resendIfUnclear` at most and is detached by the
/// module only (`withdrawSending`); the kernel, in its own identity, writes the processing types
/// (discarding a failure detaches an order) and is let through. Placing and removing run no hook:
/// only the carrier holds those rights.
pub fn check_module_only(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("phase").and_then(Value::as_str) != Some("before") || host.is_system()? {
        return Ok(json!({}));
    }
    // the kernel resolving a failure writes the failure part and detaches it (and the work)
    if crate::guard::kernel_resolves(host, params) {
        return Ok(json!({}));
    }
    // an update of the object that writes only part types of other modules (as `dms` setting
    // `contentHash` of an attachment with an open order) leaves the module's parts as they are:
    // let through. A value of any type of this module (an order, its failure part, the mail's or
    // attachment's own data, which other hooks guard) is still refused here
    if params.get("on").and_then(Value::as_str) == Some("update")
        && params
            .pointer("/op/types")
            .and_then(Value::as_object)
            .is_some_and(|ts| !ts.is_empty() && ts.keys().all(|t| !t.starts_with("mail:")))
    {
        return Ok(json!({}));
    }
    // attaching an order is sending (the rights decide who may; the hook `placeSendOrder` fills
    // it in), and the one who places it may ask to send again when an attempt is unclear.
    // Detaching it is the module's (`withdrawSending`) and the kernel's: the kernel discards an
    // order's failure in its own identity (the nil account) and runs this hook then. The nil
    // account means "the kernel writes", not only a discard: its cleanup when a module is
    // deactivated or removed runs without an account too, and may detach as well. Until the kernel
    // marks a discard as such, that identity is the only one let through; every account with an
    // id, administrators included, is refused. Everything else of an order the module writes
    // deleting a whole mail (a failed or withdrawn draft) deletes its send log with it: the rights
    // decide, and `checkMail` keeps sent and held mails; detaching the log alone stays the module's
    if params.get("type").and_then(Value::as_str) == Some(crate::order::SEND_LOG)
        && params.get("on").and_then(Value::as_str) == Some("delete")
        && params
            .get("op")
            .and_then(|o| o.get("op"))
            .and_then(Value::as_str)
            == Some("delete")
    {
        return Ok(json!({}));
    }
    if params.get("type").and_then(Value::as_str) == Some(crate::order::SEND_ORDER) {
        let op = params.get("op");
        let on = params.get("on").and_then(Value::as_str);
        let attach = on == Some("create")
            && op.and_then(|o| o.get("op")).and_then(Value::as_str) == Some("attach");
        let only_own = op
            .and_then(|o| o.get("types"))
            .and_then(|t| t.get(crate::order::SEND_ORDER))
            .and_then(Value::as_object)
            .is_none_or(|v| v.iter().all(|(k, x)| k == "resendIfUnclear" || x.is_null()));
        if attach && only_own {
            return Ok(json!({}));
        }
        if on == Some("delete") {
            if crate::order::is_kernel(host) {
                return Ok(json!({}));
            }
            let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
            return Err(error(
                "mail.module_only",
                "an order to send is taken back by the module only",
                json!({ "type": crate::order::SEND_ORDER, "id": id, "hint": "take it back with withdrawSending; a failed order is resolved in the failure list" }),
            ));
        }
    }
    // the kernel writes the module's processing work in its own identity (discarding a failure
    // detaches the order; failures attach to it): let through, as for the order to send
    let processing = [
        crate::inbox::TNEF_ORDER,
        crate::inbox::ARCHIVE_ORDER,
        crate::inbox::RECHECK_ORDER,
        crate::CUT_RECORD,
        crate::ARCHIVE,
        crate::RECHECK,
    ];
    if params
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| processing.contains(&t))
        && crate::order::is_kernel(host)
    {
        return Ok(json!({}));
    }
    let hint = match params.get("type").and_then(Value::as_str) {
        Some("mail:TnefOrder" | "mail:ArchiveOrder" | "mail:RecheckOrder" | "mail:CutRecord") => {
            "the module attaches its orders and detaches them with its workers' reports; failed attempts go to the kernel, and an administrator resolves a failure in the failure list"
        }
        Some("mail:Imported") => "where a mail came from is recorded by import",
        Some("mail:ArchivePdf") => {
            "an archive PDF is stored by storeArchivePdf, attachArchivePdf or import"
        }
        Some("mail:DeliveryEvent") => "delivery events are recorded by recordDeliveryEvent",
        Some("mail:CampaignWrite") => {
            "a marker is never stored: holding create on it is the right of the mailing module to change its mails"
        }
        Some("mail:DeliveryReport") => {
            "a marker is never stored: holding create on it at a mail is the right to report its bounces and complaints with recordDeliveryEvent"
        }
        Some("mail:SendOrder") => {
            "an order to send is placed with send (or attached with resendIfUnclear at most), taken back with withdrawSending, and reported on by the sending drone with beginAttempt and recordAttempt"
        }
        Some("mail:SendLog") => "the send log is written by the module as it sends",
        Some("mail:OwnMailbox") => {
            "a marker is never stored: holding create on it is the right to call createOwnMailbox"
        }
        Some("mail:SendRight") => {
            "a marker is never stored: holding create on it at the room of a mailbox is the right to send from it"
        }
        Some("mail:CursorKey") => "the key of the stock runs' cursors is made by the module alone",
        Some("mail:Campaign") => {
            "a campaign changes through sendRendered, pauseCampaign, resumeCampaign, cancelCampaign and deleteCampaign"
        }
        _ => {
            "archive tasks are turned into archive PDFs by upgradeStock; sources change through addSource; re-checks through the cutting drone's reports"
        }
    };
    Err(error(
        "mail.module_only",
        "this object is written only by the module",
        json!({ "id": params.get("id"), "type": params.get("type"), "hint": hint }),
    ))
}

/// `checkArchivePdf` (hook `commit` on creating a `mail:ArchivePdf` and linking it): it points to
/// exactly one mail, through `source` (new) or `mail` (as part, stored by earlier versions);
/// `mail.bad_archive_ref` otherwise. A PDF gone by the end of the order is fine.
pub fn check_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let Some(id) = params.get("id").and_then(Value::as_str) else {
        return Ok(json!({}));
    };
    if params.get("phase").and_then(Value::as_str) != Some("commit") {
        return Ok(json!({}));
    }
    let Ok(view) = host.get_as_system(id) else {
        return Ok(json!({}));
    };
    let n = refs(&view, "source").len() + refs(&view, "mail").len();
    if n != 1 {
        return Err(error(
            "mail.bad_archive_ref",
            "an archive PDF points to exactly one mail, through source or mail",
            json!({ "id": id, "hint": "archive PDFs are stored by storeArchivePdf" }),
        ));
    }
    Ok(json!({}))
}
