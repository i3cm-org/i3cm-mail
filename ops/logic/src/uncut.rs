//! Uncut mails: an original larger than module code reads (or one the module's own reading gives
//! up on) is stored as it came, with its header data empty and `waitsFor: "cut"`, in the work room
//! `mail-work/cut`, until the cutting drone reports what it read (`cutMail`). The duplicate check
//! of this first stage compares the stored original (`_content.sha256`); the key follows when the
//! mail is cut.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::import::items;
use crate::work::{WORK_CUT, lies_in, room_id};
use crate::{Host, LINK_DUPLICATE, LINK_MAILBOX, MAIL, error};

/// The value of `waitsFor` while a mail waits for the cutting drone.
pub const WAITS_CUT: &str = "cut";

/// Errors of the module's own reading after which the mail is stored uncut for the drone, whose
/// limits are higher.
pub const DRONE_CUTS: [&str; 4] = [
    "mail.unparsable",
    "mail.too_many_parts",
    "mail.depth_exceeded",
    "module.content_too_large",
];

/// Whether an error (of the kernel or of the module's reading) means: store the mail uncut.
pub fn cut_by_drone(err: &str) -> bool {
    let v: Value = serde_json::from_str(err).unwrap_or(Value::Null);
    v.get("error_id")
        .and_then(Value::as_str)
        .is_some_and(|id| DRONE_CUTS.contains(&id) || id == "mail.too_large")
}

/// What `import` knows of an uncut mail.
pub struct Uncut<'a> {
    /// the room the mail is created in, and the mailbox's room when that differs (a connection's
    /// mailbox: created in `mail-private`, placed in its room)
    pub create_room: &'a str,
    pub room: &'a str,
    pub also: Option<&'a str>,
    pub mailbox: Option<&'a str>,
    /// written as the carrier (into a mailbox, after the right check of `import`)
    pub system: bool,
    pub ticket: &'a str,
    pub filename: &'a str,
    pub folder: Option<&'a str>,
    pub flags: &'a [String],
    pub received_at: Option<DateTime<Utc>>,
    pub message_id: Option<&'a str>,
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// What only the module writes at a new uncut mail: the wait for the drone and the first round.
fn wait_attrs() -> Map<String, Value> {
    let mut a = Map::new();
    a.insert("waitsFor".into(), json!(WAITS_CUT));
    a.insert("cutRound".into(), json!(1));
    a
}

/// The operations that store an uncut mail (local name `m`). Written as the carrier (into a
/// mailbox) they hold everything; written as the caller (into a room) they store the mail only:
/// the wait and the work room are the module's (`checkMail` refuses `waitsFor` from a caller, and
/// only the carrier places mails in `mail-work/cut`), see [`wait_ops`].
pub fn uncut_ops(host: &dyn Host, u: &Uncut<'_>) -> Result<Vec<Value>, String> {
    let date = u.received_at.unwrap_or_else(|| host.now());
    let mut a = Map::new();
    a.insert("title".into(), json!(u.filename));
    a.insert(
        "documentDate".into(),
        json!(date.format("%Y-%m-%d").to_string()),
    );
    if u.system {
        a.extend(wait_attrs());
    }
    if let Some(f) = u.folder {
        a.insert("folder".into(), json!(f));
    }
    if !u.flags.is_empty() {
        a.insert("flags".into(), json!(u.flags));
    }
    if let Some(t) = u.received_at {
        a.insert("receivedAt".into(), json!(stamp(t)));
    }
    if let Some(m) = u.message_id {
        a.insert("messageId".into(), json!(m));
    }
    let mut ops = vec![
        json!({ "op": "create", "ref": "m", "room": u.create_room, "types": { MAIL: a } }),
        json!({ "op": "content", "id": "m", "mediaType": "message/rfc822", "filename": u.filename, "upload": u.ticket }),
    ];
    if let Some(mb) = u.mailbox {
        ops.push(json!({ "op": "link", "reference": LINK_MAILBOX, "from": "m", "to": mb }));
    }
    if let Some(r) = u.also {
        ops.push(json!({ "op": "place", "id": "m", "room": r }));
    }
    if u.system {
        ops.push(json!({ "op": "place", "id": "m", "room": room_id(host, WORK_CUT)? }));
    }
    Ok(ops)
}

