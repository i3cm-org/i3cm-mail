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

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn bad(param: &str, description: &str, hint: &str) -> String {
    error("mail.bad_params", description, json!({ "param": param, "hint": hint }))
}

fn str_param(params: &Value, key: &str) -> Option<String> {
    params.get(key).and_then(Value::as_str).map(clean::line).filter(|s| !s.is_empty())
}

fn short(params: &Value, key: &str) -> Option<String> {
    str_param(params, key).map(|s| clean::cut_bytes(&s, 2000).to_string())
}

/// The mail with its attributes, readable by the caller.
fn mail(host: &dyn Host, id: &str) -> Result<(Value, Map<String, Value>), String> {
    let view = host.get(id)?;
    let attrs = part(&view, MAIL).cloned().ok_or_else(|| error("mail.not_a_mail", "the object is not a mail", json!({ "id": id, "hint": "give the id of a mail:Mail" })))?;
    Ok((view, attrs))
}

/// The caller must be allowed to write the mail. The profile `archiver` of the archiving worker
/// gives that only while the mail waits for its archive (filter `needsArchivePdf`); else
/// `mail.not_archiver`.
fn check_archiver(host: &dyn Host, id: &str) -> Result<(), String> {
    if host.may(id, "write@mail:Mail")? {
        Ok(())
    } else {
        Err(error("mail.not_archiver", "the mail does not wait for an archive PDF from you", json!({ "id": id, "hint": "report only mails taken from the filter readyToArchive, as the archiving worker" })))
    }
}

/// `archiveJob {id}`: what the worker needs: `{worker, task, inputs: [{name: "eml", object, sha256}]}`.
/// `object` is the mail, `sha256` the hash of its original; a mail without original gives
/// `mail.no_content`. It reads only.
pub fn archive_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| bad("id", "id (the mail) is required", "give the id of a mail"))?;
    let (view, _) = mail(host, &id)?;
    let sha = view.get("content").and_then(|c| c.get("sha256")).and_then(Value::as_str).filter(|s| !s.is_empty());
    let sha = sha.ok_or_else(|| error("mail.no_content", "the mail has no original", json!({ "id": id, "hint": "only mails with their .eml can be archived" })))?;
    Ok(json!({ "worker": "archive-pdf", "task": {}, "inputs": [ { "name": "eml", "object": id, "sha256": sha } ] }))
}

