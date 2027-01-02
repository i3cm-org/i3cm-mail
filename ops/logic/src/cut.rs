//! The cutting drone's operations on an uncut mail (one carrying `mail:CutRecord`): `cutJob`
//! hands out the job, `cutMail` takes its report in groups, `failCut` a failure, and `retryCut`
//! opens a failed mail again. Every write is the module's own, as carrier `system`, after checking
//! that the mail carries the record and the caller may write it (profile `cutter`, which holds
//! that right only to lock the mail); each report expects the mail unchanged since it was read.
//! The state of the cut lies in the record; the last report detaches it.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::import::{Duplicates, duplicates_unreplaced, mail_attributes, part};
use crate::parse::{Header, Mail};
use crate::uncut::{WAITS_CUT, is_uncut};
use crate::work::{home_room, rooms_of, work_ids};
use crate::{
    ATTACHMENT, CUT_RECORD, Host, LINK_ATTACHMENT, LINK_CARRIER, LINK_DUPLICATE, MAIL, TEXT_HTML,
    TEXT_MD, TEXT_TXT, clean, error, hash,
};

/// Most failed tries before a mail is given up (`cutStatus: "failed"`).
pub const MAX_TRIES: u64 = 3;
/// Most restarts (`failCut restart`) without a finished cut; further ones count as tries.
pub const MAX_RESTARTS: u64 = 3;
/// Most parts and nested mails in one report.
pub const MAX_PARTS: usize = 100;
pub const MAX_NESTED: usize = 20;
/// Largest text given inline, and largest sum of texts given as tickets in one report.
pub const MAX_INLINE_TEXT: usize = 64 * 1024;
pub const MAX_TICKET_TEXTS: usize = 32 * 1024 * 1024;

fn str_param(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

/// An attribute of the mail, or of its `mail:CutRecord` for the names starting with `cut`.
fn attr<'a>(view: &'a Value, k: &str) -> Option<&'a Value> {
    let t = if k.starts_with("cut") {
        CUT_RECORD
    } else {
        MAIL
    };
    part(view, t).and_then(|a| a.get(k))
}

/// The stored `receivedAt` of the mail.
fn stored_received(view: &Value) -> Option<DateTime<Utc>> {
    attr(view, "receivedAt")
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
}

/// The `receivedAt` the importer gave, which the cut keeps: the stored one unless the record says
/// it was not given (`cutReceivedGiven: false`, the time of the import). A record without the
/// field (stored by earlier versions, which wrote `receivedAt` only when given) counts as given.
fn given_received(view: &Value) -> Option<DateTime<Utc>> {
    if attr(view, "cutReceivedGiven").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    stored_received(view)
}

fn attr_u64(view: &Value, k: &str) -> u64 {
    attr(view, k).and_then(Value::as_u64).unwrap_or(0)
}

fn sha_of(view: &Value) -> Option<String> {
    view.get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// What was stored of a cut so far, kept as JSON text in `cutTotals`.
#[derive(Default, Clone)]
struct Totals {
    parts: u64,
    nested: u64,
    groups: u64,
    seen_parts: u64,
    seen_nested: u64,
    /// MIME path of each nested mail → its id
    paths: BTreeMap<String, String>,
}

impl Totals {
    fn read(view: &Value) -> Option<Totals> {
        let v: Value = serde_json::from_str(attr(view, "cutTotals")?.as_str()?).ok()?;
        let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
        Some(Totals {
            parts: n("parts"),
            nested: n("nested"),
            groups: n("groups"),
            seen_parts: n("seenParts"),
            seen_nested: n("seenNested"),
            paths: v
                .get("paths")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    fn text(&self) -> String {
        json!({ "parts": self.parts, "nested": self.nested, "groups": self.groups,
            "seenParts": self.seen_parts, "seenNested": self.seen_nested, "paths": self.paths })
        .to_string()
    }

    /// The mail a part or nested mail at `path` belongs to: the nested mail with the longest path
    /// that `path` lies below, else the top mail.
    fn carrier_of(&self, path: &str, top: &str) -> String {
        self.paths
            .iter()
            .filter(|(p, _)| path.starts_with(&format!("{p}.")))
            .max_by_key(|(p, _)| p.len())
            .map(|(_, id)| id.clone())
            .unwrap_or_else(|| top.to_string())
    }
}

fn not_waiting(id: &str) -> String {
    error(
        "mail.not_waiting",
        "the mail does not wait for the cutting drone",
        json!({ "id": id, "hint": "nothing to report: it is cut already, or it was never handed out" }),
    )
}

/// The uncut mail, read as the carrier, after checking that it waits for the caller: it carries
/// `mail:CutRecord` (`mail.not_waiting`), not given up (`mail.cut_failed`), and the caller may
/// write the record (`mail.not_cutter`; the cutting drone, which locks the mail by it).
fn waiting_mail(host: &dyn Host, id: &str) -> Result<Value, String> {
    let view = host.get_as_system(id).map_err(|_| not_waiting(id))?;
    if !is_uncut(&view) {
        return Err(not_waiting(id));
    }
    if attr(&view, "cutStatus").and_then(Value::as_str) == Some("failed") {
        return Err(error(
            "mail.cut_failed",
            "cutting this mail has failed for good",
            json!({ "id": id, "hint": "an administrator of the mailbox may open it again with retryCut" }),
        ));
    }
    if host.may(id, &format!("write@{CUT_RECORD}"))? {
        Ok(view)
    } else {
        Err(crate::protect::or_refused(
            host,
            id,
            &format!("write@{CUT_RECORD}"),
            error(
                "mail.not_cutter",
                "the mail does not wait for a report from you",
                json!({ "id": id, "hint": "report only mails taken from the filter readyToCut, as the cutting drone" }),
            ),
        ))
    }
}

fn id_param(params: &Value) -> Result<String, String> {
    str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the uncut mail) is required",
            "give the id of a mail from readyToCut",
        )
    })
}

