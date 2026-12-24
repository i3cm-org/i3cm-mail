//! Archive PDF: a faithful PDF/A copy of a mail (header, body with its inline images, list of
//! attachments), made by a worker outside the module from the frozen mail and stored as a
//! `mail:ArchivePdf` of its own that points to the mail (`source`) and freezes when it is made
//! (`@autoFreeze`). The work list is one `mail:ArchiveTask` per mail, made when the mail freezes
//! and lying in `mail-work/archive` while it is open. The module only hands out the job
//! (`archiveJob`), stores the result (`storeArchivePdf`), records failures (`failArchivePdf`) and
//! opens a failed task again (`retryArchive`); it never renders anything itself. Archive PDFs
//! stored by earlier versions stay parts of their mail (`mail`).

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::freeze::refs;
use crate::import::part;
use crate::send::retry_wait;
use crate::work::{self, Report, WORK_ARCHIVE};
use crate::{ARCHIVE, ARCHIVE_TASK, Host, LINK_ARCHIVE_SOURCE, MAIL, MAILBOX, clean, error};

/// Tries of the worker before a task becomes `failed` and leaves `needsArchivePdf`.
pub const MAX_TRIES: u64 = 3;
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

/// An archive task with its mail, read as the carrier.
struct Task {
    id: String,
    view: Value,
    mail: String,
}

fn task_status(view: &Value) -> Option<String> {
    part(view, ARCHIVE_TASK)
        .and_then(|a| a.get("status"))
        .and_then(Value::as_str)
        .map(String::from)
}

fn no_task(id: &str) -> String {
    error(
        "mail.not_waiting",
        "no archive task waits for this mail",
        json!({ "id": id, "hint": "nothing to do: the mail is archived, its task failed (retryArchive), or it is not frozen yet" }),
    )
}

/// The archive task `id` names: the task itself, or the task of the mail `id` (as the filter gives
/// the task, and an importer of archive PDFs knows the mail). Read as the carrier, so the answer
/// does not depend on what the caller reads; `mail.not_waiting` when there is none.
fn task_of(host: &dyn Host, id: &str) -> Result<Task, String> {
    let view = host.get_as_system(id).map_err(|_| no_task(id))?;
    if part(&view, ARCHIVE_TASK).is_some() {
        let mail = refs(&view, "source")
            .into_iter()
            .next()
            .ok_or_else(|| no_task(id))?;
        return Ok(Task {
            id: id.to_string(),
            view,
            mail,
        });
    }
    if part(&view, MAIL).is_none() {
        return Err(error(
            "mail.not_a_mail",
            "the object is neither a mail nor an archive task",
            json!({ "id": id, "hint": "give the id of an archive task from needsArchivePdf, or of its mail" }),
        ));
    }
    let task = refs(&view, "archiveTask")
        .into_iter()
        .next()
        .ok_or_else(|| no_task(id))?;
    let tv = host.get_as_system(&task).map_err(|_| no_task(id))?;
    Ok(Task {
        id: task,
        view: tv,
        mail: id.to_string(),
    })
}

/// The caller must be the archiving worker of the task: it is open, lies in the work room
/// `mail-work/archive` and the caller holds the marker `mail:Report` there (profile `archiver`).
/// Else `mail.not_waiting` (no open task there: a repeated or late report) or `mail.not_archiver`.
fn check_archiver(host: &dyn Host, t: &Task) -> Result<(), String> {
    if task_status(&t.view).as_deref() != Some("open") {
        return Err(no_task(&t.mail));
    }
    match work::report(host, &t.id, WORK_ARCHIVE)? {
        Report::Ok => Ok(()),
        Report::NotWaiting => Err(no_task(&t.mail)),
        Report::Denied => Err(error(
            "mail.not_archiver",
            "the archive task does not wait for you",
            json!({ "id": t.id, "hint": "report only tasks taken from the filter readyToArchive, as the archiving worker" }),
        )),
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

/// `archiveJob {id}` (`id` the archive task or its mail): what the worker needs: `{worker, task,
/// archiveTask, inputs: [{name: "eml", object, sha256}]}`. `object` is the mail, `sha256` the hash
/// of its original; without an open task `mail.not_waiting`, a mail without original gives
/// `mail.no_content`. It reads only; the mail is read in the caller's identity.
pub fn archive_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the archive task or its mail) is required",
            "give the id of a task from readyToArchive",
        )
    })?;
    let t = task_of(host, &id)?;
    if task_status(&t.view).as_deref() != Some("open") {
        return Err(no_task(&t.mail));
    }
    let view = host.get(&t.mail)?;
    let sha = sha_of(&view).ok_or_else(|| {
        error(
            "mail.no_content",
            "the mail has no original",
            json!({ "id": t.mail, "hint": "only mails with their .eml can be archived" }),
        )
    })?;
    Ok(
        json!({ "worker": "archive-pdf", "task": {}, "archiveTask": t.id, "inputs": [ { "name": "eml", "object": t.mail, "sha256": sha } ] }),
    )
}

