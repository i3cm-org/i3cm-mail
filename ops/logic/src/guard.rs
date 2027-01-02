//! `checkMail`: hook on mails. Before every create and update, attributes only the module writes
//! (those of `sendRendered` and of the send window) are refused, when they change the stored
//! value, unless the order is the module's own, written as its carrier (`mail.module_only`); so is
//! a `sendStatus` that sets or ends `cancelled` or `queued`. Until it is frozen, a mail is
//! protected against every writer but the module (`Guard`): a mail held for a drone (placed for
//! sending, uncut, queued by earlier versions) as a whole; a received or sent mail, and a mail of
//! a campaign, in its header data, content, message texts, attachments, nested mails, links and
//! `archive`, while its folder, its flags on the server and attachable types stay free; the
//! mailing module's carrier still writes an unsent mail of a campaign, and such a mail may be
//! deleted. At the end of an order that links a letterhead to a mail, the mail must be a draft
//! (`mail.not_a_draft`).

use serde_json::{Map, Value, json};

use crate::import::part;
use crate::{Host, MAIL, error};

/// Attributes of a mail written only by the module, as its carrier.
pub const MODULE_ONLY: [&str; 13] = [
    "waitsFor",
    "direction",
    "directionBy",
    "archive",
    "sentCopy",
    "campaign",
    "campaignKey",
    "campaignSlot",
    "prerendered",
    "inWindow",
    "queueMailbox",
    "queuedAt",
    "retryAfter",
];
/// The attributes of `MODULE_ONLY` a clone leaves out (`@noClone` in the types): a clone never
/// holds them unless the clone operation gives them, so a value given there is compared with none,
/// not with the source's.
pub const NOT_CLONED: [&str; 9] = [
    "waitsFor",
    "campaign",
    "campaignKey",
    "campaignSlot",
    "prerendered",
    "inWindow",
    "queueMailbox",
    "queuedAt",
    "retryAfter",
];
/// What a queued mail is sent as: fixed while it is queued, except for the module.
pub const QUEUED_FIXED: [&str; 9] = [
    "to",
    "cc",
    "bcc",
    "recipients",
    "replyTo",
    "from",
    "subject",
    "messageId",
    "contentHash",
];

/// The ends a mail holds as data: while it is protected only the module links or unlinks them.
pub const MAIL_ENDS: [&str; 4] = ["mailbox", "carrier", "concerns", "duplicateOf"];

/// The refusal of a change to a protected mail (or a part of one).
pub(crate) fn fixed(id: &Value, what: &str) -> String {
    error(
        "mail.module_only",
        "a received or sent mail (until it is frozen), a mail of a campaign, and a mail placed for sending or waiting for a drone are written only by the module",
        json!({ "id": id, "attribute": what, "hint": "a mail placed for sending is taken back with withdrawSending; a received or sent mail keeps what it is (its folder and flags stay free); edit a copy as new to change it" }),
    )
}

/// Whether a mail's attributes make it held: queued, cancelled while in the send window
/// (filter `reportable`), where the sending drone may still hold it, or waiting for the TNEF
/// worker (`waitsFor`).
fn protected_attrs(a: &Map<String, Value>) -> bool {
    if a.get("waitsFor")
        .and_then(Value::as_str)
        .is_some_and(|w| !w.is_empty())
    {
        return true;
    }
    match a.get("sendStatus").and_then(Value::as_str) {
        Some("queued") => true,
        Some("cancelled") => a.get("inWindow").and_then(Value::as_bool) != Some(false),
        _ => false,
    }
}

/// Whether a mail is held for a drone (strict: nothing but the module writes it): uncut, placed
/// for sending, or queued or waiting for TNEF parts in the ways of earlier versions.
fn held(view: &Value) -> bool {
    crate::uncut::is_uncut(view)
        || crate::order::has_order(view)
        || part(view, MAIL).is_some_and(protected_attrs)
}