/// `cutJob {id}` → `{worker: "mail-cut", task: {id, groups, lastKey?, receivedAt?, round},
/// inputs: [{name: "eml", object, sha256}]}`. It reads only.
pub fn cut_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params)?;
    let view = waiting_mail(host, &id)?;
    let sha = sha_of(&view).ok_or_else(|| {
        error(
            "mail.no_content",
            "the mail has no original",
            json!({ "final": true, "id": id, "hint": "report it with failCut failed" }),
        )
    })?;
    let mut task = json!({ "id": id, "groups": attr_u64(&view, "cutGroups"),
        "round": attr_u64(&view, "cutRound").max(1) });
    if let Some(k) = attr(&view, "cutKey").and_then(Value::as_str) {
        task["lastKey"] = json!(k);
    }
    if given_received(&view).is_some()
        && let Some(r) = attr(&view, "receivedAt").and_then(Value::as_str)
    {
        task["receivedAt"] = json!(r);
    }
    Ok(
        json!({ "worker": "mail-cut", "task": task, "inputs": [ { "name": "eml", "object": id, "sha256": sha } ] }),
    )
}

/// The room an object of the cut is created in and taken out of again (so it lies only where its
/// mail lies), as `import` does: `mail-private` for a mail there (a mailbox of a connection, whose
/// room lies outside the module's rooms), else the room of the mail's mailbox, else its first room
/// apart from the work rooms.
pub(crate) fn create_room(host: &dyn Host, id: &str, view: &Value) -> Result<String, String> {
    crate::freeze::room_of_mail(host, view)
        .or_else(|| {
            let work = work_ids(host);
            rooms_of(view).into_iter().find(|r| !work.contains(r))
        })
        .ok_or_else(|| {
            error(
                "mail.not_a_mail",
                "the mail has no room",
                json!({ "id": id, "hint": "report this to the operator of the instance" }),
            )
        })
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(clean::line)
                .filter(|s| !s.is_empty())
                .take(clean::MAX_ADDRESSES)
                .collect()
        })
        .unwrap_or_default()
}

fn opt(v: &Value, k: &str) -> Option<String> {
    clean::opt_line(v.get(k).and_then(Value::as_str))
}

fn time(v: &Value, k: &str) -> Result<Option<DateTime<Utc>>, String> {
    match v.get(k).and_then(Value::as_str) {
        None => Ok(None),
        Some(s) => DateTime::parse_from_rfc3339(s)
            .map(|t| Some(t.with_timezone(&Utc)))
            .map_err(|_| {
                bad(
                    &format!("headers.{k}"),
                    "a time in headers is not RFC 3339",
                    "give times as RFC 3339 in UTC",
                )
            }),
    }
}

fn brackets(s: String) -> String {
    clean::line(s.trim().trim_start_matches('<').trim_end_matches('>'))
}

/// The header data as reported, cleaned as the module's own reading cleans them.
fn header(h: &Value) -> Result<Header, String> {
    Ok(Header {
        subject: opt(h, "subject"),
        from: opt(h, "from"),
        from_name: opt(h, "fromName"),
        to: strings(h.get("to")),
        cc: strings(h.get("cc")),
        bcc: strings(h.get("bcc")),
        reply_to: strings(h.get("replyTo")),
        sent_at: time(h, "sentAt")?,
        date_as_written: opt(h, "dateAsWritten"),
        message_id: opt(h, "messageId").map(brackets).filter(|s| !s.is_empty()),
        in_reply_to: opt(h, "inReplyTo").map(brackets).filter(|s| !s.is_empty()),
        references: strings(h.get("references"))
            .into_iter()
            .map(brackets)
            .filter(|s| !s.is_empty())
            .collect(),
        content_type: opt(h, "contentType").map(|s| s.to_ascii_lowercase()),
        delivered_to: strings(h.get("deliveredTo")),
    })
}

/// Texts as reported: inline up to 64 KiB, else `{ticket}` (read here, counted against the limit
/// of one report).
fn texts(
    host: &dyn Host,
    t: Option<&Value>,
    budget: &mut usize,
) -> Result<(Option<String>, Option<String>), String> {
    let Some(t) = t else {
        return Ok((None, None));
    };
    let mut one = |k: &str| -> Result<Option<String>, String> {
        match t.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => {
                if s.len() > MAX_INLINE_TEXT {
                    return Err(bad(
                        &format!("texts.{k}"),
                        "a text given inline is larger than 64 KiB",
                        "give larger texts as {ticket}",
                    ));
                }
                Ok(Some(clean::text(s)).filter(|s| !s.trim().is_empty()))
            }
            Some(o) => {
                let ticket = o.get("ticket").and_then(Value::as_str).ok_or_else(|| {
                    bad(
                        &format!("texts.{k}"),
                        "a text is neither inline nor a ticket",
                        "give a text as a string or as {ticket}",
                    )
                })?;
                let bytes = host.upload(ticket)?;
                if bytes.len() > *budget {
                    return Err(error(
                        "mail.cut_too_large",
                        "the texts of one report are larger than 32 MiB",
                        json!({ "param": format!("texts.{k}"), "hint": "a fault of the drone: it keeps the texts of a report within 32 MiB" }),
                    ));
                }
                *budget -= bytes.len();
                Ok(Some(clean::text(&String::from_utf8_lossy(&bytes)))
                    .filter(|s| !s.trim().is_empty()))
            }
        }
    };
    Ok((one("txt")?, one("html")?))
}

fn day(t: DateTime<Utc>) -> String {
    crate::parse::day(t)
}