/// After a mail stored as the caller: the carrier lets it wait for the drone, in `mail-work/cut`.
fn wait_ops(host: &dyn Host, mail: &str) -> Result<Value, String> {
    let cut_room = room_id(host, WORK_CUT)?;
    Ok(json!([
        { "op": "update", "id": mail, "types": { MAIL: wait_attrs() } },
        { "op": "place", "id": mail, "room": cut_room },
    ]))
}

/// Stage 1 of the duplicate check: another mail with the same original. In the same room the
/// import is refused (`mail.duplicate`; the error aborts the operation, so nothing stays stored);
/// elsewhere the answer names the original found first. Where a mail lies is read as the carrier;
/// as the caller only among the mails it reads, so no id of another mail leaks.
pub fn same_original(
    host: &dyn Host,
    id: &str,
    sha256: &str,
    room: &str,
    system: bool,
) -> Result<Option<String>, String> {
    if !sha256.chars().all(|c| c.is_ascii_hexdigit()) || sha256.is_empty() {
        return Ok(None);
    }
    let q =
        json!({ "where": format!("_content.sha256 = '{sha256}'"), "limit": crate::import::PAGE });
    let found = if system {
        host.query_as_system(MAIL, &q)?
    } else {
        host.query(MAIL, &q)?
    };
    let (page, _) = items(&found);
    let others: Vec<String> = page
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str))
        .filter(|i| *i != id)
        .map(String::from)
        .collect();
    for o in &others {
        let placed = host.get_as_system(o).ok();
        if placed.as_ref().is_some_and(|v| lies_in(v, room)) {
            return Err(error(
                "mail.duplicate",
                "this mail is already stored in this mailbox",
                json!({ "existing": o, "hint": "nothing to do: the mail is there already" }),
            ));
        }
    }
    Ok(others.into_iter().next())
}

/// `import` of an uncut mail: stores it, checks stage 1 of the duplicates on the stored original
/// and answers `{mail, cut: "pending", duplicateOf, attachments: [], embedded: [], frozen: false,
/// waiting: "cut", warnings}`.
pub fn import_uncut(host: &dyn Host, u: &Uncut<'_>) -> Result<Value, String> {
    let ops = Value::Array(uncut_ops(host, u)?);
    let created = if u.system {
        host.order_as_system(&ops)?
    } else {
        host.order(&ops)?
    };
    let mail = created
        .get("m")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.order_result",
                "the kernel did not report a created object",
                json!({ "ref": "m", "hint": "report this to the operator of the instance" }),
            )
        })?;
    if !u.system {
        // the carrier writes the wait: in a room where it may not (outside the module's rooms) the
        // mail could never be settled either, so the import aborts as a small one does
        if !host.may_as_system(&mail, "write")? || !host.may_as_system(&mail, "freeze")? {
            return Err(crate::freeze::cannot_freeze(&mail));
        }
        host.order_as_system(&wait_ops(host, &mail)?)?;
    }
    // the kernel shows the attached content in the same operation; a host that does not (a test)
    // skips the check
    let view = host.get_as_system(&mail).unwrap_or(Value::Null);
    let sha = view
        .get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let duplicate = same_original(host, &mail, &sha, u.room, u.system)?;
    if let Some(o) = &duplicate {
        host.order_as_system(
            &json!([{ "op": "link", "reference": LINK_DUPLICATE, "from": mail, "to": o }]),
        )?;
    }
    Ok(json!({
        "mail": mail,
        "cut": "pending",
        "attachments": [],
        "embedded": [],
        "duplicateOf": duplicate,
        "frozen": false,
        "waiting": WAITS_CUT,
        "warnings": [],
    }))
}

/// Whether a mail view is uncut (waits for the cutting drone).
pub fn is_uncut(view: &Value) -> bool {
    crate::freeze::mail_attr(view, "waitsFor") == Some(WAITS_CUT)
}

/// `reply` and `forward` need the header data and texts of a mail: refused for an uncut one
/// (`mail.not_cut`). `send` and `deposit` take only drafts, which are never uncut.
pub fn refuse_uncut(id: &str, view: &Value) -> Result<(), String> {
    if is_uncut(view) {
        return Err(error(
            "mail.not_cut",
            "the mail is not cut yet: its header data and texts are still missing",
            json!({ "id": id, "hint": "try again when the cutting drone has cut it (filter waitingForCut)" }),
        ));
    }
    Ok(())
}