/// How a mail is protected against writers other than the module, until it is frozen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Guard {
    /// not protected (a draft, a mail whose sending failed or was withdrawn, a frozen mail, which
    /// the kernel protects)
    None,
    /// a mail of a campaign, or a finished message stored unchanged (`has_original`), not sent:
    /// protected like a sent one, but it may be deleted, and the mailing module's carrier
    /// (`create@mail:CampaignWrite` at the mail) still writes it
    Campaign,
    /// received (`mail:Imported`) or sent, not frozen yet: header data, content, message texts,
    /// attachments, nested mails, links and `archive` are the module's; folder, flags on the server
    /// and attachable types stay free; not deleted but by the module
    Open,
    /// held for a drone (`held`): nothing but the module writes it
    Held,
}

/// Whether a failure of processing work is being resolved: the kernel, in its own identity (the
/// nil account), writes the failure part (`<Type>Failure`: `resolution`, `resolvedAt`,
/// `resolvedBy`) and detaches it, and on a discard the work too. Failure types are the kernel's
/// alone (`failure.kernel_only` for everyone else), so every guard lets these writes through.
pub(crate) fn kernel_resolves(host: &dyn Host, params: &Value) -> bool {
    if !crate::order::is_kernel(host) {
        return false;
    }
    let op = params.get("op");
    match op.and_then(|o| o.get("op")).and_then(Value::as_str) {
        // the failure, and on a discard the work it belongs to; nothing else of the module
        Some("detach") => op
            .and_then(|o| o.get("type"))
            .and_then(Value::as_str)
            .is_some_and(|t| is_failure_type(t) || WORK_TYPES.contains(&t)),
        Some("update") => op
            .and_then(|o| o.get("types"))
            .and_then(Value::as_object)
            .is_some_and(|t| !t.is_empty() && t.keys().all(|k| is_failure_type(k))),
        _ => false,
    }
}

/// The processing types of this module (`@retries`): the kernel counts their failures and, on a
/// discard, detaches them.
pub const WORK_TYPES: [&str; 7] = [
    "mail:SendOrder",
    "mail:ArchiveOrder",
    "mail:RecheckOrder",
    "mail:CutRecord",
    "mail:Recheck",
    "mail:TnefOrder",
    "mail:ArchivePdf",
];

/// A failure type the kernel generates for a processing type of this module
/// (`mail:<Type>Failure`).
pub(crate) fn is_failure_type(t: &str) -> bool {
    t.strip_prefix("mail:")
        .and_then(|r| r.strip_suffix("Failure"))
        .is_some_and(|w| {
            WORK_TYPES
                .iter()
                .any(|k| k.strip_prefix("mail:") == Some(w))
        })
}

/// The marker of the mailing module's carrier at a mail of a campaign.
pub const CAMPAIGN_WRITE: &str = "create@mail:CampaignWrite";

/// Whether a mail holds a finished original that the module never builds: "has an original, do
/// not build". The module marks such a mail when it stores it finished (`prerendered`: `compose`
/// with `original`, `sendRendered`); only the module writes the mark. A draft the module built
/// from its Markdown holds a message as well, but no mark: it is built again when it is sent again.
/// Whether it gets an archive PDF and a sent copy is decided by `archive` and `sentCopy` alone.
pub(crate) fn has_original(view: &Value) -> bool {
    part(view, MAIL).is_some_and(marked_finished)
}

/// The mark of a mail stored finished (`prerendered`), on its attributes.
pub(crate) fn marked_finished(attrs: &Map<String, Value>) -> bool {
    attrs.get("prerendered").and_then(Value::as_bool) == Some(true)
}

/// The protection of a mail view, without the exemption of the mailing module.
pub(crate) fn guard_view(view: &Value) -> Guard {
    if crate::freeze::is_frozen(view) {
        return Guard::None;
    }
    if held(view) {
        return Guard::Held;
    }
    if crate::inbox::is_imported(view) || crate::order::is_sent(view) {
        return Guard::Open;
    }
    // a mail of a campaign, and a finished message stored unchanged (`has_original`: `compose`
    // with `original`, `sendRendered`), keep what was rendered until they are sent
    if part(view, MAIL).is_some_and(|a| {
        a.get("campaign")
            .and_then(Value::as_str)
            .is_some_and(|c| !c.is_empty())
    }) || has_original(view)
    {
        return Guard::Campaign;
    }
    Guard::None
}