/// The attributes of a mail from its reported header data (no key; the top mail gets it at the
/// end), as the module's own reading writes them.
/// The attributes of a mail that come from its header only (as `import` writes them).
const HEADER_ATTRS: [&str; 14] = [
    "sender",
    "subject",
    "from",
    "to",
    "cc",
    "bcc",
    "replyTo",
    "recipients",
    "sentAt",
    "dateAsWritten",
    "messageId",
    "inReplyTo",
    "references",
    "contentType",
];

fn mail_attrs(h: Header, received_at: DateTime<Utc>, keep_received: bool) -> Map<String, Value> {
    let m = Mail {
        header: h,
        received_at,
        txt: None,
        html: None,
        md: None,
        attachments: vec![],
        embedded: vec![],
        key: None,
        raw: vec![],
    };
    let mut a = mail_attributes(&m, &Map::new());
    if keep_received {
        a.remove("receivedAt");
    }
    a
}

fn text_ops(ops: &mut Vec<Value>, r: &str, txt: &Option<String>, html: &Option<String>) {
    for (t, v) in [(TEXT_TXT, txt), (TEXT_HTML, html)] {
        if let Some(content) = v {
            ops.push(json!({ "op": "text", "id": r, "textType": t, "content": content }));
        }
    }
}

/// A part or nested mail as given: its ticket with the declared size and sha256.
struct Declared {
    r: String,
    sha256: String,
    size: u64,
}

fn sha_param(v: &Value, k: &str) -> Result<String, String> {
    v.get(k)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| {
            bad(
                k,
                "sha256 must be 64 hex digits",
                "give the sha256 of the decoded bytes",
            )
        })
}

