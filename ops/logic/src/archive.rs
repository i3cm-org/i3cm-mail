//! Archive PDF: a faithful PDF/A copy of a mail (header, body with its inline images, list of
//! attachments), made by a worker outside the module and stored as `mail:ArchivePdf`, part of the
//! mail. The module only hands out the job (`archiveJob`), stores the result (`storeArchivePdf`)
//! and records failures (`failArchivePdf`); it never renders anything itself.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::import::part;
use crate::send::retry_wait;
use crate::{ARCHIVE, Host, LINK_ARCHIVE, MAIL, clean, error};

/// Tries of the worker before a mail leaves `needsArchivePdf`.
pub const MAX_TRIES: u64 = 3;
/// Largest PDF stored, in bytes (what module code may read of an upload).
pub const MAX_PDF: usize = 16 * 1024 * 1024;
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

/// The mail with its attributes, readable by the caller.
fn mail(host: &dyn Host, id: &str) -> Result<(Value, Map<String, Value>), String> {
    let view = host.get(id)?;
    let attrs = part(&view, MAIL).cloned().ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": id, "hint": "give the id of a mail:Mail" }),
        )
    })?;
    Ok((view, attrs))
}

/// The caller must be the archiving worker of the mail: the mail lies in the work room
/// `mail-work/archive` (filter `needsArchivePdf`) and the caller holds the marker `mail:Report`
/// there (profile `archiver`). Else `mail.not_waiting` when the mail is archived already (a
/// repeated report), its tries are over or it does not lie there, `mail.not_archiver` otherwise.
fn check_archiver(host: &dyn Host, id: &str, attrs: &Map<String, Value>) -> Result<(), String> {
    let over = archived(attrs)
        || attrs
            .get("archiveTries")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            >= MAX_TRIES;
    match crate::work::report(host, id, crate::work::WORK_ARCHIVE)? {
        crate::work::Report::Ok if !over => Ok(()),
        crate::work::Report::Denied if !over => Err(error(
            "mail.not_archiver",
            "the mail does not wait for an archive PDF from you",
            json!({ "id": id, "hint": "report only mails taken from the filter readyToArchive, as the archiving worker" }),
        )),
        _ => Err(not_waiting(id, attrs)),
    }
}

fn archived(attrs: &Map<String, Value>) -> bool {
    attrs
        .get("archivePdfAt")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

fn not_waiting(id: &str, attrs: &Map<String, Value>) -> String {
    error(
        "mail.not_waiting",
        "the mail does not wait for an archive PDF",
        json!({ "id": id, "archiveTries": attrs.get("archiveTries").and_then(Value::as_u64).unwrap_or(0), "hint": "nothing to report: it is archived or its tries are over" }),
    )
}

/// An order as carrier `system` that expects the mail unchanged since it was read: of two workers
/// holding the same mail (an expired lock) only the first one writes, the second gets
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

/// `archiveJob {id}`: what the worker needs: `{worker, task, inputs: [{name: "eml", object, sha256}]}`.
/// `object` is the mail, `sha256` the hash of its original; a mail without original gives
/// `mail.no_content`. It reads only.
pub fn archive_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id")
        .ok_or_else(|| bad("id", "id (the mail) is required", "give the id of a mail"))?;
    let (view, _) = mail(host, &id)?;
    let sha = view
        .get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let sha = sha.ok_or_else(|| {
        error(
            "mail.no_content",
            "the mail has no original",
            json!({ "id": id, "hint": "only mails with their .eml can be archived" }),
        )
    })?;
    Ok(
        json!({ "worker": "archive-pdf", "task": {}, "inputs": [ { "name": "eml", "object": id, "sha256": sha } ] }),
    )
}