/// The protection of a mail: itself, or (a nested mail) its top mail, following `carrier`, read
/// as the carrier; a mail of a campaign is not protected against the mailing module's carrier. A
/// mail the carrier cannot read is not protected.
pub(crate) fn guard_of(host: &dyn Host, id: &str) -> Guard {
    let Ok((top, v)) = crate::freeze::top_mail(host, id) else {
        return Guard::None;
    };
    let g = guard_view(&v);
    if g == Guard::Campaign && host.may(&top, CAMPAIGN_WRITE).unwrap_or(false) {
        return Guard::None;
    }
    g
}

/// Whether a mail is protected (any `Guard` but `None`).
pub(crate) fn protected_mail(host: &dyn Host, id: &str) -> bool {
    guard_of(host, id) != Guard::None
}

/// The types whose objects only the module writes and deletes (a send log goes with its mail,
/// which may be deleted then: not listed).
pub const MODULE_ONLY_TYPES: [&str; 14] = [
    "mail:SendOrder",
    "mail:ArchiveTask",
    "mail:Source",
    "mail:CursorKey",
    "mail:Campaign",
    "mail:CutRecord",
    "mail:Recheck",
    "mail:Imported",
    "mail:TnefOrder",
    "mail:ArchiveOrder",
    "mail:RecheckOrder",
    "mail:DeliveryEvent",
    "mail:Deposit",
    "mail:ArchivePdf",
];

/// Whether an existing object (`id`, read as the carrier) must not become a part of another
/// whole over a part reference of the module (`@partOf`): the kernel deletes the parts of a
/// deleted whole without their own delete hooks, so an object the module keeps from being deleted
/// would go with a whole made to be deleted. Such an object is a protected mail (also a nested
/// one, through its top mail), an object that points to a protected mail at its end `mail` or
/// `source` (an attachment, a deposit, an archive PDF), or one carrying a type only the module
/// writes. An object the carrier cannot read is none. The new object of a link the kernel makes
/// for a `create` with `sameWholeAs` or a clone (`new` = `"id"`, see [`new_end`]) is never asked:
/// it does not exist yet. A frozen object is left to the kernel, which links no frozen part.
pub(crate) fn kept_part(host: &dyn Host, id: &str) -> bool {
    let Ok(view) = host.get_as_system(id) else {
        return false;
    };
    if part(&view, MAIL).is_some() && protected_mail(host, id) {
        return true;
    }
    if ["mail", "source"]
        .iter()
        .flat_map(|e| crate::freeze::refs(&view, e))
        .any(|m| protected_mail(host, &m))
    {
        return true;
    }
    MODULE_ONLY_TYPES.iter().any(|t| part(&view, t).is_some())
}

/// Which end of a link does not exist yet, in a `before` hook on `link` for a link the kernel
/// makes for a new object (a `create` with `sameWholeAs`, a clone; kernel 0.13.0-beta.5): the
/// hook parameter `new`, `"id"` or `"other"`. `None` for explicit links (both ends exist) and in
/// every other hook. The hooks read only the end that exists.
pub(crate) fn new_end(params: &Value) -> Option<&str> {
    if params.get("phase").and_then(Value::as_str) != Some("before")
        || params.get("on").and_then(Value::as_str) != Some("link")
    {
        return None;
    }
    params
        .get("new")
        .and_then(Value::as_str)
        .filter(|n| matches!(*n, "id" | "other"))
}

/// The object a `delete` named, when the hooked object is a part deleted with it (the hook
/// parameter `deletedWith`, kernel 0.13.0-beta.5): the kernel runs the module's `delete` hooks for
/// a part deleted with a whole it hangs at over a reference foreign to the module (of another
/// module, or the kernel's own); within the module's own whole-part structure (a mail with its
/// attachments, nested mails and records) it runs none. `None` when the object itself is deleted.
pub(crate) fn deleted_with(params: &Value) -> Option<&str> {
    params
        .get("deletedWith")
        .and_then(Value::as_str)
        .filter(|w| !w.is_empty())
}

/// The refusal of linking `id` as a part over the module's reference at end `end` (see
/// `kept_part`).
pub(crate) fn kept_part_error(id: &str, end: &str) -> String {
    error(
        "mail.module_only",
        "this object is kept by the module and does not become a part of another whole",
        json!({ "id": id, "attribute": end, "hint": "a received, sent, queued or held mail, its attachments, and the module's own records stay where the module put them; copy the content into a new object instead" }),
    )
}