/// `cutMail {id, sha256, idempotencyKey, group, more?, totals?, headers?, texts?, parts?, nested?,
/// warnings?}`: one group of the drone's report. See the interfaces of the module for the
/// contract.
pub fn cut_mail(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params)?;
    let view = waiting_mail(host, &id)?;
    let sha = str_param(params, "sha256")
        .map(|s| s.to_ascii_lowercase())
        .ok_or_else(|| {
            bad(
                "sha256",
                "sha256 (of the original the drone read) is required",
                "give the sha256 from cutJob",
            )
        })?;
    if sha_of(&view).as_deref() != Some(sha.as_str()) {
        return Err(error(
            "mail.content_changed",
            "the original changed since the job was handed out",
            json!({ "id": id, "hint": "take the job again with cutJob" }),
        ));
    }
    let key = str_param(params, "idempotencyKey").ok_or_else(|| {
        bad(
            "idempotencyKey",
            "idempotencyKey is required",
            "give cut:<id>:<sha256>:<round>:<group>:<rev>",
        )
    })?;
    let group = params.get("group").and_then(Value::as_u64).ok_or_else(|| {
        bad(
            "group",
            "group (from 1) is required",
            "number the groups of a report from 1",
        )
    })?;
    // the same report again: nothing more to do
    if attr(&view, "cutKey").and_then(Value::as_str) == Some(key.as_str()) {
        return Ok(json!({ "id": id, "group": group, "repeated": true, "done": false }));
    }
    let round = attr_u64(&view, "cutRound").max(1);
    let fields: Vec<&str> = key.split(':').collect();
    if fields.len() < 6 || fields[0] != "cut" || fields[1] != id || fields[2] != sha {
        return Err(bad(
            "idempotencyKey",
            "idempotencyKey does not name this mail and original",
            "give cut:<id>:<sha256>:<round>:<group>:<rev>",
        ));
    }
    if fields[3].parse::<u64>().ok() != Some(round) {
        return Err(error(
            "mail.cut_stale_round",
            "the report belongs to an earlier round of cutting",
            json!({ "id": id, "round": round, "hint": "take the job again with cutJob and start with group 1" }),
        ));
    }
    let groups = attr_u64(&view, "cutGroups");
    if group != groups + 1 || fields[4].parse::<u64>().ok() != Some(group) {
        return Err(error(
            "mail.cut_out_of_order",
            "the group does not follow the last one stored",
            json!({ "id": id, "expected": groups + 1, "hint": "go on with the group cutJob names next" }),
        ));
    }
    let more = params.get("more").and_then(Value::as_bool).unwrap_or(false);
    let parts = params
        .get("parts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let nested = params
        .get("nested")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if parts.len() > MAX_PARTS || nested.len() > MAX_NESTED {
        return Err(error(
            "mail.too_many_parts",
            "a report holds at most 100 parts and 20 nested mails",
            json!({ "id": id, "hint": "split them over more groups" }),
        ));
    }
    let mut totals = match (group, Totals::read(&view)) {
        (1, _) => {
            let t = params.get("totals").ok_or_else(|| {
                bad(
                    "totals",
                    "group 1 needs totals {parts, nested, groups}",
                    "give the totals in group 1",
                )
            })?;
            let n = |k: &str| t.get(k).and_then(Value::as_u64);
            match (n("parts"), n("nested"), n("groups")) {
                (Some(p), Some(n), Some(g)) if g >= 1 => Totals {
                    parts: p,
                    nested: n,
                    groups: g,
                    ..Totals::default()
                },
                _ => {
                    return Err(bad(
                        "totals",
                        "totals needs parts, nested and groups (at least 1)",
                        "give whole numbers",
                    ));
                }
            }
        }
        (_, Some(t)) => {
            for k in ["totals", "headers", "texts"] {
                if params.get(k).is_some_and(|v| !v.is_null()) {
                    return Err(bad(
                        k,
                        "totals, headers and texts belong to group 1",
                        "leave them out of later groups",
                    ));
                }
            }
            t
        }
        (_, None) => {
            return Err(error(
                "mail.cut_out_of_order",
                "group 1 is missing",
                json!({ "id": id, "expected": 1, "hint": "start with group 1" }),
            ));
        }
    };
    let room = create_room(host, &id, &view)?;
    // duplicates are looked for in the room of the mailbox, as `import` does
    let home = home_room(host, &view).unwrap_or_else(|| room.clone());
    let received_at = given_received(&view);
    // the receivedAt a nested mail falls back to: the mail's, as group 1 sets it, else as stored
    let mut outer_received = stored_received(&view);
    let mut budget = MAX_TICKET_TEXTS;
    let mut ops: Vec<Value> = vec![];
    let mut mail_update = Map::new();
    // what this report warns of beyond what `finish` finds (it reads the stored mail)
    let mut warnings: Vec<Value> = vec![];
    // what the heuristic of the direction knows of the mail's mailbox
    let mine = crate::direction::mine_at(
        host,
        crate::freeze::refs(&view, "mailbox")
            .first()
            .map(String::as_str),
    );
    if group == 1 {
        let h = params.get("headers").ok_or_else(|| {
            bad(
                "headers",
                "group 1 needs headers",
                "give the header data in group 1",
            )
        })?;
        let reported_received = time(h, "receivedAt")?;
        let read = received_at.or(reported_received).or(time(h, "sentAt")?);
        // a message without Received and Date keeps the time of its import, with the warning the
        // module's own reading gives
        if read.is_none() {
            warnings.push(no_date_warning());
        }
        let at = read
            .or_else(|| stored_received(&view))
            .unwrap_or_else(|| host.now());
        outer_received = Some(at);
        mail_update = mail_attrs(header(h)?, at, received_at.is_some());
        // what the header does not give is cleared: a value of an earlier round, or the
        // `messageId` the importer gave as a search aid, would else enter the key, which must be
        // the one the module's own reading gives
        for k in HEADER_ATTRS {
            mail_update.entry(k).or_insert(Value::Null);
        }
        // a direction guessed at the import (from the folder alone: the header was not read
        // then) is guessed again with the header; one the importer gave or the module knows stays
        let hdr = header(h)?;
        let by = attr(&view, "directionBy").and_then(Value::as_str);
        if !matches!(
            by,
            Some(crate::direction::BY_IMPORTER | crate::direction::BY_MODULE)
        ) {
            let s = |k: &str| attr(&view, k).and_then(Value::as_str);
            let d = crate::direction::guess(
                &crate::direction::Seen {
                    folder: s("folder"),
                    folder_use: s("folderUse"),
                    from: hdr.from.as_deref(),
                    to: &hdr.to,
                    cc: &hdr.cc,
                    delivered_to: &hdr.delivered_to,
                },
                &mine,
            );
            mail_update.extend(crate::direction::attrs(d, crate::direction::BY_HEURISTIC));
        }
        let (txt, html) = texts(host, params.get("texts"), &mut budget)?;
        text_ops(&mut ops, &id, &txt, &html);
        // a text an earlier round wrote that this one does not give is ended: it would enter the
        // Markdown and the key, which must be the ones this reading gives
        for (t, v) in [(TEXT_TXT, &txt), (TEXT_HTML, &html)] {
            if v.is_none() && host.text_as_system(&id, t).is_ok_and(|s| !s.is_empty()) {
                ops.push(json!({ "op": "text", "id": id, "textType": t, "content": null }));
            }
        }
    }
    // every MIME path stands once: in this report, and among the nested mails stored before
    let mut report_paths: std::collections::BTreeSet<String> = Default::default();
    // nested mails first (parts may lie below them)
    let mut new_nested: Vec<(String, String)> = vec![];
    let mut declared: Vec<Declared> = vec![];
    for (i, n) in nested.iter().enumerate() {
        let path = n
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let ticket = n.get("ticket").and_then(Value::as_str).ok_or_else(|| {
            bad(
                "nested.ticket",
                "every nested mail needs its ticket",
                "give the ticket of its raw bytes",
            )
        })?;
        let filename = n
            .get("filename")
            .and_then(Value::as_str)
            .and_then(clean::filename)
            .ok_or_else(|| {
                bad(
                    "nested.filename",
                    "every nested mail needs its file name",
                    "give the name the reading gives it",
                )
            })?;
        if path.is_empty() || totals.paths.contains_key(&path) || !report_paths.insert(path.clone())
        {
            return Err(bad(
                "nested.path",
                "a nested mail needs a new MIME path",
                "give each nested mail its own path",
            ));
        }
        let h = n.get("headers").cloned().unwrap_or(Value::Null);
        let at = time(&h, "sentAt")?
            .or(outer_received)
            .unwrap_or_else(|| host.now());
        let r = format!("n{i}");
        let carrier = totals.carrier_of(&path, &id);
        let carrier_ref = new_nested
            .iter()
            .filter(|(p, _)| path.starts_with(&format!("{p}.")))
            .max_by_key(|(p, _)| p.len())
            .map(|(_, r)| r.clone())
            .unwrap_or(carrier);
        let hdr = header(&h)?;
        // a nested mail: the heuristic's direction from its own header, without a folder
        let d = crate::direction::guess(
            &crate::direction::Seen {
                from: hdr.from.as_deref(),
                to: &hdr.to,
                cc: &hdr.cc,
                delivered_to: &hdr.delivered_to,
                ..Default::default()
            },
            &mine,
        );
        let mut nested_attrs = mail_attrs(hdr, at, false);
        nested_attrs.extend(crate::direction::attrs(d, crate::direction::BY_HEURISTIC));
        ops.push(
            json!({ "op": "create", "ref": r, "room": room, "types": { MAIL: nested_attrs } }),
        );
        ops.push(json!({ "op": "content", "id": r, "mediaType": "message/rfc822", "filename": filename, "upload": ticket }));
        let (txt, html) = texts(host, n.get("texts"), &mut budget)?;
        text_ops(&mut ops, &r, &txt, &html);
        if let Some(md) = txt.clone() {
            ops.push(json!({ "op": "text", "id": r, "textType": TEXT_MD, "content": md }));
        }
        ops.push(json!({ "op": "link", "reference": LINK_CARRIER, "from": r, "to": carrier_ref }));
        ops.push(json!({ "op": "remove", "id": r, "room": room }));
        declared.push(Declared {
            r: r.clone(),
            sha256: sha_param(n, "sha256")?,
            size: n.get("size").and_then(Value::as_u64).unwrap_or(0),
        });
        new_nested.push((path, r));
    }
    let date = attr(&view, "documentDate")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| day(host.now()));
    let mut tnef: Vec<String> = vec![];
    for (i, p) in parts.iter().enumerate() {
        let path = p
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let ticket = p.get("ticket").and_then(Value::as_str).ok_or_else(|| {
            bad(
                "parts.ticket",
                "every part needs its ticket",
                "give the ticket of its decoded bytes",
            )
        })?;
        let filename = p
            .get("filename")
            .and_then(Value::as_str)
            .and_then(clean::filename)
            .unwrap_or_else(|| format!("attachment-{}", totals.seen_parts + i as u64 + 1));
        let media = p
            .get("mediaType")
            .and_then(Value::as_str)
            .map(|m| clean::line(&m.to_ascii_lowercase()))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "application/octet-stream".to_string());
        if !path.is_empty()
            && (totals.paths.contains_key(&path) || !report_paths.insert(path.clone()))
        {
            return Err(bad(
                "parts.path",
                "a MIME path stands twice",
                "give each part its own path, different from those of nested mails",
            ));
        }
        let sha = sha_param(p, "sha256")?;
        let r = format!("p{i}");
        let carrier = new_nested
            .iter()
            .filter(|(np, _)| path.starts_with(&format!("{np}.")))
            .max_by_key(|(np, _)| np.len())
            .map(|(_, r)| r.clone())
            .unwrap_or_else(|| totals.carrier_of(&path, &id));
        let mut a = Map::new();
        a.insert("title".into(), json!(filename));
        a.insert("documentDate".into(), json!(date));
        a.insert("contentHash".into(), json!(format!("sha256:{sha}")));
        a.insert(
            "inline".into(),
            json!(p.get("inline").and_then(Value::as_bool).unwrap_or(false)),
        );
        if let Some(c) = p.get("contentId").and_then(Value::as_str) {
            a.insert("contentId".into(), json!(clean::content_id(c)));
        }
        ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { ATTACHMENT: a } }));
        ops.push(json!({ "op": "link", "reference": LINK_ATTACHMENT, "from": r, "to": carrier }));
        ops.push(json!({ "op": "content", "id": r, "mediaType": media, "filename": filename, "upload": ticket }));
        ops.push(json!({ "op": "remove", "id": r, "room": room }));
        if crate::tnef::tnef_by_media(&media, Some(&filename)) {
            tnef.push(r.clone());
        }
        declared.push(Declared {
            r,
            sha256: sha,
            size: p.get("size").and_then(Value::as_u64).unwrap_or(0),
        });
    }
    totals.seen_parts += parts.len() as u64;
    totals.seen_nested += nested.len() as u64;
    let last = !more;
    if last
        && (totals.seen_parts != totals.parts
            || totals.seen_nested != totals.nested
            || group != totals.groups)
    {
        return Err(error(
            "mail.cut_incomplete",
            "the report does not match the totals of group 1",
            json!({ "id": id, "parts": [totals.seen_parts, totals.parts], "nested": [totals.seen_nested, totals.nested],
                "groups": [group, totals.groups], "hint": "report the missing groups, or fail the cut with restart" }),
        ));
    }
    // the structure of this group, expecting the mail unchanged since it was read
    let mut types = Map::new();
    if !mail_update.is_empty() {
        types.insert(MAIL.into(), Value::Object(mail_update));
    }
    types.insert(
        CUT_RECORD.into(),
        json!({ "cutGroups": group, "cutKey": key }),
    );
    let mut all = vec![json!({ "op": "update", "id": id, "types": types })];
    all.extend(ops);
    let created = crate::archive::order_checked(host, &view, &id, all)?;
    // the stored contents must be the ones declared (else the whole operation is refused)
    for d in &declared {
        let Some(cid) = created.get(&d.r).and_then(Value::as_str) else {
            continue;
        };
        if let Ok(v) = host.get_as_system(cid) {
            let stored_sha = sha_of(&v);
            let stored_size = v
                .get("content")
                .and_then(|c| c.get("size"))
                .and_then(Value::as_u64);
            if stored_sha.is_some_and(|s| s != d.sha256)
                || stored_size.is_some_and(|s| d.size > 0 && s != d.size)
            {
                return Err(error(
                    "mail.part_mismatch",
                    "a stored part differs from its declared size or sha256",
                    json!({ "id": id, "part": cid, "hint": "give size and sha256 of the bytes behind each ticket" }),
                ));
            }
        }
    }
    for (path, r) in &new_nested {
        if let Some(nid) = created.get(r).and_then(Value::as_str) {
            totals.paths.insert(path.clone(), nid.to_string());
        }
    }
    let tnef_ids: Vec<String> = tnef
        .iter()
        .filter_map(|r| created.get(r).and_then(Value::as_str).map(String::from))
        .collect();
    let mut known_tnef: Vec<String> = serde_json::from_str::<Value>(
        attr(&view, "cutTotals")
            .and_then(Value::as_str)
            .unwrap_or("{}"),
    )
    .ok()
    .and_then(|v| v.get("tnef").cloned())
    .and_then(|v| serde_json::from_value(v).ok())
    .unwrap_or_default();
    known_tnef.extend(tnef_ids);
    let mut totals_json: Value = serde_json::from_str(&totals.text()).unwrap_or(json!({}));
    totals_json["tnef"] = json!(known_tnef);
    if !last {
        host.order_as_system(&json!([{ "op": "update", "id": id, "types": { CUT_RECORD: { "cutTotals": totals_json.to_string() } } }]))?;
        return Ok(json!({ "id": id, "group": group, "done": false,
            "attachments": parts.len(), "nested": nested.len(), "frozen": false, "waiting": WAITS_CUT, "warnings": warnings }));
    }
    finish(
        host,
        &id,
        (&room, &home),
        group,
        &known_tnef,
        parts.len(),
        nested.len(),
        warnings,
    )
}