/// `storeArchivePdf {id, status: "done", upload, mediaType?, filename?, sha256?, tool?, toolVersion?,
/// pdfA?, pages?, warnings?, metrics?}`: stores the PDF as the mail's `mail:ArchivePdf`, replacing an
/// earlier one, and marks the mail as archived (`archivePdfAt`; `archiveTries`, `archiveError` and
/// `archiveRetryAfter` are cleared). `sha256` is the hash of the original the PDF was made from (as
/// `archiveJob` gave it); when it is given and the original has changed since, the PDF is refused
/// (`mail.content_changed`). The upload is read in the caller's
/// identity and must be a PDF (`mail.not_a_pdf`) of at most `MAX_PDF` bytes (`mail.too_large`);
/// everything is written as carrier `system`, in one order, after the caller is found to be the
/// worker; that order assigns the caller's upload itself, which uses it up. Of `metrics` only `pages` is used, when `pages` is missing. Returns `{mail, archivePdf, replaced}` (`replaced`: the number of
/// earlier archive PDFs deleted).
pub fn store_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id")
        .ok_or_else(|| bad("id", "id (the mail) is required", "give the id of the mail"))?;
    if str_param(params, "status").as_deref() != Some("done") {
        return Err(bad(
            "status",
            "status must be done",
            "report failures with failArchivePdf",
        ));
    }
    let upload = str_param(params, "upload").ok_or_else(|| {
        bad(
            "upload",
            "upload (the handle of the PDF) is required",
            "upload the PDF and give its handle",
        )
    })?;
    // the kernel lets the carrier assign only the handle exactly as it was handed in
    if params.get("upload").and_then(Value::as_str) != Some(upload.as_str()) {
        return Err(bad(
            "upload",
            "upload must be the handle exactly as the kernel gave it",
            "give the handle unchanged, without added spaces or other characters",
        ));
    }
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
    let (view, attrs) = mail(host, &id)?;
    check_archiver(host, &id, &attrs)?;
    let current = view
        .get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .map(String::from);
    if let Some(from) = str_param(params, "sha256")
        && !current
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(&from))
    {
        return Err(error(
            "mail.content_changed",
            "the original changed after the job was handed out",
            json!({ "id": id, "sha256": from, "current": current, "hint": "take a new job with archiveJob" }),
        ));
    }
    let data = host.upload(&upload).map_err(|e| {
        let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
        let kernel_id = kernel.get("error_id").and_then(Value::as_str);
        if kernel_id == Some("module.content_too_large") {
            error(
                "mail.too_large",
                "the PDF is larger than module code can read",
                json!({ "limit": MAX_PDF, "hint": "make a smaller PDF (lower image resolution)" }),
            )
        } else {
            e
        }
    })?;
    if !data.starts_with(b"%PDF-") {
        return Err(error(
            "mail.not_a_pdf",
            "the upload is not a PDF",
            json!({ "upload": upload, "hint": "upload the PDF file the worker made" }),
        ));
    }
    let room = crate::work::home_room(host, &view).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the mail has no room",
            json!({ "id": id, "hint": "give the id of a mail you can read" }),
        )
    })?;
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
    // the original the PDF was made from, to tell a stale archive
    if let Some(sha) = &current {
        a.insert("fromSha256".into(), json!(sha));
    }
    let mut ops: Vec<Value> = Vec::new();
    let earlier: Vec<String> = view
        .get("references")
        .and_then(|r| r.get("archivePdf"))
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    for old in &earlier {
        ops.push(json!({ "op": "delete", "id": old }));
    }
    ops.push(json!({ "op": "create", "ref": "p", "room": room, "types": { ARCHIVE: a } }));
    ops.push(json!({ "op": "link", "reference": LINK_ARCHIVE, "from": "p", "to": id }));
    // the caller's own upload, handed to this operation: the kernel lets the carrier assign it, which
    // uses it up (a copy would leave it open and count against the caller's open uploads)
    ops.push(json!({ "op": "content", "id": "p", "mediaType": "application/pdf", "filename": filename, "upload": upload }));
    let now = host.now();
    // a stored archive ends the tries: archiving the mail again starts with a full budget
    ops.push(json!({ "op": "update", "id": id, "types": { MAIL: { "archivePdfAt": stamp(now), "archiveTries": null, "archiveError": null, "archiveRetryAfter": null } } }));
    let created = order_checked(host, &view, &id, ops).map_err(|e| {
        // the only upload in the order is the caller's: when the carrier cannot find it while the
        // caller still can, the kernel does not let the carrier assign it (kernels before 0.11.1
        // never do); an upload gone meanwhile keeps the kernel's own error
        let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
        // (the read again is the only way module code has to see that the upload still exists)
        if kernel.get("error_id").and_then(Value::as_str) == Some("upload.not_found") && host.upload(&upload).is_ok() {
            error("mail.kernel_too_old", "the kernel refused the worker's upload for the carrier (kernels before 0.11.1 always do)", json!({ "needs": "kernel 0.11.1 or later", "upload": upload, "cause": kernel, "hint": "do not report a try: release the mail, delete or keep the upload, and stop archiving until the operator has updated the kernel" }))
        } else {
            e
        }
    })?;
    let pdf = created
        .get("p")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.order_result",
                "the kernel did not report the archive PDF",
                json!({ "hint": "report this to the operator of the instance" }),
            )
        })?;
    Ok(json!({ "mail": id, "archivePdf": pdf, "replaced": earlier.len() }))
}