/// Attributes of a received or sent mail that stay free until it freezes: where it lies on the
/// server.
pub const FREE: [&str; 3] = ["folder", "folderUse", "flags"];

/// Whether a text type is one of the message's texts (content, `txt` or `html`); the derived texts
/// (`md`, `mdplain`) stay writable, as on a frozen mail.
pub(crate) fn message_text(t: Option<&str>) -> bool {
    matches!(t, Some(crate::TEXT_TXT | crate::TEXT_HTML | "txt" | "html"))
}

/// The first attribute an update writes in a type other than `own`, apart from `contentHash` (the
/// key `dms` derives from the content in its own hook).
pub(crate) fn foreign_change(params: &Value, own: &str) -> Option<String> {
    params
        .get("op")?
        .get("types")?
        .as_object()?
        .iter()
        .filter(|(t, _)| t.as_str() != own)
        // failure parts are written by the kernel alone (it resolves a failure): no change of the
        // mail's data
        .filter(|(t, _)| !is_failure_type(t))
        .filter_map(|(_, a)| a.as_object())
        .flat_map(|a| a.keys())
        .find(|k| k.as_str() != "contentHash")
        .cloned()
}

/// Whether an update of an attachment writes only attributes the guard leaves free: `contentHash`
/// (the key `dms` derives from the content) and the attributes of part types of other modules
/// (anything but `mail:MailAttachment` and `dms:Document`).
pub(crate) fn attachment_update_free(params: &Value) -> bool {
    params
        .get("op")
        .and_then(|o| o.get("types"))
        .and_then(Value::as_object)
        .is_some_and(|t| {
            t.iter()
                .filter(|(k, _)| matches!(k.as_str(), crate::ATTACHMENT | crate::DOCUMENT))
                .filter_map(|(_, v)| v.as_object())
                .flat_map(|a| a.keys())
                .all(|k| k == "contentHash")
        })
}

/// The source of a clone (`clonedFrom` of a `create` hook), when the hook runs for one.
pub(crate) fn cloned_from(params: &Value) -> Option<&str> {
    (params.get("on").and_then(Value::as_str) == Some("create"))
        .then(|| params.get("clonedFrom").and_then(Value::as_str))
        .flatten()
        .filter(|s| !s.is_empty())
}

/// Why a mail cannot be cloned, looked at in the source and (a nested mail) its top mail, read as
/// the carrier; `None` for an ordinary draft. A clone is a new draft: it takes over the values of
/// its source, and a mail that is more than a draft would come out as a received, sent, queued or
/// campaign mail it never was, or point to the campaign, the edition or the original of another.
/// A source the kernel does not know (`object.not_found`) is left to the kernel; any other failure
/// to read it (or its top mail) refuses the clone (`unreadable`).
pub(crate) fn clone_refusal(host: &dyn Host, src: &str) -> Option<&'static str> {
    let unknown = |e: &str| crate::mailbox::error_id(e).as_deref() == Some("object.not_found");
    let own = match host.get_as_system(src) {
        Ok(v) => v,
        Err(e) if unknown(&e) => return None,
        Err(_) => return Some("unreadable"),
    };
    let top = match crate::freeze::top_mail(host, src) {
        Ok((_, v)) => Some(v),
        Err(e) if unknown(&e) => None,
        Err(_) => return Some("unreadable"),
    };
    let reason = |v: &Value| -> Option<&'static str> {
        let a = part(v, MAIL);
        let status = a
            .and_then(|a| a.get("sendStatus"))
            .and_then(Value::as_str)
            .filter(|s| *s != "draft");
        if crate::freeze::is_frozen(v) {
            Some("frozen")
        } else if crate::inbox::is_imported(v) {
            Some("received")
        } else if part(v, crate::order::SEND_LOG).is_some()
            || status.is_some()
            || crate::order::is_sent(v)
        {
            Some("sent")
        } else if held(v) {
            Some("held")
        } else if !crate::freeze::refs(v, "campaignRef").is_empty()
            || crate::freeze::mail_attr(v, "campaign").is_some()
        {
            Some("campaign")
        } else if !crate::freeze::refs(v, "deposit").is_empty() {
            Some("deposit")
        } else if has_original(v) || v.get("content").is_some_and(|c| !c.is_null()) {
            Some("original")
        } else if !crate::freeze::refs(v, "letterheadEdition").is_empty() {
            Some("built")
        } else {
            None
        }
    };
    reason(&own).or_else(|| top.as_ref().and_then(reason))
}

