//! `compose` with `original`: a finished message, built elsewhere, stored as a mail of the
//! mailbox without building it again ("has an original, do not build"). It is stored as `import`
//! stores a message (header data, texts, attachments as documents of their own, nested mails) and
//! marked as a mail rendered elsewhere (`prerendered`), so that `send`, an order attached directly
//! and the sending drone take the stored message unchanged, as for the mails of `sendRendered`.
//!
//! The module never alters a finished original, with one exception: an original without a `Date`
//! header gets one at the time of the call, put in front of its header; `contentHash` and the key
//! are read from the bytes as stored. The envelope is given as `to`, `cc` and `bcc`: `To` and `Cc`
//! of the original must name the same addresses, and a `Bcc` header must not be in it at all.

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::import::part;
use crate::import::{MAX_ORIGINAL, Placement, import_ops, parts_follow};
use crate::rendered::{check_campaign, existing, item_key, literal_ok, slot};
use crate::send::{
    FOLDER_SENT, MAX_RECIPIENTS, addresses, bad, envelope, mailbox, no_sender, sender_of,
    str_param, too_large,
};
use crate::{Host, MAIL, MAILBOX, error, parse};

/// Parameters of `compose` that build a message; with `original` they have no place.
const BUILD_PARAMS: [&str; 7] = [
    "replyTo",
    "fromName",
    "subject",
    "markdown",
    "inReplyTo",
    "references",
    "attachments",
];

/// The names of the header fields of a message (lower case), up to the first empty line.
fn header_names(raw: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            break;
        }
        // a folded line continues the field before it
        if line[0] == b' ' || line[0] == b'\t' {
            continue;
        }
        if let Some(i) = line.iter().position(|b| *b == b':') {
            out.push(
                String::from_utf8_lossy(&line[..i])
                    .trim()
                    .to_ascii_lowercase(),
            );
        }
    }
    out
}

/// The original with a `Date` header of `now` in front, in the line ending of its first line.
fn with_date(raw: &[u8], now: DateTime<Utc>) -> Vec<u8> {
    let first = raw.split(|b| *b == b'\n').next().unwrap_or_default();
    let eol: &[u8] = if first.ends_with(b"\r") {
        b"\r\n"
    } else {
        b"\n"
    };
    let mut out = format!("Date: {}", now.to_rfc2822()).into_bytes();
    out.extend_from_slice(eol);
    out.extend_from_slice(raw);
    out
}

/// An address as compared with a header: the domain without case, the local part as written.
fn norm(a: &str) -> String {
    match a.rsplit_once('@') {
        Some((l, d)) => format!("{l}@{}", d.to_ascii_lowercase()),
        None => a.to_string(),
    }
}

/// The addresses of a list as a set, for comparing.
fn set(list: &[String]) -> Vec<String> {
    let mut s: Vec<String> = list.iter().map(|a| norm(a.trim())).collect();
    s.sort();
    s.dedup();
    s
}

/// `mail.header_mismatch`: a header of the original does not match what the call gives.
fn mismatch(header: &str, expected: &[String], got: &[String]) -> String {
    error(
        "mail.header_mismatch",
        "a header of the original does not match the parameters",
        json!({ "header": header, "expected": expected, "got": got, "hint": "build the original with the recipients you give (Bcc only as a parameter, never in the original) and the sender address of the mailbox" }),
    )
}

/// The handle and SHA-256 of `original`.
fn original_param(params: &Value) -> Result<(String, String), String> {
    let o = params
        .get("original")
        .filter(|o| o.is_object())
        .ok_or_else(|| {
            bad(
                "original",
                "original must be {ticket, sha256}",
                "upload the finished message and give {\"ticket\": \"…\", \"sha256\": \"<hex>\"}",
            )
        })?;
    let handle = o
        .get("upload")
        .or_else(|| o.get("ticket"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            bad(
                "original",
                "original needs the ticket of the uploaded message",
                "upload the finished message and give its ticket",
            )
        })?;
    let sha = o
        .get("sha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| {
            bad(
                "original",
                "original.sha256 must be 64 hexadecimal digits",
                "give the SHA-256 of the uploaded message",
            )
        })?;
    Ok((handle.to_string(), sha.to_ascii_lowercase()))
}