/// `storeArchivePdf {id, status: "done", upload, mediaType?, filename?, tool?, toolVersion?, pdfA?,
/// pages?, warnings?, metrics?}`: stores the PDF as the mail's `mail:ArchivePdf`, replacing an
/// earlier one, and marks the mail as archived (`archivePdfAt`). The upload is read in the caller's
/// identity and must be a PDF (`mail.not_a_pdf`) of at most `MAX_PDF` bytes (`mail.too_large`);
/// everything is written as carrier `system`, in one order, after the caller is found to be the
/// worker. Of `metrics` only `pages` is used, when `pages` is missing. Returns `{mail, archivePdf, replaced}` (`replaced`: the number of
/// earlier archive PDFs deleted).
pub fn store_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| bad("id", "id (the mail) is required", "give the id of the mail"))?;
    if str_param(params, "status").as_deref() != Some("done") {
        return Err(bad("status", "status must be done", "report failures with failArchivePdf"));
    }
    let upload = str_param(params, "upload").ok_or_else(|| bad("upload", "upload (the handle of the PDF) is required", "upload the PDF and give its handle"))?;
    let media = str_param(params, "mediaType").unwrap_or_else(|| "application/pdf".into());
    // compared without parameters, as the kernel stores media types
    if !media.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/pdf") {
        return Err(bad("mediaType", "the archive must be a PDF", "give application/pdf"));
    }
    let (view, _) = mail(host, &id)?;
    check_archiver(host, &id)?;
    let data = host.upload(&upload).map_err(|e| {
        let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
        if kernel.get("error_id").and_then(Value::as_str) == Some("module.content_too_large") {
            error("mail.too_large", "the PDF is larger than module code can read", json!({ "limit": MAX_PDF, "hint": "make a smaller PDF (lower image resolution)" }))
        } else {
            e
        }
    })?;
    if !data.starts_with(b"%PDF-") {
        return Err(error("mail.not_a_pdf", "the upload is not a PDF", json!({ "upload": upload, "hint": "upload the PDF file the worker made" })));
    }
    let room = view.get("room").and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.not_a_mail", "the mail has no room", json!({ "id": id, "hint": "give the id of a mail you can read" })))?;
    let filename = str_param(params, "filename").and_then(|f| clean::filename(&f)).unwrap_or_else(|| "archive.pdf".into());

    let mut a = Map::new();
    for key in ["tool", "toolVersion", "pdfA"] {
        if let Some(v) = short(params, key) {
            a.insert(key.into(), json!(v));
        }
    }
    // a worker that reports only its metrics gives the page count there
    if let Some(p) = params.get("pages").and_then(Value::as_u64).or_else(|| params.get("metrics").and_then(|m| m.get("pages")).and_then(Value::as_u64)) {
        a.insert("pages".into(), json!(p));
    }
    let warnings: Vec<String> = params.get("warnings").and_then(Value::as_array).map(|w| w.iter().filter_map(Value::as_str).map(clean::line).filter(|s| !s.is_empty()).map(|s| clean::cut_bytes(&s, 2000).to_string()).take(100).collect()).unwrap_or_default();
    if !warnings.is_empty() {
        a.insert("warnings".into(), json!(warnings));
    }
    // the original the PDF was made from, to tell a stale archive
    if let Some(sha) = view.get("content").and_then(|c| c.get("sha256")).and_then(Value::as_str) {
        a.insert("fromSha256".into(), json!(sha));
    }
    let mut ops: Vec<Value> = Vec::new();
    let earlier: Vec<String> = view.get("references").and_then(|r| r.get("archivePdf")).and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
    for old in &earlier {
        ops.push(json!({ "op": "delete", "id": old }));
    }
    ops.push(json!({ "op": "create", "ref": "p", "room": room, "types": { ARCHIVE: a } }));
    ops.push(json!({ "op": "link", "reference": LINK_ARCHIVE, "from": "p", "to": id }));
    let handle = host.put_upload_as_system(&data, "application/pdf", &filename)?;
    ops.push(json!({ "op": "content", "id": "p", "mediaType": "application/pdf", "filename": filename, "upload": handle }));
    let now = host.now();
    ops.push(json!({ "op": "update", "id": id, "types": { MAIL: { "archivePdfAt": stamp(now) } } }));
    let created = host.order_as_system(&Value::Array(ops))?;
    let pdf = created.get("p").and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report the archive PDF", json!({ "hint": "report this to the operator of the instance" })))?;
    Ok(json!({ "mail": id, "archivePdf": pdf, "replaced": earlier.len() }))
}

/// `failArchivePdf {id, status: "failed" | "retry", errorId?, description?, error?, hint?}`: counts
/// the try (`archiveTries`) and keeps the error (`archiveError`: `errorId: description`, or what is
/// given). `failed` ends the tries (it sets them to `MAX_TRIES` at least), `retry` lets the mail
/// wait (`archiveRetryAfter`, by `retry_wait`: 1 minute after the first try, 5 after the second)
/// until the next try; with the third try the mail leaves `needsArchivePdf`. `hint` is ignored.
/// Written as carrier `system` after the caller is found to be the worker. Returns
/// `{mail, archiveTries, waiting}`.
pub fn fail_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| bad("id", "id (the mail) is required", "give the id of the mail"))?;
    let status = str_param(params, "status");
    let status = match status.as_deref() {
        Some(s @ ("failed" | "retry")) => s.to_string(),
        _ => return Err(bad("status", "status must be failed or retry", "report failed (giving up) or retry (trying again later)")),
    };
    let (_, attrs) = mail(host, &id)?;
    let tries_so_far = attrs.get("archiveTries").and_then(Value::as_u64).unwrap_or(0);
    if attrs.get("archivePdfAt").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) || tries_so_far >= MAX_TRIES {
        return Err(error("mail.not_waiting", "the mail does not wait for an archive PDF", json!({ "id": id, "archiveTries": tries_so_far, "hint": "nothing to report: it is archived or its tries are over" })));
    }
    check_archiver(host, &id)?;
    let tries = attrs.get("archiveTries").and_then(Value::as_u64).unwrap_or(0) + 1;
    let tries = if status == "failed" { tries.max(MAX_TRIES) } else { tries };
    let message = match (short(params, "errorId"), short(params, "description"), short(params, "error")) {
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
    if status == "retry" {
        a.insert("archiveRetryAfter".into(), json!(stamp(host.now() + retry_wait(tries))));
    }
    host.order_as_system(&json!([{ "op": "update", "id": id, "types": { MAIL: a } }]))?;
    Ok(json!({ "mail": id, "archiveTries": tries, "waiting": status == "retry" && tries < MAX_TRIES }))
}