/// `mail.no_date`: the message has neither Received nor Date, the time of its import counts (as
/// `import` warns when it reads the message itself).
fn no_date_warning() -> Value {
    json!({ "error_id": "mail.no_date", "params": { "detail": "neither Received nor Date: the time of the import counts" } })
}

/// The end of a cut (`room`: where its objects are made, `home`: where duplicates are looked
/// for): `md` of the top mail, the key, stage 2 of the duplicates, then as the import
/// settles a mail (its TNEF orders, else its archive order; it freezes later, by the module's
/// schedule). `warnings` are those of the report so far.
#[allow(clippy::too_many_arguments)]
fn finish(
    host: &dyn Host,
    id: &str,
    (room, home): (&str, &str),
    group: u64,
    tnef: &[String],
    n_parts: usize,
    n_nested: usize,
    mut warnings: Vec<Value>,
) -> Result<Value, String> {
    let view = host.get_as_system(id)?;
    let a = part(&view, MAIL).cloned().unwrap_or_default();
    let doc = part(&view, crate::DOCUMENT).cloned().unwrap_or_default();
    let get = |k: &str| {
        a.get(k)
            .or_else(|| doc.get(k))
            .and_then(Value::as_str)
            .map(String::from)
    };
    // read as the carrier, as the rest of the mail: the key must not depend on what the caller reads
    let txt = host
        .text_as_system(id, TEXT_TXT)
        .ok()
        .filter(|s| !s.is_empty());
    let html = host
        .text_as_system(id, TEXT_HTML)
        .ok()
        .filter(|s| !s.is_empty());
    // the top mail's attachments and its nested mails of the first level, for `md` and the key
    let mut files: HashMap<String, String> = HashMap::new();
    let mut keys: Vec<(String, String, u64, String)> = vec![];
    for aid in crate::freeze::refs(&view, "attachments") {
        let Ok(av) = host.get_as_system(&aid) else {
            continue;
        };
        let at = part(&av, ATTACHMENT).cloned().unwrap_or_default();
        let ad = part(&av, crate::DOCUMENT).cloned().unwrap_or_default();
        let name = at
            .get("title")
            .or_else(|| ad.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(c) = at.get("contentId").and_then(Value::as_str) {
            let enc = clean::percent(&name);
            files
                .entry(c.to_string())
                .or_insert_with(|| format!("attachments/{enc}/{enc}"));
        }
        let c = av.get("content").cloned().unwrap_or(Value::Null);
        keys.push((
            name,
            c.get("mediaType")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            c.get("size").and_then(Value::as_u64).unwrap_or(0),
            c.get("sha256")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ));
    }
    for nid in crate::freeze::refs(&view, "embedded") {
        let Ok(nv) = host.get_as_system(&nid) else {
            continue;
        };
        let c = nv.get("content").cloned().unwrap_or(Value::Null);
        keys.push((
            c.get("filename")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            "message/rfc822".to_string(),
            c.get("size").and_then(Value::as_u64).unwrap_or(0),
            c.get("sha256")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ));
    }
    let md = match &html {
        Some(h) => match crate::html::to_markdown(h, &files) {
            Ok(c) => {
                for u in c.unresolved {
                    warnings.push(
                        json!({ "error_id": "mail.cid_unresolved", "params": { "detail": u } }),
                    );
                }
                Some(c.markdown)
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| txt.clone())
            }
            Err(skip) => {
                if txt.is_none() {
                    warnings.push(json!({ "error_id": "mail.html_not_rendered", "params": { "detail": format!("{skip:?}") } }));
                }
                txt.clone()
            }
        },
        None => txt.clone(),
    };
    let to: Vec<String> = a
        .get("to")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let sent_at = get("sentAt")
        .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
        .map(|t| t.with_timezone(&Utc));
    let (message_id, subject, from) = (get("messageId"), get("subject"), get("from"));
    let input = hash::KeyInput {
        message_id: message_id.as_deref(),
        subject: subject.as_deref(),
        from: from.as_deref(),
        to: &to,
        date: sent_at,
        text: txt.as_deref(),
        html: html.as_deref(),
        parts: keys
            .iter()
            .map(|(n, m, s, h)| hash::PartKey {
                name: n,
                media_type: m,
                size: *s,
                sha256_hex: h.clone(),
            })
            .collect(),
    };
    let key = format!("{}{}", hash::PREFIX, hash::mail_key(&input));
    let mut upd = Map::new();
    // the work is done: the record goes (before a freeze, in the same order)
    let mut ops: Vec<Value> = vec![json!({ "op": "detach", "id": id, "type": CUT_RECORD })];
    if let Some(m) = &md {
        ops.push(json!({ "op": "text", "id": id, "textType": TEXT_MD, "content": m }));
    }
    // stage 2 of the duplicate check, on the key; a replaced mail (the old one of a re-check that
    // found a difference, which this mail may replace) counts no more
    let (duplicate, same_room) = match duplicates_unreplaced(host, &key, home, true)? {
        Duplicates::SameRoom(o) => (Some(o), true),
        Duplicates::Elsewhere(o) => {
            upd.insert("contentHash".into(), json!(key));
            (o, false)
        }
        Duplicates::None => {
            upd.insert("contentHash".into(), json!(key));
            (None, false)
        }
    };
    // the duplicates were searched as the carrier: an original elsewhere that the caller (the
    // cutting drone) does not read is not linked (the mail keeps the key, which finds it again).
    // The twin in the same room is linked all the same: the mail cannot hold the key beside it
    // (unique in the room), so the link is its only record of the twin; it is written as the
    // carrier, and the kernel shows it only to those who read the twin. The answer names it
    // only when the caller reads it, so no id of another mail leaks
    let duplicate = duplicate.filter(|o| same_room || host.get(o).is_ok());
    // a mail linked at its import (the same original in another room, stage 1) keeps that link
    // and gets no second one: `duplicateOf` holds at most one original (`dms`: the end
    // `duplicates` takes many, `duplicateOf` one). A twin in the same room is then left without
    // a record at this mail; the link of stage 1 names the original
    let earlier = crate::freeze::refs(&view, "duplicateOf").into_iter().next();
    if let Some(o) = duplicate.as_ref().filter(|_| earlier.is_none()) {
        ops.push(json!({ "op": "link", "reference": LINK_DUPLICATE, "from": id, "to": o }));
    }
    // the answer names the link the mail has, but only an original the caller reads (the mail
    // was read as the carrier; a link of stage 1 names one the importer reads)
    let duplicate = earlier.or(duplicate).filter(|o| host.get(o).is_ok());
    let folder = get("folder");
    // the mail stays open: its TNEF attachments get their orders, else (no other inbox work left)
    // its archive order; the module's schedule freezes it when its work is done
    if !crate::inbox::is_imported(&view) {
        ops.push(crate::inbox::imported_op(
            host,
            id,
            "stock",
            None,
            folder.as_deref(),
        ));
    }
    for a in tnef.iter() {
        ops.push(crate::inbox::order_op(host, a, crate::inbox::TNEF_ORDER));
    }
    let recheck = part(&view, crate::inbox::RECHECK_ORDER).is_some();
    let archive = crate::inbox::inbox_done_ops(host, id, &view, !tnef.is_empty() || recheck);
    let waiting = if !tnef.is_empty() {
        Some("tnef")
    } else if recheck {
        Some("recheck")
    } else if !archive.is_empty() {
        Some("archive")
    } else {
        None
    };
    ops.extend(archive);
    let frozen = false;
    let _ = room;
    let mut all = vec![];
    if !upd.is_empty() {
        all.push(json!({ "op": "update", "id": id, "types": { MAIL: upd } }));
    }
    all.extend(ops);
    crate::archive::order_checked(host, &view, id, all)?;
    Ok(
        json!({ "id": id, "group": group, "done": true, "attachments": n_parts, "nested": n_nested,
        "duplicateOf": duplicate, "contentHash": key, "frozen": frozen, "waiting": waiting, "warnings": warnings }),
    )
}