/// `failArchivePdf {id, status: "failed" | "retry", errorId?, description?, error?, hint?}`: counts
/// the try (`archiveTries`) and keeps the error (`archiveError`: `errorId: description`, or what is
/// given). `failed` ends the tries (it sets them to `MAX_TRIES` at least), `retry` lets the mail
/// wait (`archiveRetryAfter`, by `retry_wait`: 1 minute after the first try, 5 after the second)
/// until the next try; with the third try the mail leaves `needsArchivePdf`. `hint` is ignored.
/// Only reports count: a worker that dies without one leaves the mail waiting as it was.
/// Written as carrier `system` after the caller is found to be the worker. Returns
/// `{mail, archiveTries, waiting}`.
pub fn fail_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id")
        .ok_or_else(|| bad("id", "id (the mail) is required", "give the id of the mail"))?;
    let status = str_param(params, "status");
    let status = match status.as_deref() {
        Some(s @ ("failed" | "retry")) => s.to_string(),
        _ => {
            return Err(bad(
                "status",
                "status must be failed or retry",
                "report failed (giving up) or retry (trying again later)",
            ));
        }
    };
    let (view, attrs) = mail(host, &id)?;
    let tries_so_far = attrs
        .get("archiveTries")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if archived(&attrs) || tries_so_far >= MAX_TRIES {
        return Err(not_waiting(&id, &attrs));
    }
    check_archiver(host, &id, &attrs)?;
    let tries = tries_so_far + 1;
    let tries = if status == "failed" {
        tries.max(MAX_TRIES)
    } else {
        tries
    };
    let message = match (
        short(params, "errorId"),
        short(params, "description"),
        short(params, "error"),
    ) {
        (Some(i), Some(d), _) => Some(format!("{i}: {d}")),
        (Some(i), None, e) => Some(e.map(|e| format!("{i}: {e}")).unwrap_or(i)),
        (None, Some(d), _) => Some(d),
        (None, None, e) => e,
    };
    let mut a = Map::new();
    a.insert("archiveTries".into(), json!(tries));
    if let Some(m) = message {
        a.insert("archiveError".into(), json!(clean::cut_bytes(&m, 2000)));
    }
    // after the last try there is nothing to wait for, and an earlier wait no longer applies
    if status == "retry" && tries < MAX_TRIES {
        a.insert(
            "archiveRetryAfter".into(),
            json!(stamp(host.now() + retry_wait(tries))),
        );
    } else {
        a.insert("archiveRetryAfter".into(), Value::Null);
    }
    order_checked(
        host,
        &view,
        &id,
        vec![json!({ "op": "update", "id": id, "types": { MAIL: a } })],
    )?;
    Ok(
        json!({ "mail": id, "archiveTries": tries, "waiting": status == "retry" && tries < MAX_TRIES }),
    )
}
