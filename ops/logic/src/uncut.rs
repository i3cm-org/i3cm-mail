//! Uncut mails: an original larger than module code reads (or one the module's own reading gives
//! up on) is stored as it came, with its header data empty and the part `mail:CutRecord` attached,
//! until the cutting drone reports what it read (`cutMail`); no work room, no queue. The
//! duplicate check of this first stage compares the stored original
//! (`_content.sha256`); the key follows when the mail is cut.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::import::items;
use crate::import::part;
use crate::work::lies_in;
use crate::{CUT_RECORD, Host, LINK_DUPLICATE, LINK_MAILBOX, MAIL, error};

/// The `waiting` an answer names for a mail waiting for the cutting drone.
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
    pub folder_use: Option<&'a str>,
    /// the direction the importer gave, `(direction, directionBy)`; else the heuristic's from the
    /// folder alone (the header is not read yet: the cut looks again)
    pub direction: Option<(&'a str, &'a str)>,
    pub mine: &'a crate::direction::Mine,
    pub flags: &'a [String],
    pub received_at: Option<DateTime<Utc>>,
    pub message_id: Option<&'a str>,
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// The part a new uncut mail carries: the work for the drone, first round, and whether the
/// importer gave `receivedAt` (`cutReceivedGiven`; without it the mail holds the time of its
/// import until the cut takes the date the drone reads).
fn record(received_given: bool) -> Value {
    json!({ "cutRound": 1, "cutReceivedGiven": received_given })
}

/// The operations that store an uncut mail (local name `m`). Written as the carrier (into a
/// mailbox) they attach `mail:CutRecord` with the mail; written as the caller (into a room) they
/// store the mail only, and the carrier attaches the record after (only the module writes it,
/// `checkModuleOnly`), see [`record_ops`].
pub fn uncut_ops(host: &dyn Host, u: &Uncut<'_>) -> Result<Vec<Value>, String> {
    let date = u.received_at.unwrap_or_else(|| host.now());
    let mut a = Map::new();
    a.insert("title".into(), json!(u.filename));
    a.insert(
        "documentDate".into(),
        json!(date.format("%Y-%m-%d").to_string()),
    );
    if let Some(f) = u.folder {
        a.insert("folder".into(), json!(f));
    }
    if let Some(f) = u.folder_use {
        a.insert("folderUse".into(), json!(f));
    }
    if !u.flags.is_empty() {
        a.insert("flags".into(), json!(u.flags));
    }
    a.extend(match u.direction {
        Some((d, by)) => crate::direction::attrs(d, by),
        None => crate::direction::attrs(
            crate::direction::guess(
                &crate::direction::Seen {
                    folder: u.folder,
                    folder_use: u.folder_use,
                    ..Default::default()
                },
                u.mine,
            ),
            crate::direction::BY_HEURISTIC,
        ),
    });
    // `receivedAt` is required: the time of the import stands in until the cut
    a.insert("receivedAt".into(), json!(stamp(date)));
    if let Some(m) = u.message_id {
        a.insert("messageId".into(), json!(m));
    }
    let mut types = Map::new();
    types.insert(MAIL.into(), Value::Object(a));
    if u.system {
        types.insert(CUT_RECORD.into(), record(u.received_at.is_some()));
    }
    let mut ops = vec![
        json!({ "op": "create", "ref": "m", "room": u.create_room, "types": types }),
        json!({ "op": "content", "id": "m", "mediaType": "message/rfc822", "filename": u.filename, "upload": u.ticket }),
    ];
    if let Some(mb) = u.mailbox {
        ops.push(json!({ "op": "link", "reference": LINK_MAILBOX, "from": "m", "to": mb }));
    }
    if let Some(r) = u.also {
        ops.push(json!({ "op": "place", "id": "m", "room": r }));
    }
    Ok(ops)
}

/// After a mail stored as the caller: the carrier attaches the work for the drone.
fn record_ops(mail: &str, received_given: bool) -> Value {
    json!([{ "op": "attach", "id": mail, "type": CUT_RECORD, "values": record(received_given) }])
}

/// Stage 1 of the duplicate check: another mail with the same original. In the same room the
/// import is refused (`mail.duplicate`; the error aborts the operation, so nothing stays stored);
/// elsewhere the first original the caller reads is returned, to be linked (`duplicateOf`) and
/// named in the answer; an original the caller does not read is neither linked nor named, so no
/// id of another mail leaks. Where a mail lies is read as the carrier; the mails are searched as
/// the carrier with `system` (a fetching drone reads no mails), else as the caller.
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
    // the caller's own read decides what may be linked and named (a read that fails for any
    // reason counts as not readable)
    Ok(others.into_iter().find(|o| host.get(o).is_ok()))
}

/// `import` of an uncut mail: stores it with `mail:Imported` (as `import` settles a mail), checks
/// stage 1 of the duplicates on the stored original and answers `{mail, cut: "pending", duplicateOf, attachments: [], embedded: [], frozen: false,
/// waiting: "cut", warnings, archivePdf?}` (`archivePdf` the id of the archive PDF the importer
/// brought, as for a mail the module cuts).
pub fn import_uncut(host: &dyn Host, u: &Uncut<'_>, params: &Value) -> Result<Value, String> {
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
        // the carrier attaches the record: in a room where it may not (outside the module's
        // rooms) the mail could never be settled either, so the import aborts as a small one does
        if !host.may_as_system(&mail, &format!("create@{CUT_RECORD}"))? {
            return Err(crate::freeze::cannot_freeze(&mail));
        }
        host.order_as_system(&record_ops(&mail, u.received_at.is_some()))?;
    }
    // the kernel shows the attached content in the same operation; without its sha256 the
    // duplicate check of this stage cannot run, and the import is refused (the error aborts the
    // operation, so nothing stays stored) rather than stored unchecked
    let view = host.get_as_system(&mail)?;
    let sha = view
        .get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| {
            error(
                "mail.kernel_too_old",
                "the kernel did not report the sha256 of the stored original",
                json!({ "mail": mail, "hint": "run the module on a kernel that reports content.sha256" }),
            )
        })?;
    let duplicate = same_original(host, &mail, &sha, u.room, u.system)?;
    if let Some(o) = &duplicate {
        host.order_as_system(
            &json!([{ "op": "link", "reference": LINK_DUPLICATE, "from": mail, "to": o }]),
        )?;
    }
    // where it came from; its archive order follows when it is cut
    let settled = crate::import::settle(
        host,
        params,
        &crate::import::Settle {
            mail: &mail,
            room: u.create_room,
            mailbox: u.mailbox,
            folder: u.folder,
            filename: u.filename,
            tnef: &[],
            recheck: false,
            uncut: true,
        },
    )?;
    let mut out = json!({
        "mail": mail,
        "cut": "pending",
        "attachments": [],
        "embedded": [],
        "duplicateOf": duplicate,
        "frozen": false,
        "waiting": WAITS_CUT,
        "warnings": [],
    });
    // an archive PDF the importer brought is stored at once, as for a mail cut by the module
    if let Some(p) = settled.archive_pdf {
        out["archivePdf"] = json!(p);
    }
    Ok(out)
}

/// Whether a mail view is uncut (waits for the cutting drone).
pub fn is_uncut(view: &Value) -> bool {
    part(view, CUT_RECORD).is_some()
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