/// The parts made by earlier groups (attachments and nested mails of the mail and of its nested
/// mails), deleted when a cut is given up or restarted (the state of the cut is cleared by the caller).
fn reset_ops(host: &dyn Host, id: &str, view: &Value) -> Vec<Value> {
    let mut ops = vec![];
    let mut stack = vec![(id.to_string(), view.clone())];
    let mut seen = 0;
    while let Some((mid, v)) = stack.pop() {
        for a in crate::freeze::refs(&v, "attachments") {
            ops.push(json!({ "op": "delete", "id": a }));
        }
        for n in crate::freeze::refs(&v, "embedded") {
            seen += 1;
            if seen > 1000 {
                break;
            }
            if let Ok(nv) = host.get_as_system(&n) {
                stack.push((n.clone(), nv));
            }
            ops.push(json!({ "op": "delete", "id": n }));
        }
        let _ = mid;
    }
    // nested mails after their own parts, the deepest first
    ops.reverse();
    ops
}

/// `failCut {id, status: "restart", errorId?, description?, error?}`: starts the cut again in a new
/// round (`cutRound`), deleting the parts stored so far; at most three restarts without a finished
/// cut (`mail.too_many_restarts` after that: report the failed attempt to the kernel). A failed
/// attempt (`failed`, `retry`) is no report to the module since 0.16: the drone reports it to the
/// kernel (`fail` on `mail:CutRecord`, `final` for one that cannot succeed), which counts and lists
/// the failure; `mail.report_to_kernel` (409) says so.
pub fn fail_cut(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params)?;
    match str_param(params, "status").as_deref() {
        Some("restart") => {}
        Some("failed" | "retry") => {
            return Err(error(
                "mail.report_to_kernel",
                "failed attempts are reported to the kernel",
                json!({ "id": id, "hint": "report the attempt with the kernel's fail on mail:CutRecord (final for one that cannot succeed); the kernel counts it" }),
            ));
        }
        _ => {
            return Err(bad(
                "status",
                "status must be restart",
                "report restart to cut again from group 1; report failed attempts to the kernel",
            ));
        }
    }
    let view = waiting_mail(host, &id)?;
    let restarts = attr_u64(&view, "cutRestarts");
    if restarts >= MAX_RESTARTS {
        return Err(error(
            "mail.too_many_restarts",
            "the cut was restarted too often",
            json!({ "id": id, "restarts": restarts, "hint": "report the failed attempt to the kernel (fail on mail:CutRecord)" }),
        ));
    }
    let message = match (
        crate::archive::short(params, "errorId"),
        crate::archive::short(params, "description"),
        crate::archive::short(params, "error"),
    ) {
        (Some(i), Some(d), _) => Some(format!("{i}: {d}")),
        (Some(i), None, e) => Some(e.map(|e| format!("{i}: {e}")).unwrap_or(i)),
        (None, Some(d), _) => Some(d),
        (None, None, e) => e,
    };
    let mut a = Map::new();
    if let Some(m) = &message {
        a.insert("cutError".into(), json!(clean::cut_bytes(m, 2000)));
    }
    a.insert(
        "cutRound".into(),
        json!(attr_u64(&view, "cutRound").max(1) + 1),
    );
    a.insert("cutRestarts".into(), json!(restarts + 1));
    a.insert("cutGroups".into(), Value::Null);
    a.insert("cutKey".into(), Value::Null);
    a.insert("cutTotals".into(), Value::Null);
    let reset = reset_ops(host, &id, &view);
    // the parts stored so far are deleted: a live reference of another module to one of them would
    // refuse the whole order at its end, with nothing the drone may read; asked first, it is
    // refused here, naming only the kinds of reference (the module's own are released by the
    // delete's hook)
    let parts: Vec<String> = reset
        .iter()
        .filter_map(|o| o["id"].as_str().map(String::from))
        .collect();
    let held = crate::release::blocked(host, &parts)?;
    // the kernel could not tell: its error, as it is
    if let Some((_, e)) = crate::release::split(&held).1 {
        return Err(e);
    }
    let mut kinds: Vec<Value> = vec![];
    let mut count = 0;
    let mut hidden = false;
    let mut settings = false;
    for b in &held {
        // a visible reference of another module holds the restart back, and so does what the
        // carrier may not read (`more_hidden`: a task of another module or a person's own
        // setting): weak references (the records `dms` keeps of a document) are never named, and
        // the module's own references are released by the delete's hook
        let foreign: Vec<&Value> = b["by"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|k| crate::release::holds(k))
            .collect();
        // held by something the kernel does not name to the carrier
        let unseen = b["hidden"] == true || b["by"].as_array().is_none_or(|k| k.is_empty());
        if foreign.is_empty() && !unseen {
            continue;
        }
        count += 1;
        hidden |= unseen;
        settings |= b["hiddenSettings"] == true;
        for k in foreign {
            if !kinds.contains(k) {
                kinds.push(k.clone());
            }
        }
    }
    if count > 0 {
        let mut p = json!({ "id": id, "blocked": kinds, "count": count,
            "hint": "release the reference (end or unlink it in its module), then report the restart again" });
        if hidden {
            p["hidden"] = json!(true);
        }
        if settings {
            p["hiddenSettings"] = json!(true);
        }
        if hidden && kinds.is_empty() {
            // nothing the carrier can read: also what a `dms` before 0.7.0-alpha.20 answers for
            // every rendered part (its records of a document were not weak yet)
            p["hint"] = json!(
                "release the reference (a task or a person's own setting the module cannot read), then report the restart again; when every restart of rendered parts answers this, dms is older than 0.7.0-alpha.20: upgrade it"
            );
        }
        return Err(error(
            "mail.cut_blocked",
            "a part stored so far is referenced by another module and cannot be deleted for the restart",
            p,
        ));
    }
    let mut all = vec![json!({ "op": "update", "id": id, "types": { CUT_RECORD: a } })];
    all.extend(reset);
    crate::archive::order_checked(host, &view, &id, all)?;
    Ok(json!({ "id": id, "status": "restart", "waiting": true }))
}

