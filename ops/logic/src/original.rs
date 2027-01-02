//! `compose` with `original`: a finished message, built elsewhere, stored as a mail of the
//! mailbox without building it again ("has an original, do not build"). It is stored as `import`
//! stores a message (header data, texts, attachments as documents of their own, nested mails) and
//! marked stored finished (`prerendered`: the module never builds it), so that `send`, an order
//! attached directly and the sending drone take the stored message unchanged, as for the mails of
//! `sendRendered` (`guard::has_original`).
//!
//! The module never alters a finished original, with one exception: an original without a `Date`
//! header gets one at the time of the call, put in front of its header; `contentHash` and the key
//! are read from the bytes as stored. The envelope is given as `to`, `cc` and `bcc`: `To` and `Cc`
//! of the original must name the same addresses, and a `Bcc` header must not be in it at all.
//! Addresses are compared without case (local part and domain); `From` names exactly one address,
//! the mailbox's sender, and a `Sender` header, if there is one, names the same. A header that
//! names sender, recipients, date or id must occur once.
//!
//! The mail gets no folder: it is not sent yet. The paths that record it sent set `Sent`.

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::import::part;
use crate::import::{MAX_ORIGINAL, Placement, import_ops, parts_follow};
use crate::rendered::{check_mailing, existing, item_key, literal_ok, slot};
use crate::send::{
    MAX_RECIPIENTS, addresses, bad, envelope, mailbox, no_sender, sender_of, str_param, too_large,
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

/// An address as compared with a header: local part and domain without case.
fn norm(a: &str) -> String {
    a.trim().to_lowercase()
}

/// Headers that must occur at most once, as named in errors.
const SINGLE: [(&str, &str); 7] = [
    ("from", "From"),
    ("sender", "Sender"),
    ("to", "To"),
    ("cc", "Cc"),
    ("bcc", "Bcc"),
    ("date", "Date"),
    ("message-id", "Message-ID"),
];

/// The addresses of a list as a set, for comparing.
fn set(list: &[String]) -> Vec<String> {
    let mut s: Vec<String> = list.iter().map(|a| norm(a)).collect();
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
        .get("ticket")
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

/// A flag of the call (`archive`, `sentCopy`): a boolean or left out.
fn flag(params: &Value, key: &str) -> Result<Option<bool>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(
            key,
            &format!("{key} must be true or false"),
            "leave it out for the default",
        )),
    }
}