/// `storeArchivePdf {id, status: "done", upload, mediaType?, filename?, sha256?, tool?, toolVersion?,
/// pdfA?, pages?, warnings?, metrics?}` (`id` the archive task or its mail): stores the PDF as a new
/// `mail:ArchivePdf` pointing to the mail (`source`), in the room of the mail, frozen as it is made,
/// and deletes the task. The mail must be frozen (`mail.not_frozen`); it does not change. `sha256`
/// is the hash of the original the PDF was made from (as `archiveJob` gave it); when it is given
/// and is not the original's, the PDF is refused (`mail.content_changed`). The upload is read in
/// the caller's identity and must be a PDF (`mail.not_a_pdf`); an upload larger than module code
/// may read is taken without that check, unread, as there is no size limit of the module; everything is written as carrier `system`, in one order expecting the
/// task's version, after the caller is found to be the worker; that order assigns the caller's
/// upload itself, which uses it up. Of `metrics` only `pages` is used, when `pages` is missing.
/// Returns `{mail, archivePdf, archiveTask}`.
/// The kernel's refusal to hand module code an upload above its limit.
fn too_large_to_read(e: &str) -> bool {
    serde_json::from_str::<Value>(e)
        .ok()
        .and_then(|k| k.get("error_id").and_then(Value::as_str).map(String::from))
        .as_deref()
        == Some("module.content_too_large")
}