/// `retryCut {id}`: opens a mail whose cutting failed for good, for whoever may write its mailbox
/// (`mailboxAdmin`; or the mail, when it has no mailbox): `cutStatus` and the tries cleared, a new
/// round. The mail is read as the carrier (a mailbox administrator reads no mails), but nothing of
/// it is told before the rights check: a caller without the right, or an id the carrier does not
/// find, gets `mail.not_mailbox_admin`; only then `mail.not_failed`. A caller refused only because
/// a room is protected against writing gets the kernel's `room.protected` instead, when it reads
/// the mail and its mailbox (`protect::mailbox_protection`; for a mail without a mailbox, when it
/// reads the mail): whoever reads neither learns nothing of the mail.
pub fn retry_cut(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params)?;
    let refused = || {
        error(
            "mail.not_mailbox_admin",
            "you may not open this mail again",
            json!({ "id": id, "hint": "ask for the profile mailboxAdmin at the mailbox" }),
        )
    };
    let sys = host
        .get_as_system(&id)
        .or_else(|_| host.get(&id))
        .map_err(|_| refused())?;
    // the protection of mailbox `mb` that made `may` say no, to a caller who reads the mail too
    let protection = |mb: &str| {
        host.get(&id)
            .ok()
            .and_then(|_| crate::protect::mailbox_protection(host, mb, &id))
            .unwrap_or_else(refused)
    };
    match crate::freeze::one_ref(&sys, "mailbox") {
        Ok(Some(mb)) => {
            if !host.may(&mb, "write@mail:Mailbox")? {
                return Err(protection(&mb));
            }
        }
        Ok(None) => {
            if !host.may(&id, "write@mail:Mail")? {
                return Err(crate::protect::or_refused(
                    host,
                    &id,
                    "write@mail:Mail",
                    refused(),
                ));
            }
        }
        // a mail that points to two mailboxes (in the middle of an order): only for one who may
        // write each, and then refused
        Err(_) => {
            for mb in crate::freeze::refs(&sys, "mailbox") {
                if !host.may(&mb, "write@mail:Mailbox")? {
                    return Err(protection(&mb));
                }
            }
            return Err(crate::freeze::ambiguous(&id, "mailbox"));
        }
    }
    if !is_uncut(&sys) || attr(&sys, "cutStatus").and_then(Value::as_str) != Some("failed") {
        return Err(error(
            "mail.not_failed",
            "cutting this mail has not failed",
            json!({ "id": id, "hint": "only a mail in waitingForCut with cutStatus failed is opened again" }),
        ));
    }
    let round = attr_u64(&sys, "cutRound").max(1) + 1;
    crate::archive::order_checked(
        host,
        &sys,
        &id,
        vec![json!({ "op": "update", "id": id, "types": { CUT_RECORD: {
            "cutStatus": null, "cutTries": null, "cutRetryAfter": null, "cutError": null,
            "cutRestarts": null, "cutGroups": null, "cutKey": null, "cutTotals": null,
            "cutRound": round } } })],
    )?;
    Ok(json!({ "id": id, "round": round, "waiting": true }))
}