/// A value as a string literal of the filter language: backslash and quote escaped.
fn quoted(v: &str) -> String {
    format!("'{}'", v.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Pages of mails with one Message-ID read at most, before the check gives up.
const ID_PAGES: usize = 10;

/// The mail of the mailbox's room with this Message-ID, stored before (read as the carrier). The
/// hits are paged, so that mails with the same id in other rooms cannot hide one in this room; an
/// item that names no rooms is read.
fn stored_with_id(host: &dyn Host, room: &str, message_id: &str) -> Result<Option<String>, String> {
    let w = format!("messageId = {}", quoted(message_id));
    let mut after: Option<String> = None;
    for _ in 0..ID_PAGES {
        let mut q = json!({ "where": w, "limit": 100 });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let (items, next) = crate::import::items(&host.query_as_system(MAIL, &q)?);
        for i in &items {
            let Some(id) = i.get("id").and_then(Value::as_str) else {
                continue;
            };
            let in_room = if crate::work::rooms_of(i).is_empty() {
                host.get_as_system(id)
                    .is_ok_and(|v| crate::work::lies_in(&v, room))
            } else {
                crate::work::lies_in(i, room)
            };
            if in_room {
                return Ok(Some(id.to_string()));
            }
        }
        match next {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    Ok(None)
}

/// `mail.not_sender` of `compose` with `original`: the caller may not create a mail in the room
/// of the mailbox (asked only after `create@mail:Mail` there was refused). A mail is a document
/// with the mail's part, its files attachments: the types the caller may not create there, each
/// asked alone, are named in `missing` (always `mail:Mail`, and the others it lacks too), so that
/// the right to ask for is plain.
fn not_storing(host: &dyn Host, mb: &str, room: &str) -> Result<String, String> {
    let mut missing = vec![MAIL];
    for t in [crate::DOCUMENT, crate::ATTACHMENT] {
        if !host.may(room, &format!("create@{t}"))? {
            missing.push(t);
        }
    }
    let hint = format!(
        "ask for the right to create {} in the room of the mailbox (profile importer or drafter grants it)",
        missing.join(", ")
    );
    Ok(error(
        "mail.not_sender",
        "you may not store mails in this mailbox",
        json!({ "mailbox": mb, "missing": missing, "hint": hint }),
    ))
}

/// `compose {mailbox, original: {ticket, sha256}, to?, cc?, bcc?, campaign?, key?, archive?,
/// sentCopy?}`: stores a
/// finished message as a mail of the mailbox, unchanged (only a missing `Date` is added), in the
/// room of the mailbox, as the carrier, after checking that the caller may create mails there
/// (`mail.not_sender`). The mail is ready to be sent like a mail of `sendRendered`
/// (`prerendered`: stored finished, `sendStatus` `draft`, no folder, `recipients` the envelope `to`+`cc`+`bcc`,
/// `archive` and `sentCopy` as given: with `campaign` both default to false, without it `archive`
/// to true and `sentCopy` to the mailbox's `appendSent`);
/// nothing is placed for sending: the caller attaches `mail:SendOrder` or calls `send`. With
/// `campaign` (the id of a mailing) the mailing names the caller as its dispatcher and points to
/// this mailbox (its approval is not asked: the mailing module stores its mails while it prepares
/// the mailing and checks the approval when it places them for sending), `key` is required, the mail points to the campaign (created with
/// its first mail), a cancelled campaign takes nothing, and a key stored before comes back with
/// `existing`. Without a key a mail of the room with the same Message-ID is `mail.duplicate`.
/// Returns `{mail, messageId, contentHash, attachments, embedded, dateAdded,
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
        return Err(not_storing(host, &mb, &room)?);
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
    if campaign.is_none() && params.get("key").is_some_and(|k| !k.is_null()) {
        return Err(bad(
            "key",
            "key belongs to a campaign",
            "give key only with campaign, or leave it out",
        ));
    }
    let key = item_key(params, campaign.as_deref())?;
    let in_campaign = campaign.is_some();
    let archive = flag(params, "archive")?.unwrap_or(!in_campaign);
    let sent_copy = flag(params, "sentCopy")?.unwrap_or(
        !in_campaign && mb_attrs.get("appendSent").and_then(Value::as_bool) == Some(true),
    );
    let mut state = None;
    if let Some(c) = &campaign {
        // the approval is the mailing module's to check when it places the mails for sending
        check_mailing(host, c, &mb, false)?;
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
        && let Some((id, mid, status, hash)) = existing(host, &mb, &room, sl)?
    {
        return Ok(
            json!({ "mail": id, "messageId": mid, "contentHash": hash, "existing": true, "sendStatus": status }),
        );
    }
    let raw = host.upload(&handle).map_err(too_large)?;
    let too_big = |size: usize| {
        error(
            "mail.too_large",
            "the original is larger than module code can read",
            json!({ "limit": MAX_ORIGINAL, "size": size, "hint": "send large files as links; a Date header (about 40 bytes) is added to an original without one" }),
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
    for (n, shown) in SINGLE {
        let count = names.iter().filter(|x| *x == n).count();
        if count > 1 {
            return Err(error(
                "mail.header_mismatch",
                "a header of the original occurs more than once",
                json!({ "header": shown, "count": count, "hint": "the header occurs more than once: give it once" }),
            ));
        }
    }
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
    if !date_added && h.sent_at.is_none() {
        return Err(bad(
            "original",
            "the Date header of the original cannot be read",
            "give a valid Date (RFC 5322) or none: mail then adds one",
        ));
    }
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
    // exactly one author, the mailbox's sender; a `Sender` header, if any, names the same
    let (authors, senders) = parse::originators(&raw);
    if authors.len() != 1 || norm(&authors[0]) != norm(&from) {
        return Err(mismatch("From", std::slice::from_ref(&from), &authors));
    }
    if !senders.is_empty() && (senders.len() != 1 || norm(&senders[0]) != norm(&from)) {
        return Err(mismatch("Sender", std::slice::from_ref(&from), &senders));
    }
    for (name, given, header) in [("To", &to, &h.to), ("Cc", &cc, &h.cc)] {
        if set(given) != set(header) {
            return Err(mismatch(name, given, header));
        }
    }
    let message_id = h.message_id.clone();
    // without a key the Message-ID tells a mail stored before (as `import` refuses a duplicate)
    if key.is_none()
        && let Some(m) = &message_id
        && let Some(existing) = stored_with_id(host, &room, m)?
    {
        return Err(error(
            "mail.duplicate",
            "a mail with this Message-ID is stored in this mailbox already",
            json!({ "existing": existing, "messageId": m, "hint": "nothing to do: the mail is there already; a new message needs a new Message-ID" }),
        ));
    }

    // stored as an import stores it, as the carrier; the caller's upload is the content when the
    // original is unchanged
    let placement = Placement {
        room: &room,
        mailbox: Some(&mb),
        folder: None,
        folder_use: None,
        // written here
        direction: Some((crate::direction::OUT, crate::direction::BY_MODULE)),
        mine: &crate::direction::mine_at(host, Some(&mb)),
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
    // stored finished: the module never builds it
    extra.insert("prerendered".into(), json!(true));
    extra.insert("archive".into(), json!(archive));
    extra.insert("sentCopy".into(), json!(sent_copy));
    // written here
    extra.extend(crate::direction::written_here());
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