pub fn store_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the archive task or its mail) is required",
            "give the id of the task or of the mail",
        )
    })?;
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
    let t = task_of(host, &id)?;
    check_archiver(host, &t)?;
    let mail = t.mail.clone();
    let sv = host.get_as_system(&mail)?;
    if !crate::freeze::is_frozen(&sv) {
        return Err(error(
            "mail.not_frozen",
            "the mail is not frozen yet",
            json!({ "id": mail, "hint": "an archive PDF is made of a frozen mail only" }),
        ));
    }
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
    // the header is checked when module code may read the upload; a larger PDF is taken unread,
    // since the carrier assigns the upload itself and only the operator's upload limit applies
    match host.upload(&upload) {
        Ok(data) if !data.starts_with(b"%PDF-") => {
            return Err(error(
                "mail.not_a_pdf",
                "the upload is not a PDF",
                json!({ "upload": upload, "hint": "upload the PDF file the worker made" }),
            ));
        }
        Ok(_) => {}
        Err(e) if too_large_to_read(&e) => {}
        Err(e) => return Err(e),
    }
    let room = crate::freeze::room_of_mail(host, &sv).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the mail has no room",
            json!({ "id": mail, "hint": "give the id of a mail in a room of the module" }),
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
    // the original the PDF was made from
    if let Some(sha) = &current {
        a.insert("fromSha256".into(), json!(sha));
    }
    let ops = vec![
        json!({ "op": "create", "ref": "p", "room": room, "types": { ARCHIVE: a } }),
        json!({ "op": "link", "reference": LINK_ARCHIVE_SOURCE, "from": "p", "to": mail }),
        // the caller's own upload, handed to this operation: the kernel lets the carrier assign it,
        // which uses it up (a copy would leave it open and count against the caller's open uploads)
        json!({ "op": "content", "id": "p", "mediaType": "application/pdf", "filename": filename, "upload": upload }),
        json!({ "op": "delete", "id": t.id }),
    ];
    let created = order_checked(host, &t.view, &t.id, ops).map_err(|e| {
        // the only upload in the order is the caller's: when the carrier cannot find it while the
        // caller still can, the kernel does not let the carrier assign it (kernels before 0.12
        // may not); an upload gone meanwhile keeps the kernel's own error
        let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
        // (the read again is the only way module code has to see that the upload still exists)
        if kernel.get("error_id").and_then(Value::as_str) == Some("upload.not_found") && host.upload(&upload).map_or_else(|e| too_large_to_read(&e), |_| true) {
            error("mail.kernel_too_old", "the kernel refused the worker's upload for the carrier", json!({ "needs": "kernel 0.12 or later", "upload": upload, "cause": kernel, "hint": "do not report a try: release the task, delete or keep the upload, and stop archiving until the operator has updated the kernel" }))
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
    Ok(json!({ "mail": mail, "archivePdf": pdf, "archiveTask": t.id }))
}

/// `failArchivePdf {id, status: "failed" | "retry", errorId?, description?, error?, hint?}` (`id`
/// the archive task or its mail): counts the try (`tries` at the task) and keeps the error
/// (`error`: `errorId: description`, or what is given). `retry` lets the task wait (`retryAfter`,
/// by `retry_wait`: 1 minute after the first try, 5 after the second) until the next try;
/// `failed`, and the third try, make the task `failed`: it leaves `needsArchivePdf` and the work
/// room until `retryArchive`. `hint` is ignored. Only reports count: a worker that dies without
/// one leaves the task waiting as it was. Written as carrier `system` after the caller is found to
/// be the worker, expecting the task's version. Returns `{mail, archiveTask, archiveTries,
/// waiting}`.
pub fn fail_archive_pdf(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the archive task or its mail) is required",
            "give the id of the task or of the mail",
        )
    })?;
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
    let t = task_of(host, &id)?;
    check_archiver(host, &t)?;
    let tries = part(&t.view, ARCHIVE_TASK)
        .and_then(|a| a.get("tries"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
        + 1;
    let waiting = status == "retry" && tries < MAX_TRIES;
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
    a.insert("tries".into(), json!(tries));
    if let Some(m) = message {
        a.insert("error".into(), json!(clean::cut_bytes(&m, 2000)));
    }
    let mut ops = vec![];
    if waiting {
        a.insert(
            "retryAfter".into(),
            json!(stamp(host.now() + retry_wait(tries))),
        );
    } else {
        // after the last try there is nothing to wait for
        a.insert("status".into(), json!("failed"));
        a.insert("retryAfter".into(), Value::Null);
        let archive = work::room_id(host, WORK_ARCHIVE)?;
        if work::lies_in(&t.view, &archive) {
            ops.push(json!({ "op": "remove", "id": t.id, "room": archive }));
        }
    }
    ops.insert(
        0,
        json!({ "op": "update", "id": t.id, "types": { ARCHIVE_TASK: a } }),
    );
    order_checked(host, &t.view, &t.id, ops)?;
    Ok(json!({ "mail": t.mail, "archiveTask": t.id, "archiveTries": tries, "waiting": waiting }))
}

/// `retryArchive {id}` (`id` the archive task or its mail): opens a `failed` task again (`open`,
/// tries, error and wait cleared, back in `mail-work/archive`), as the carrier, for a caller who
/// may write the mail's mailbox (`mailboxAdmin`; for a mail without mailbox, one who may write the
/// mail), `rights.denied` otherwise. `mail.not_failed` for a task that is not `failed`.
pub fn retry_archive(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the archive task or its mail) is required",
            "give the id of a failed task or of its mail",
        )
    })?;
    let t = task_of(host, &id)?;
    let mv = host.get_as_system(&t.mail)?;
    let allowed = match refs(&mv, "mailbox").into_iter().next() {
        Some(mb) => host.may(&mb, &format!("write@{MAILBOX}"))?,
        None => host.may(&t.mail, &format!("write@{MAIL}"))?,
    };
    if !allowed {
        return Err(error(
            "rights.denied",
            "you may not manage the archive of this mail",
            json!({ "id": id, "hint": "ask for the profile mailboxAdmin at the mailbox" }),
        ));
    }
    let status = task_status(&t.view);
    if status.as_deref() != Some("failed") {
        return Err(error(
            "mail.not_failed",
            "the archive task has not failed",
            json!({ "id": t.id, "status": status, "hint": "nothing to do: the task still waits for the worker" }),
        ));
    }
    let archive = work::room_id(host, WORK_ARCHIVE)?;
    let mut ops = vec![
        json!({ "op": "update", "id": t.id, "types": { ARCHIVE_TASK: { "status": "open", "tries": null, "error": null, "retryAfter": null } } }),
    ];
    if !work::lies_in(&t.view, &archive) {
        ops.push(json!({ "op": "place", "id": t.id, "room": archive }));
    }
    order_checked(host, &t.view, &t.id, ops)?;
    Ok(json!({ "mail": t.mail, "archiveTask": t.id, "status": "open" }))
}

/// `checkModuleOnly` (hook before `create`, `update`, `delete`, `link` and `unlink` of
/// `mail:ArchiveTask`, `mail:Source` and `mail:Recheck`, `create`, `update`, `delete` of
/// `mail:CutRecord`, `create`, `update`, `delete` and `link` of `mail:Campaign`, `create`, `update`
/// and `delete` of `mail:SendOrder` and `mail:SendLog`, and `create` of the markers
/// `mail:OwnMailbox` and `mail:SendRight`): an order to send may be attached by others with
/// `resendIfUnclear` at most, and is detached by the module only (`withdrawSending`; the kernel
/// discarding its failure, in the kernel's own identity, is let through);
/// only the module writes them, as its carrier
/// (`mail.module_only`). Placing and removing run no hook: only the carrier holds those rights.
pub fn check_module_only(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("phase").and_then(Value::as_str) != Some("before") || host.is_system()? {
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
    let hint = match params.get("type").and_then(Value::as_str) {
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
        Some("mail:Campaign") => {
            "a campaign changes through sendRendered, pauseCampaign, resumeCampaign, cancelCampaign and deleteCampaign"
        }
        _ => {
            "archive tasks change through the archiving worker's reports and retryArchive; sources through addSource; cut records through the cutting drone's reports and retryCut; re-checks through the cutting drone's reports"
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