/// `mail.not_clonable` for the clone of `src`, `why` as `clone_refusal` tells it.
pub(crate) fn not_clonable(src: &str, why: &str) -> String {
    error(
        "mail.not_clonable",
        "this mail cannot be cloned",
        json!({ "id": src, "reason": why, "hint": "only a draft without a campaign, an original or a send state is cloned; write a new draft or reply instead" }),
    )
}

pub fn check_mail(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if kernel_resolves(host, params) {
        return Ok(json!({}));
    }
    // a clone (`create` with `clonedFrom`): only an ordinary draft, for every caller
    if params.get("phase").and_then(Value::as_str) == Some("before")
        && let Some(src) = cloned_from(params)
    {
        if let Some(why) = clone_refusal(host, src) {
            return Err(not_clonable(src, why));
        }
        // what only the module writes comes over from the source as it is, or (marked
        // `@noClone`) stays empty: a value the clone operation gives instead (in `op.types`) is
        // refused, as at any create
        if !host.is_system()?
            && let Some(m) = params
                .get("op")
                .and_then(|o| o.get("types"))
                .and_then(|t| t.get(MAIL))
                .and_then(Value::as_object)
        {
            let stored = host
                .get_as_system(src)
                .ok()
                .and_then(|v| part(&v, MAIL).cloned())
                .unwrap_or_default();
            let status = |v: Option<&Value>| match v.and_then(Value::as_str) {
                None | Some("draft") => None,
                Some(s) => Some(s.to_string()),
            };
            let changed = MODULE_ONLY
                .iter()
                .copied()
                .find(|k| {
                    m.get(*k).is_some_and(|v| {
                        let was = if NOT_CLONED.contains(k) {
                            &Value::Null
                        } else {
                            stored.get(*k).unwrap_or(&Value::Null)
                        };
                        v != was
                    })
                })
                .or_else(|| {
                    (status(m.get("sendStatus")) != status(stored.get("sendStatus")))
                        .then_some("sendStatus")
                });
            if let Some(k) = changed {
                return Err(error(
                    "mail.module_only",
                    "this attribute of a mail is written only by the module",
                    json!({ "id": params.get("id"), "attribute": k, "hint": "leave this attribute out of the clone; it comes over from the source, or stays empty where the clone leaves it out" }),
                ));
            }
        }
        return Ok(json!({}));
    }
    let id = params.get("id").cloned().unwrap_or(Value::Null);
    match params.get("phase").and_then(Value::as_str) {
        Some("before") => {
            let on = params.get("on").and_then(Value::as_str);
            // a protected mail keeps its ends: a queued one relinked to another mailbox would
            // leave the queue of its mailbox and lie in a room its sender did not choose
            if matches!(on, Some("link" | "unlink")) {
                let end = params.get("end").and_then(Value::as_str).unwrap_or("");
                // which mail a mail replaces is the module's record of a re-check, at either end
                if matches!(end, "replaces" | "replacedBy") && !host.is_system()? {
                    return Err(error(
                        "mail.module_only",
                        "which mail a mail replaces is written only by the module",
                        json!({ "id": id, "attribute": end, "hint": "a re-check of the cutting drone that finds a difference links it" }),
                    ));
                }
                // which campaign a mail belongs to is set by the module when it queues the mail and
                // ended by the module when the mail freezes: nobody else links or unlinks it
                if end == "campaignRef" && !host.is_system()? {
                    return Err(error(
                        "mail.module_only",
                        "which campaign a mail belongs to is written only by the module",
                        json!({ "id": id, "attribute": end, "hint": "sendRendered links the mails of a mailing to their campaign; the link ends when the mail freezes" }),
                    ));
                }
                if !MAIL_ENDS.contains(&end) || host.is_system()? {
                    return Ok(json!({}));
                }
                // a link the kernel makes for a new object (`sameWholeAs`, a clone): the end
                // named by `new` does not exist yet and is not read
                let new = new_end(params);
                if new != Some("id") && id.as_str().is_some_and(|i| protected_mail(host, i)) {
                    return Err(fixed(&id, end));
                }
                // the part a link at `carrier` makes goes when its carrier is deleted (the
                // kernel runs no delete hooks of this module within its own whole-part
                // structure): no object the module keeps becomes one (also an attachment or a
                // record of the module that was given the type of a mail)
                if end == "carrier"
                    && on == Some("link")
                    && new != Some("id")
                    && let Some(i) = id.as_str()
                    && kept_part(host, i)
                {
                    return Err(kept_part_error(i, end));
                }
                // a mail nested into a protected mail would become its part: the would-be carrier
                // is guarded as well (as `checkAttachment` guards the mail of a new attachment)
                if end == "carrier"
                    && new != Some("other")
                    && let Some(other) = params.get("other").and_then(Value::as_str)
                    && protected_mail(host, other)
                {
                    return Err(fixed(&json!(other), "embedded"));
                }
                return Ok(json!({}));
            }
            // a protected mail is not deleted but by the module (a nested one follows its top
            // mail); an unsent mail of a campaign may be deleted. The same holds for a mail
            // deleted with a whole of another module or of the kernel (`deletedWith`, e.g. a
            // document of `dms`, a task, a folder): the kernel runs this hook for it, and a
            // refusal refuses the delete of that whole; within the module's own structure (a
            // nested mail with its top mail) the kernel runs no hook
            if on == Some("delete") {
                if !host.is_system()?
                    && id
                        .as_str()
                        .is_some_and(|i| matches!(guard_of(host, i), Guard::Open | Guard::Held))
                {
                    return Err(fixed(&id, "delete"));
                }
                return Ok(json!({}));
            }
            // the content of a protected mail and the texts of its message (`txt`, `html`) are fixed:
            // the drone sends what was queued; the derived texts (`md`, the searchable text) are not
            // the message and stay writable
            if matches!(on, Some("content" | "text")) {
                let text = params.get("textType").and_then(Value::as_str);
                if (on == Some("text") && !message_text(text)) || host.is_system()? {
                    return Ok(json!({}));
                }
                if id.as_str().is_some_and(|i| protected_mail(host, i)) {
                    return Err(fixed(
                        &id,
                        params
                            .get("on")
                            .and_then(Value::as_str)
                            .unwrap_or("content"),
                    ));
                }
                return Ok(json!({}));
            }
            // the other parts of a protected mail (its document part: title, date) are fixed too;
            // only the duplicate key `dms` derives from the content passes
            // (attachable types of a received or sent mail stay free: modules record their work there)
            if params
                .get("op")
                .and_then(|o| o.get("op"))
                .and_then(Value::as_str)
                == Some("update")
                && let Some(t) = foreign_change(params, MAIL)
                && !host.is_system()?
                && let Some(i) = id.as_str()
            {
                let g = guard_of(host, i);
                let document = params
                    .get("op")
                    .and_then(|o| o.get("types"))
                    .and_then(|t| t.get(crate::DOCUMENT))
                    .and_then(Value::as_object)
                    .and_then(|a| a.keys().find(|k| k.as_str() != "contentHash").cloned());
                if g == Guard::Held {
                    return Err(fixed(&id, &t));
                }
                if g != Guard::None
                    && let Some(k) = document
                {
                    return Err(fixed(&id, &k));
                }
            }
            let Some(m) = params
                .get("op")
                .and_then(|o| o.get("types"))
                .and_then(|t| t.get(MAIL))
                .and_then(Value::as_object)
            else {
                return Ok(json!({}));
            };
            // `sendStatus` is looked at for `cancelled` (only the module sets it or ends it) and for
            // `queued` (only the module queues a mail or takes it out of the queue); what a queued
            // mail is sent as is looked at too
            let status_written = m.contains_key("sendStatus");
            if host.is_system()? {
                return Ok(json!({}));
            }
            // a value written back unchanged passes (a client saving the whole object)
            // a create has nothing stored; an update whose object cannot be read fails with that
            let stored = match id.as_str().filter(|_| {
                params
                    .get("op")
                    .and_then(|o| o.get("op"))
                    .and_then(Value::as_str)
                    != Some("create")
            }) {
                Some(i) => part(&host.get_as_system(i)?, MAIL)
                    .cloned()
                    .unwrap_or_default(),
                None => Map::new(),
            };
            let status_of = |a: &Map<String, Value>| {
                a.get("sendStatus")
                    .and_then(Value::as_str)
                    .map(String::from)
            };
            let (was, will) = (
                status_of(&stored),
                if status_written {
                    status_of(m)
                } else {
                    status_of(&stored)
                },
            );
            let moved = |s: &str| (was.as_deref() == Some(s)) != (will.as_deref() == Some(s));
            let status_changed = status_written && (moved("cancelled") || moved("queued"));
            let changes = |k: &str| {
                m.get(k)
                    .is_some_and(|v| v != stored.get(k).unwrap_or(&Value::Null))
            };
            // a mail created by a writer (`draft` creates a draft in the caller's identity) is
            // written here: it may carry the direction the module gives such a mail, `out` by
            // `module`, and no other
            let creates = params
                .get("op")
                .and_then(|o| o.get("op"))
                .and_then(Value::as_str)
                == Some("create");
            let written_here = creates
                && m.get("direction").and_then(Value::as_str) == Some(crate::direction::OUT)
                && m.get("directionBy").and_then(Value::as_str)
                    == Some(crate::direction::BY_MODULE);
            if let Some(k) = MODULE_ONLY
                .iter()
                .copied()
                .filter(|k| !(written_here && matches!(*k, "direction" | "directionBy")))
                .find(|k| changes(k))
                .or(status_changed.then_some("sendStatus"))
            {
                return Err(error(
                    "mail.module_only",
                    "this attribute of a mail is written only by the module",
                    json!({ "id": id, "attribute": k, "hint": "queue rendered mails with sendRendered; leave this attribute as it is" }),
                ));
            }
            // a queued mail (and one cancelled from the window, which the drone may still hold, and
            // one waiting for its TNEF parts, or a mail nested in such a one) changes only through
            // the module
            let g = match id.as_str() {
                Some(i) if !stored.is_empty() => guard_of(host, i),
                _ => Guard::None,
            };
            if (protected_attrs(&stored) || g == Guard::Held)
                && let Some(k) = QUEUED_FIXED
                    .iter()
                    .copied()
                    .find(|k| changes(k))
                    .or_else(|| m.keys().map(String::as_str).find(|k| changes(k)))
            {
                return Err(fixed(&id, k));
            }
            // a received or sent mail (and one of a campaign) keeps what it is until it freezes;
            // where it lies on the server stays free
            if matches!(g, Guard::Open | Guard::Campaign)
                && let Some(k) = m
                    .keys()
                    .map(String::as_str)
                    .filter(|k| !FREE.contains(k))
                    .find(|k| changes(k))
            {
                return Err(fixed(&id, k));
            }
            Ok(json!({}))
        }
        Some("commit") => {
            let triggers = params
                .get("triggers")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let links = triggers.iter().any(|t| {
                matches!(
                    t.get("end").and_then(Value::as_str),
                    Some("letterhead" | "letterheadSeries")
                ) && t.get("on").and_then(Value::as_str) == Some("link")
            });
            let Some(mail) = id.as_str().filter(|_| links) else {
                return Ok(json!({}));
            };
            // a mail gone by the end of the order is fine
            let Ok(view) = host.get_as_system(mail) else {
                return Ok(json!({}));
            };
            let status = part(&view, MAIL)
                .and_then(|a| a.get("sendStatus"))
                .and_then(Value::as_str)
                .map(String::from);
            if status.as_deref() != Some("draft")
                || crate::order::has_order(&view)
                || crate::order::is_sent(&view)
            {
                return Err(error(
                    "mail.not_a_draft",
                    "only a draft can get a letterhead",
                    json!({ "id": mail, "sendStatus": status, "hint": "make a new draft with the letterhead" }),
                ));
            }
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}