/// `compose {mailbox, original: {ticket, sha256}, to?, cc?, bcc?, campaign?, key?}`: stores a
/// finished message as a mail of the mailbox, unchanged (only a missing `Date` is added), in the
/// room of the mailbox, as the carrier, after checking that the caller may create mails there
/// (`mail.not_sender`). The mail is ready to be sent like a mail of `sendRendered`
/// (`prerendered`, `sendStatus` `draft`, folder `Sent`, `recipients` the envelope `to`+`cc`+`bcc`);
/// nothing is placed for sending: the caller attaches `mail:SendOrder` or calls `send`. With
/// `campaign` (the id of a mailing) the same holds as for `sendRendered`: the mailing is released
/// to the caller for this mailbox, `key` is required, the mail points to the campaign (created with
/// its first mail), a cancelled campaign takes nothing, and a key stored before comes back with
/// `existing`. Returns `{mail, messageId, contentHash, attachments, embedded, dateAdded,
/// sendStatus: "draft", state: "draft"}`.
pub fn compose_original(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if let Some(p) = BUILD_PARAMS
        .iter()
        .find(|p| params.get(**p).is_some_and(|v| !v.is_null()))
    {
        return Err(bad(
            p,
            "a finished original is stored as it is; it takes no parameters to build a message",
            "leave out what the original holds already, or build the message without original",
        ));
    }
    let mb = str_param(params, "mailbox").ok_or_else(|| {
        bad(
            "mailbox",
            "mailbox is required",
            "give the id of the mailbox to send from",
        )
    })?;
    let (mb_attrs, room) = mailbox(host, &mb)?;
    // asked at the room of the mailbox, where the mail is created (as `sendRendered` asks)
    if !host.may(&room, "create@mail:Mail")? {
        return Err(error(
            "mail.not_sender",
            "you may not store mails in this mailbox",
            json!({ "mailbox": mb, "hint": "ask for the right to create mails in the room of the mailbox (profile importer or drafter)" }),
        ));
    }
    crate::channel::refuse_retired(host, &mb)?;
    let from = sender_of(&mb_attrs).ok_or_else(|| no_sender(&mb))?;
    let campaign = match params.get("campaign") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if literal_ok(c.trim()) => Some(c.trim().to_string()),
        Some(_) => {
            return Err(bad(
                "campaign",
                "campaign must be the id of a mailing",
                "leave it out for a mail of no mailing",
            ));
        }
    };
    let key = item_key(params, campaign.as_deref())?;
    let mut state = None;
    if let Some(c) = &campaign {
        check_campaign(host, c, &mb)?;
        state = crate::campaign::find_campaign(host, c, &mb)?;
        if state.as_ref().is_some_and(|k| k.cancelled) {
            return Err(crate::campaign::cancelled_error(c, &mb));
        }
    }
    let (to, cc, bcc) = (
        addresses(params, "to")?,
        addresses(params, "cc")?,
        addresses(params, "bcc")?,
    );
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(error(
            "mail.no_recipient",
            "a message needs at least one recipient",
            json!({ "param": "to", "hint": "give to, cc or bcc" }),
        ));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(error(
            "mail.bad_params",
            "too many recipients",
            json!({ "param": "to", "limit": MAX_RECIPIENTS, "hint": "send one message per recipient" }),
        ));
    }
    let (handle, sha) = original_param(params)?;
    // a key of the campaign stored before: that mail comes back, nothing is read or written
    let slot_id = key.as_deref().map(|k| slot(campaign.as_deref(), k));
    if let Some(sl) = &slot_id
        && let Some((id, mid, status)) = existing(host, &mb, &room, sl)?
    {
        return Ok(json!({ "mail": id, "messageId": mid, "existing": true, "sendStatus": status }));
    }
    let raw = host.upload(&handle).map_err(too_large)?;
    let too_big = |size: usize| {
        error(
            "mail.too_large",
            "the original is larger than module code can read",
            json!({ "limit": MAX_ORIGINAL, "size": size, "hint": "send large files as links" }),
        )
    };
    if raw.len() > MAX_ORIGINAL {
        return Err(too_big(raw.len()));
    }
    let found = crate::hash::sha256_hex(&raw);
    if found != sha {
        return Err(error(
            "mail.bad_params",
            "the uploaded original is not the one declared",
            json!({ "param": "original", "declared": sha, "found": found, "hint": "give the SHA-256 of the uploaded message" }),
        ));
    }
    let names = header_names(&raw);
    let now = host.now();
    let date_added = !names.iter().any(|n| n == "date");
    let raw = if date_added {
        with_date(&raw, now)
    } else {
        raw
    };
    if raw.len() > MAX_ORIGINAL {
        return Err(too_big(raw.len()));
    }
    let parsed = parse::parse(&raw, Some(now))?;
    let h = &parsed.mail.header;
    if h.message_id.is_none() {
        return Err(bad(
            "original",
            "the original has no Message-ID",
            "set a Message-ID in the original (a new one each time it is prepared anew)",
        ));
    }
    if names.iter().any(|n| n == "bcc") {
        return Err(mismatch("Bcc", &[], &h.bcc));
    }
    if !h.from.as_deref().is_some_and(|f| norm(f) == norm(&from)) {
        return Err(mismatch(
            "From",
            std::slice::from_ref(&from),
            &h.from.iter().cloned().collect::<Vec<_>>(),
        ));
    }
    for (name, given, header) in [("To", &to, &h.to), ("Cc", &cc, &h.cc)] {
        if set(given) != set(header) {
            return Err(mismatch(name, given, header));
        }
    }
    let message_id = h.message_id.clone();

    // stored as an import stores it, as the carrier; the caller's upload is the content when the
    // original is unchanged
    let placement = Placement {
        room: &room,
        mailbox: Some(&mb),
        folder: Some(FOLDER_SENT),
        flags: &[],
        filename: "mail.eml",
        original_upload: (!date_added).then_some(handle.as_str()),
        duplicate_of: None,
        system: true,
    };
    let out = import_ops(host, &parsed, &placement)?;
    let mut extra = Map::new();
    // a mail made here starts as a draft; an order says that it waits for the drone
    extra.insert("sendStatus".into(), json!("draft"));
    extra.insert("prerendered".into(), json!(true));
    extra.insert("recipients".into(), json!(envelope(&to, &cc, &bcc)));
    if !bcc.is_empty() {
        extra.insert("bcc".into(), json!(bcc));
    }
    // the campaign operations find the mails of a mailbox by it
    extra.insert("queueMailbox".into(), json!(mb));
    if let Some(c) = &campaign {
        extra.insert("campaign".into(), json!(c));
    }
    if let Some(k) = &key {
        extra.insert("campaignKey".into(), json!(k));
    }
    if let Some(sl) = &slot_id {
        extra.insert("campaignSlot".into(), json!(sl));
    }
    let mut ops = match parts_follow(out.ops, &room, None) {
        Value::Array(a) => a,
        _ => vec![],
    };
    for op in ops.iter_mut() {
        if op["op"] == "create"
            && op["ref"] == "m"
            && let Some(a) = op["types"][MAIL].as_object_mut()
        {
            // `sentAt` is set when the drone reports the mail sent
            a.remove("sentAt");
            a.extend(extra.clone());
        }
    }
    let mut expect = Map::new();
    let mut creates = false;
    if let Some(c) = &campaign {
        // calls into one mailbox are serialised as in `sendRendered`: the mailbox's version is
        // expected and `queueSeq` counted up, so a second call with the same key finds the first
        let mv = host.get_as_system(&mb)?;
        let version = mv.get("_version").and_then(Value::as_i64).ok_or_else(|| {
            error(
                "mail.kernel_too_old",
                "the kernel did not report the version of the mailbox",
                json!({ "mailbox": mb, "hint": "run the module on a kernel that reports _version" }),
            )
        })?;
        let seq = part(&mv, MAILBOX)
            .and_then(|a| a.get("queueSeq"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        expect.insert(mb.clone(), json!(version));
        let target = match &state {
            Some(k) => {
                if let Some(v) = k.version {
                    expect.insert(k.id.clone(), json!(v));
                }
                k.id.clone()
            }
            None => {
                creates = true;
                ops.insert(
                    0,
                    crate::campaign::create_op("campaign", &room, c, &mb, false, false),
                );
                "campaign".to_string()
            }
        };
        ops.push(crate::campaign::link_op("m", &target));
        ops.push(
            json!({ "op": "update", "id": mb, "types": { MAILBOX: { "queueSeq": seq + 1 } } }),
        );
    }
    let order = if expect.is_empty() {
        Value::Array(ops)
    } else {
        json!({ "ops": ops, "expectVersions": expect })
    };
    let created = crate::campaign::order_creating(
        host,
        &order,
        creates,
        campaign.as_deref().unwrap_or_default(),
        &mb,
    )?;
    if created
        .get("conflicts")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty())
    {
        return Err(error(
            "mail.duplicate",
            "the key was stored by another call at the same moment",
            json!({ "conflicts": created["conflicts"], "hint": "call again: the key stored meanwhile then comes back as existing" }),
        ));
    }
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
    Ok(json!({
        "mail": id("m")?,
        "messageId": message_id,
        "contentHash": parsed.mail.key,
        "attachments": out.top.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()?,
        "embedded": out.embedded.iter().map(|r| id(r)).collect::<Result<Vec<_>, _>>()?,
        "dateAdded": date_added,
        "sendStatus": "draft",
        "state": "draft",
    }))
}
