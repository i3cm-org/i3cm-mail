//! Depositing a draft in the mailbox: `depositPreview` builds the message of a draft as it will lie
//! in the drafts folder (with `Bcc`) and freezes it together with its target as `mail:Deposit`;
//! `confirmDeposit` records which account confirmed exactly that; `deposit` queues it; a drone takes
//! it (`depositJob`, filter `readyToDeposit` and the lists of its way module), notes that it begins
//! (`beginDeposit`), appends it to the folder over IMAP and reports with `deposited`. The drone tells the module which drafts folder it found
//! (`draftsFolderFound`). The module never talks IMAP itself, and a deposited draft sends nothing.
//!
//! Every write goes through these operations as the carrier `system`, after the module checked the
//! caller: no profile but the module's carrier writes `mail:Deposit` outside the drone's report, so
//! a confirmation cannot be written by hand.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};

use crate::import::part;
use crate::send::{prepare, retry_wait};
use crate::{DEPOSIT, Host, LINK_DEPOSIT, MAIL, MAILBOX, clean, error};

/// Ways a mailbox is reached; a mailbox without `access` is reached with a password over IMAP.
pub const ACCESS: [&str; 5] = ["imap-password", "imap-oauth", "graph", "davmail", "client"];
/// The flags a deposited draft gets.
pub const FLAGS: [&str; 1] = ["\\Draft"];
/// The header that marks a deposited draft, so that the drone finds it again after a crash.
pub const DEPOSIT_HEADER: &str = "X-I3cm-Deposit-Id";
/// Reports after which a deposit that is still tried again counts as failed.
pub const MAX_DEPOSIT_ATTEMPTS: u64 = 8;
/// Longest wait a drone may ask for after a `retry` (one day).
const MAX_RETRY_AFTER: i64 = 86_400;
/// Days a confirmation stays valid for `deposit`.
pub const CONFIRMATION_DAYS: i64 = 7;
/// Minutes in which `retry` reports of the error class `pending` (the drone is not ready yet, for
/// example right after a sign-in) do not count as attempts, from the first such report.
pub const PENDING_MINUTES: i64 = 30;
/// The right the depositing drone locks a deposit by (profile `mail-imap-proposal:depositor`, in
/// the work room only; people hold no write on deposits).
pub const MAY_LOCK: &str = "write@mail:Deposit";
/// The switch of a mailbox that lets drafts be deposited with its IMAP password (`access`
/// `imap-password` or none). Off by default: a password goes to the server only when a mailbox
/// administrator chose so.
pub const WITH_PASSWORD: &str = "depositWithPassword";

/// Why drafts may not be deposited in a mailbox (its attributes, read as the carrier), as the
/// refusal `mail.no_deposit_way` names it (`reason`): `oauth` (`access` `imap-oauth`: no way
/// module deposits over it), `password` (`access` `imap-password` or none without
/// `depositWithPassword: true`); `None` when it may. `davmail`, a mailbox of a connection and the
/// accesses no way module reaches at all (`graph`, `client`, told by `way_for_access`) are not
/// judged here.
pub fn deposit_refusal(mb: &Map<String, Value>) -> Option<&'static str> {
    if attr_str(mb, "connection").is_some() {
        return None;
    }
    match attr_str(mb, "access").as_deref() {
        Some("imap-oauth") => Some("oauth"),
        None | Some("imap-password") => {
            (mb.get(WITH_PASSWORD).and_then(Value::as_bool) != Some(true)).then_some("password")
        }
        _ => None,
    }
}

/// The refusal `mail.no_deposit_way` for a mailbox `deposit_refusal` refuses (`reason`).
fn no_way(id: &str, mailbox: &str, access: Option<String>, reason: &str) -> String {
    let hint = if reason == "oauth" {
        "no way module deposits drafts over IMAP with OAuth; send the mail instead"
    } else {
        "drafts are deposited with the mailbox's IMAP password only when a mailbox administrator sets depositWithPassword: true at the mailbox; else send the mail"
    };
    error(
        "mail.no_deposit_way",
        "no way module deposits drafts in this mailbox",
        json!({ "id": id, "mailbox": mailbox, "access": access, "reason": reason, "hint": hint }),
    )
}

/// The order that ends the queued deposit `id` (`view`, read as the carrier) when its mailbox may
/// no longer be deposited in (`deposit_refusal`): the drone no longer sees it, so mail ends it.
/// Without a begun append (`begun`) it is `failed` (`depositError` `{class: "target", code:
/// "mail.no_deposit_way"}`); with one the draft may lie in the folder, so it is `unclear` (a
/// person decides), the note kept. The order expects the version read. `None` when the deposit is
/// not queued or its mailbox may be deposited in.
fn end_order(host: &dyn Host, id: &str, view: &Value) -> Result<Option<Value>, String> {
    let Some(a) = part(view, DEPOSIT) else {
        return Ok(None);
    };
    if attr_str(a, "depositStatus").as_deref() != Some("queued") {
        return Ok(None);
    }
    let Some(mb) = frozen_target(a)["mailbox"].as_str().map(String::from) else {
        return Ok(None);
    };
    let Ok((_, mb_attrs)) = mailbox_by_id(host, &mb) else {
        return Ok(None);
    };
    if deposit_refusal(&mb_attrs).is_none() {
        return Ok(None);
    }
    let mut u = Map::new();
    let begun = begun_of(a).is_some();
    u.insert(
        "depositStatus".into(),
        json!(if begun { "unclear" } else { "failed" }),
    );
    u.insert("retryAfter".into(), Value::Null);
    u.insert(
        "depositError".into(),
        json!(json!({ "class": "target", "code": "mail.no_deposit_way" }).to_string()),
    );
    let ops = json!([{ "op": "update", "id": id, "types": { DEPOSIT: u } }]);
    Ok(Some(
        json!({ "ops": ops, "expectVersions": { id: need_version(view)? } }),
    ))
}

/// What ending a queued deposit in the phase `depositRights` did.
#[derive(Debug, PartialEq)]
enum Ended {
    /// written: `failed`, or `unclear` while an append may have begun
    Done,
    /// the mailbox may be deposited in, or the deposit is no longer queued: nothing to do
    Passed,
    /// the kernel refused the write (a lock the drone holds, a changed version): left for a later
    /// run; the error
    Refused(String),
    /// the kernel has no room for another transaction now
    Busy,
}

/// `end_order` written as the carrier in a transaction of its own, so a refusal (the drone's
/// lock) aborts only that deposit (the phase `depositRights`, a run of its own).
fn end_if_denied(
    host: &dyn Host,
    id: &str,
    view: &Value,
    budget: &crate::work::Budget,
) -> Result<Ended, String> {
    let Some(order) = end_order(host, id, view)? else {
        return Ok(Ended::Passed);
    };
    Ok(match crate::tx::alone(host, &order, budget) {
        Ok(_) => Ended::Done,
        Err(e) if crate::tx::busy(&e) => Ended::Busy,
        Err(e) => Ended::Refused(e),
    })
}

/// Most deposits `endDeposits` ends in the order of one update; the rest the phase
/// `depositRights` of `prepareStock` ends.
const HOOK_MAX: usize = 20;

/// `endDeposits` (hook, phase `after` of `update` on `mail:Mailbox`): when the update writes
/// `access`, `depositWithPassword` or `connection` and the mailbox may no longer be deposited in
/// (`deposit_refusal`), its queued deposits are ended (`end_order`) in the order of the update, as
/// `fillWindow` writes: a dry run or an aborted update ends nothing. At most 20 deposits, within
/// about 2 s; the rest the phase `depositRights` of `prepareStock` ends. A deposit the drone holds
/// locked refuses the write and with it the update (`lock.held`): stop the drone first, or update
/// again later. Answers `{ended, left}`, which reaches no caller (`left` counts the deposits seen
/// and left, and one more when pages were left unread).
pub fn end_deposits(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let writes = params
        .get("op")
        .and_then(|o| o.get("types"))
        .and_then(|t| t.get(MAILBOX))
        .is_some_and(|m| {
            ["access", WITH_PASSWORD, "connection"]
                .iter()
                .any(|k| m.get(*k).is_some())
        });
    let Some(mb) = params.get("id").and_then(Value::as_str).filter(|_| writes) else {
        return Ok(json!({}));
    };
    let Ok((_, attrs)) = mailbox_by_id(host, mb) else {
        return Ok(json!({}));
    };
    if deposit_refusal(&attrs).is_none() {
        return Ok(json!({}));
    }
    let budget = crate::work::Budget::start_with(host, HOOK_BUDGET_MS);
    let (mut ended, mut left) = (0, 0);
    let mut after: Option<String> = None;
    loop {
        let mut q = json!({ "where": "@needsDeposit", "limit": 50 });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let (page, next) = crate::import::items(&host.query_as_system(DEPOSIT, &q)?);
        for item in &page {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Ok(view) = host.get_as_system(id) else {
                continue;
            };
            let of_mailbox = part(&view, DEPOSIT)
                .is_some_and(|a| frozen_target(a)["mailbox"].as_str() == Some(mb));
            if !of_mailbox {
                continue;
            }
            if ended >= HOOK_MAX || budget.spent(host) {
                left += 1;
                continue;
            }
            if let Some(order) = end_order(host, id, &view)? {
                host.order_as_system(&order)?;
                ended += 1;
            }
        }
        match next {
            Some(n)
                if after.as_deref() != Some(n.as_str())
                    && ended < HOOK_MAX
                    && !budget.spent(host) =>
            {
                after = Some(n)
            }
            Some(_) => {
                left += 1;
                break;
            }
            None => break,
        }
    }
    Ok(json!({ "ended": ended, "left": left }))
}

/// The time budget of `endDeposits`, in milliseconds: it runs in the order of the update.
const HOOK_BUDGET_MS: i64 = 2000;

/// One page of the phase `depositRights` of `prepareStock`: the queued deposits (`needsDeposit`)
/// after `after`, at most `limit`, within the call's budget; each whose mailbox may no longer be
/// deposited in (`deposit_refusal`; from 0.23.0 `imap-oauth`, and `imap-password` or none without
/// `depositWithPassword: true`) is ended (`end_if_denied`), for a caller who may write its
/// mailbox (others count in `skipped`, or in `protected` when a protection against writing keeps
/// a caller who reads the mailbox from writing it). Answers `{phase, done, skipped, passed,
/// failed, protected?, firstFailure?, next}`; a deposit the kernel refused (a lock) counts in `failed` and is tried
/// again by the next run.
pub(crate) fn rights_page(
    host: &dyn Host,
    after: &str,
    limit: usize,
    following: Option<&str>,
) -> Result<Value, String> {
    let budget = crate::work::Budget::start(host);
    let mut q = json!({ "where": "@needsDeposit", "limit": limit });
    if !after.is_empty() {
        q["after"] = json!(after);
    }
    let (page, next) = crate::import::items(&host.query_as_system(DEPOSIT, &q)?);
    let (mut done, mut skipped, mut passed, mut failed, mut protected) = (0, 0, 0, 0, 0);
    let mut known: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let mut first: Option<Value> = None;
    let mut last: Option<String> = None;
    let mut stopped = false;
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if budget.spent(host) {
            stopped = true;
            break;
        }
        let Ok(view) = host.get_as_system(id) else {
            passed += 1;
            last = Some(id.to_string());
            continue;
        };
        let mb = part(&view, DEPOSIT)
            .and_then(|a| frozen_target(a)["mailbox"].as_str().map(String::from));
        if let Some(mb) = &mb
            && !host.may(mb, "write@mail:Mailbox")?
        {
            // refused because of a protection against writing, to a caller who reads the
            // mailbox: counted as protected, ended by a run once the protection is lifted
            // asked once per mailbox within the call: a page may hold many deposits of one
            let protected_mb = match known.get(mb.as_str()) {
                Some(p) => *p,
                None => {
                    let p = crate::protect::mailbox_protection(host, mb, mb).is_some();
                    known.insert(mb.clone(), p);
                    p
                }
            };
            if protected_mb {
                protected += 1;
            } else {
                skipped += 1;
            }
            last = Some(id.to_string());
            continue;
        }
        match end_if_denied(host, id, &view, &budget)? {
            Ended::Done => done += 1,
            Ended::Passed => passed += 1,
            Ended::Refused(e) => {
                failed += 1;
                if first.is_none() {
                    first = Some(crate::mailbox::failure_entry(host, "deposit", id, &e));
                }
            }
            Ended::Busy => {
                stopped = true;
                break;
            }
        }
        last = Some(id.to_string());
    }
    let next = match (stopped, last, next) {
        (true, Some(id), _) | (false, _, Some(id)) => Some(format!("depositRights:{id}")),
        (true, None, _) => Some(format!("depositRights:{after}")),
        _ => following.map(|p| format!("{p}:")),
    };
    let mut out = json!({ "phase": "depositRights", "done": done, "skipped": skipped,
        "passed": passed, "failed": failed, "next": next });
    if protected > 0 {
        out["protected"] = json!(protected);
    }
    if let Some(f) = first {
        out["firstFailure"] = f;
    }
    Ok(out)
}

/// The type of a mailbox connection; mail reads it in the caller's identity and needs no module of it.
pub const CONNECTION: &str = "postzugang:Connection";

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

fn str_param(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty())
}

fn attr_str(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty())
}

/// A time attribute (the kernel may give `+00:00` for `Z`).
fn time_attr(attrs: &Map<String, Value>, key: &str) -> Option<DateTime<Utc>> {
    attr_str(attrs, key)
        .and_then(|t| DateTime::parse_from_rfc3339(&t).ok())
        .map(|t| t.with_timezone(&Utc))
}

fn refs(view: &Value, end: &str) -> Vec<String> {
    view.get("references")
        .and_then(|r| r.get(end))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn version(view: &Value) -> Option<i64> {
    view.get("_version").and_then(Value::as_i64)
}

/// An order of the carrier that fails if the object changed since it was read (two callers at the
/// same deposit: the second finds `version.changed`).
fn system_update(
    host: &dyn Host,
    id: &str,
    view: &Value,
    attrs: Map<String, Value>,
) -> Result<(), String> {
    let ops = json!([{ "op": "update", "id": id, "types": { DEPOSIT: attrs } }]);
    host.order_as_system(&json!({ "ops": ops, "expectVersions": { id: need_version(view)? } }))?;
    Ok(())
}

/// The version of an object as read; without it the guard against a second writer would be lost.
fn need_version(view: &Value) -> Result<i64, String> {
    version(view).ok_or_else(|| {
        error(
            "mail.kernel_too_old",
            "the kernel did not report the version of an object",
            json!({ "hint": "run the module on a kernel that reports _version" }),
        )
    })
}

/// A mail the caller may write, as a draft (`sendStatus` `draft`).
fn writable_draft(host: &dyn Host, id: &str) -> Result<Value, String> {
    let not_found = || {
        error(
            "mail.not_a_mail",
            "the mail cannot be written",
            json!({ "id": id, "hint": "give the id of a draft you may write" }),
        )
    };
    let view = host.get(id).map_err(|_| not_found())?;
    let attrs = part(&view, MAIL).ok_or_else(not_found)?;
    if !host.may(id, "write@mail:Mail")? {
        return Err(crate::protect::or_refused(
            host,
            id,
            "write@mail:Mail",
            not_found(),
        ));
    }
    let status = attr_str(attrs, "sendStatus");
    if status.as_deref() != Some("draft") {
        return Err(error(
            "mail.not_a_draft",
            "only a draft can be deposited",
            json!({ "id": id, "sendStatus": status, "hint": "make a new draft" }),
        ));
    }
    Ok(view)
}

/// The deposit of a mail, read as the carrier (after the caller was found to write the mail): the
/// caller's own view would hide a deposit it cannot read. `None` when it has none.
fn deposit_of(host: &dyn Host, mail: &str) -> Result<Option<(String, Value)>, String> {
    let view = host.get_as_system(mail)?;
    let Some(d) = refs(&view, "deposit").into_iter().next() else {
        return Ok(None);
    };
    let view = host.get_as_system(&d)?;
    Ok(Some((d, view)))
}

fn deposit_attrs(view: &Value) -> Map<String, Value> {
    part(view, DEPOSIT).cloned().unwrap_or_default()
}

/// What a deposit over a mailbox connection freezes of it: its `generation` and `address`.
#[derive(Clone, Debug, PartialEq)]
pub struct Conn {
    pub generation: i64,
    pub address: String,
}

/// The mailbox connection named by a mailbox, read in the caller's identity: it must be readable
/// (`mail.connection_unavailable`), `verbunden` (`mail.connection_not_ready`) and have the
/// mailbox's account as its address (`mail.connection_mismatch`).
pub fn connection(
    host: &dyn Host,
    id: &str,
    mailbox: &str,
    mb: &Map<String, Value>,
) -> Result<Conn, String> {
    let gone = || {
        error(
            "mail.connection_unavailable",
            "the mailbox connection cannot be read",
            json!({ "connection": id, "mailbox": mailbox, "hint": "ask for read access to the connection of the mailbox" }),
        )
    };
    let view = host.get(id).map_err(|_| gone())?;
    let a = part(&view, CONNECTION).ok_or_else(gone)?;
    let status = attr_str(a, "status");
    if status.as_deref() != Some("verbunden") {
        return Err(error(
            "mail.connection_not_ready",
            "the mailbox connection is not connected",
            json!({ "connection": id, "status": status, "hint": "sign in to the connection again, then ask for a new preview" }),
        ));
    }
    let address = attr_str(a, "address")
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let account = attr_str(mb, "account")
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if address.is_empty() || address != account {
        return Err(error(
            "mail.connection_mismatch",
            "the mailbox connection is signed in to another account",
            json!({ "connection": id, "mailbox": mailbox, "hint": "use the mailbox made for this connection" }),
        ));
    }
    let generation = a.get("generation").and_then(Value::as_i64).ok_or_else(|| error("mail.connection_not_ready", "the mailbox connection has no generation", json!({ "connection": id, "hint": "sign in to the connection, then ask for a new preview" })))?;
    Ok(Conn {
        generation,
        address,
    })
}

/// The connection fields frozen in a target, if it has them.
fn frozen_conn(t: &Value) -> Option<Conn> {
    t.get("connection")?.as_str()?;
    Some(Conn {
        generation: t.get("generation")?.as_i64()?,
        address: t.get("address")?.as_str()?.to_string(),
    })
}

/// The target of a deposit as canonical JSON (keys sorted, no white space): the mailbox and the
/// fields of it that decide where the draft goes, the folder the drone found and the flags. The
/// fields stand in for the mailbox's version, which changes whenever the drone records the folder.
/// A mailbox with a `connection` is reached through it: the target names the connection, its
/// `generation` and `address` (from `conn`) instead of `credentialRef`.
pub fn target(
    mail: &str,
    mailbox: &str,
    mb: &Map<String, Value>,
    conn: Option<&Conn>,
) -> Result<Value, String> {
    let folder = attr_str(mb, "draftsFolderName").ok_or_else(|| error("mail.no_drafts_folder", "the drafts folder of the mailbox is not known yet", json!({ "mailbox": mailbox, "hint": "wait until the depositing drone has connected to the mailbox" })))?;
    if let Some(over) = attr_str(mb, "draftsFolder")
        && over != folder
    {
        return Err(error(
            "mail.no_drafts_folder",
            "the drafts folder found differs from the one set at the mailbox",
            json!({ "mailbox": mailbox, "hint": "clear draftsFolderName of the mailbox so that the depositing drone looks for the folder again" }),
        ));
    }
    let access = attr_str(mb, "access").unwrap_or_else(|| ACCESS[0].to_string());
    if let Some(c) = attr_str(mb, "connection") {
        let conn = conn.ok_or_else(|| {
            error(
                "mail.connection_unavailable",
                "the mailbox connection was not read",
                json!({ "connection": c, "mailbox": mailbox, "hint": "ask for a new preview" }),
            )
        })?;
        if access != "davmail" || attr_str(mb, "credentialRef").is_some() {
            return Err(error(
                "mail.mailbox_access",
                "a mailbox reached through a connection has access davmail and no credentialRef",
                json!({ "mailbox": mailbox, "hint": "clear credentialRef, or the connection, at the mailbox" }),
            ));
        }
        return Ok(json!({
            "access": access,
            "account": attr_str(mb, "account"),
            "address": conn.address,
            "connection": c,
            "flags": FLAGS,
            "folder": folder,
            "generation": conn.generation,
            "mail": mail,
            "mailbox": mailbox,
            "server": attr_str(mb, "server"),
            "uidValidity": mb.get("draftsUidValidity").and_then(Value::as_i64),
        }));
    }
    Ok(json!({
        "access": access,
        "account": attr_str(mb, "account"),
        "credentialRef": attr_str(mb, "credentialRef"),
        "flags": FLAGS,
        "folder": folder,
        "mail": mail,
        "mailbox": mailbox,
        "server": attr_str(mb, "server"),
        "uidValidity": mb.get("draftsUidValidity").and_then(Value::as_i64),
    }))
}

/// `sha256:<hex>` over the length of the message, a colon, the message and the target JSON.
pub fn fingerprint(eml: &[u8], target_json: &str) -> String {
    let mut data = format!("{}:", eml.len()).into_bytes();
    data.extend_from_slice(eml);
    data.extend_from_slice(target_json.as_bytes());
    format!("sha256:{}", crate::hash::sha256_hex(&data))
}

/// The mailbox of a mail, read as the carrier: the target must not depend on what the caller sees.
fn mailbox_of(host: &dyn Host, mail_view: &Value) -> Result<(String, Map<String, Value>), String> {
    let id = mail_view
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // a draft that points to two mailboxes (in the middle of an order) is deposited nowhere
    let mb = crate::freeze::one_ref(mail_view, "mailbox")
        .map_err(|_| crate::freeze::ambiguous(id, "mailbox"))?
        .ok_or_else(|| {
            error(
                "mail.no_sender",
                "the draft belongs to no mailbox",
                json!({ "hint": "link the draft to its mailbox" }),
            )
        })?;
    mailbox_by_id(host, &mb)
}

fn mailbox_by_id(host: &dyn Host, mb: &str) -> Result<(String, Map<String, Value>), String> {
    let mb = mb.to_string();
    let view = host.get_as_system(&mb).map_err(|_| {
        error(
            "mail.not_a_mailbox",
            "the mailbox cannot be read",
            json!({ "mailbox": mb, "hint": "give a draft of a mailbox of this module" }),
        )
    })?;
    let attrs = part(&view, MAILBOX).cloned().ok_or_else(|| {
        error(
            "mail.not_a_mailbox",
            "the object is not a mailbox",
            json!({ "mailbox": mb, "hint": "give a draft of a mailbox of this module" }),
        )
    })?;
    Ok((mb, attrs))
}

/// `depositPreview {id}`: the message of the draft `id` as it would lie in the drafts folder (with
/// `Bcc` and `X-I3cm-Deposit-Id`) and the target, frozen as the mail's deposit (`preview`). A new
/// preview replaces one that is not queued or deposited. Needs `write` at the draft. Returns what a
/// confirming account has to see (with `letterheadName`, the letterhead the draft is framed by, and
/// the builder's `warnings`), and the `fingerprint` that binds the confirmation.
pub fn deposit_preview(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id")
        .ok_or_else(|| bad("id", "id (the draft) is required", "give the id of a draft"))?;
    let view = writable_draft(host, &id)?;
    let attrs = part(&view, MAIL).cloned().unwrap_or_default();
    let room = crate::work::home_room(host, &view).ok_or_else(|| {
        error(
            "mail.not_a_mail",
            "the draft has no room",
            json!({ "id": id, "hint": "give the id of a draft you may write" }),
        )
    })?;
    let old = deposit_of(host, &id)?;
    if let Some((d, v)) = &old {
        let st = attr_str(&deposit_attrs(v), "depositStatus");
        if matches!(st.as_deref(), Some("queued" | "deposited")) {
            return Err(error(
                "mail.deposit_busy",
                "the draft is queued for the mailbox or lies there already",
                json!({ "id": id, "deposit": d, "depositStatus": st, "hint": "make a new draft to deposit it again" }),
            ));
        }
    }
    let (mb, mb_attrs) = mailbox_of(host, &view)?;
    if let Some(reason) = deposit_refusal(&mb_attrs) {
        return Err(no_way(&id, &mb, attr_str(&mb_attrs, "access"), reason));
    }
    let conn = match attr_str(&mb_attrs, "connection") {
        Some(c) => Some(connection(host, &c, &mb, &mb_attrs)?),
        None => None,
    };
    let tgt = target(&id, &mb, &mb_attrs, conn.as_ref())?;
    let p = prepare(host, &id, &view, &attrs)?;
    let now = host.now();
    let mid = crate::send::message_id(&id, now, &p.from);
    // a value without meaning: it travels with the draft to the recipients once it is sent
    let deposit_id = crate::hash::sha256_hex(
        format!(
            "deposit|{id}|{}",
            now.to_rfc3339_opts(SecondsFormat::Nanos, true)
        )
        .as_bytes(),
    )[..32]
        .to_string();
    let built = p.build(
        now,
        &mid,
        true,
        &[(DEPOSIT_HEADER.to_string(), deposit_id.clone())],
    )?;
    let eml = built.eml;
    let letterhead = p.frame.as_ref().map(|f| f.name.clone());
    if eml.len() > crate::import::MAX_ORIGINAL {
        return Err(error(
            "mail.too_large",
            "the message would be larger than module code can write",
            json!({ "limit": crate::import::MAX_ORIGINAL, "size": eml.len(), "hint": "send large files as links" }),
        ));
    }
    let target_json = tgt.to_string();
    let fp = fingerprint(&eml, &target_json);
    let mut a = Map::new();
    a.insert("depositStatus".into(), json!("preview"));
    a.insert("fingerprint".into(), json!(fp));
    a.insert("target".into(), json!(target_json));
    a.insert("access".into(), tgt["access"].clone());
    // the way module that deposits it; none for a mailbox no way module reaches (`graph`)
    if let Some(w) = crate::work::way_for_access(tgt["access"].as_str()) {
        a.insert("way".into(), json!(w));
    }
    a.insert("depositId".into(), json!(deposit_id));
    a.insert("messageId".into(), json!(mid));
    a.insert("previewAt".into(), json!(stamp(now)));
    if let Some(l) = &letterhead {
        a.insert("letterheadName".into(), json!(l));
    }
    let mut ops = Vec::new();
    let mut expect = Map::new();
    if let Some((d, v)) = &old {
        // the old one must still be as read: queued meanwhile, it is not deleted
        ops.push(json!({ "op": "delete", "id": d }));
        expect.insert(d.clone(), json!(need_version(v)?));
    }
    ops.push(json!({ "op": "create", "ref": "d", "room": room, "types": { DEPOSIT: a } }));
    ops.push(json!({ "op": "link", "reference": LINK_DEPOSIT, "from": "d", "to": id }));
    let mut content = json!({ "op": "content", "id": "d", "mediaType": "message/rfc822", "filename": "draft.eml" });
    if host.uploads() {
        // the carrier's order assigns it, so it must be the carrier's upload
        content["upload"] =
            json!(host.put_upload_as_system(&eml, "message/rfc822", "draft.eml")?);
    } else {
        content["base64"] = json!(B64.encode(&eml));
    }
    ops.push(content);
    let created = if expect.is_empty() {
        host.order_as_system(&Value::Array(ops))?
    } else {
        host.order_as_system(&json!({ "ops": ops, "expectVersions": expect }))?
    };
    let dep = created
        .get("d")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.order_result",
                "the kernel did not report a created object",
                json!({ "ref": "d", "hint": "report this to the operator of the instance" }),
            )
        })?;
    let files: Vec<Value> = p.files.iter().map(|f| json!({ "name": f.name, "size": f.data.len(), "mediaType": f.media_type.clone().unwrap_or_else(|| i3cm_text::compose::media_type_for(&f.name).to_string()) })).collect();
    Ok(json!({
        "mail": id, "deposit": dep, "mailbox": mb, "server": tgt["server"], "account": tgt["account"], "access": tgt["access"],
        "folder": tgt["folder"], "from": p.from, "replyTo": p.reply_to, "to": p.to, "cc": p.cc, "bcc": p.bcc, "subject": p.subject,
        "attachments": files, "size": eml.len(), "messageId": mid, "fingerprint": fp,
        "connection": tgt.get("connection"), "generation": tgt.get("generation"), "address": tgt.get("address"),
        "letterheadName": letterhead, "warnings": built.warnings,
    }))
}

/// The frozen target of a deposit (`null` when unreadable).
fn frozen_target(a: &Map<String, Value>) -> Value {
    attr_str(a, "target")
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

/// Whether a deposit (`view`, `a` its attributes, read as the carrier) is frozen, itself or with
/// the mail it was made for: no write reaches it any more.
fn frozen_with_mail(host: &dyn Host, view: &Value, a: &Map<String, Value>) -> bool {
    crate::freeze::is_frozen(view)
        || target_mail(a)
            .and_then(|m| host.get_as_system(&m).ok())
            .is_some_and(|mv| crate::freeze::is_frozen(&mv))
}

/// The mail a deposit was made for, from its frozen target.
fn target_mail(a: &Map<String, Value>) -> Option<String> {
    frozen_target(a)
        .get("mail")
        .and_then(Value::as_str)
        .map(String::from)
}

fn stale(id: &str) -> String {
    error(
        "mail.preview_stale",
        "the deposit is not the one previewed",
        json!({ "id": id, "hint": "ask for a new preview (depositPreview) and confirm that" }),
    )
}

/// `confirmDeposit {id, fingerprint}`: confirms the previewed deposit of the draft `id`. Any account
/// with `write` at the draft may (a person or an agent: a deposited draft sends nothing), and only
/// for the fingerprint of the current preview. Records which account and when.
pub fn confirm_deposit(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the draft) is required",
            "give the id of the draft",
        )
    })?;
    let fp = str_param(params, "fingerprint").ok_or_else(|| {
        bad(
            "fingerprint",
            "fingerprint is required",
            "give the fingerprint the preview returned",
        )
    })?;
    writable_draft(host, &id)?;
    let me = host.me()?;
    let (d, dv) = deposit_of(host, &id)?.ok_or_else(|| stale(&id))?;
    let a = deposit_attrs(&dv);
    if !matches!(
        attr_str(&a, "depositStatus").as_deref(),
        Some("preview" | "confirmed")
    ) || attr_str(&a, "fingerprint").as_deref() != Some(fp.as_str())
        || target_mail(&a).as_deref() != Some(id.as_str())
    {
        return Err(stale(&id));
    }
    // over a connection: the caller must read it, and it must still be the one previewed
    let frozen = frozen_target(&a);
    if let Some(c) = frozen.get("connection").and_then(Value::as_str) {
        let mb = frozen["mailbox"].as_str().unwrap_or_default();
        let (_, mb_attrs) = mailbox_by_id(host, mb)?;
        if Some(connection(host, c, mb, &mb_attrs)?) != frozen_conn(&frozen) {
            return Err(stale(&id));
        }
    }
    let now = host.now();
    let mut u = Map::new();
    u.insert("depositStatus".into(), json!("confirmed"));
    u.insert("confirmedBy".into(), json!(me));
    u.insert("confirmedAt".into(), json!(stamp(now)));
    system_update(host, &d, &dv, u)?;
    Ok(
        json!({ "mail": id, "deposit": d, "depositStatus": "confirmed", "confirmedBy": me, "confirmedAt": stamp(now) }),
    )
}

/// `deposit {id, fingerprint}`: queues the confirmed deposit of the draft `id` for the drone,
/// unchanged. Needs `write` at the draft (an agent may call it), a confirmation of this fingerprint
/// and a mailbox whose target fields are still as previewed.
pub fn deposit(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the draft) is required",
            "give the id of the draft",
        )
    })?;
    let fp = str_param(params, "fingerprint").ok_or_else(|| {
        bad(
            "fingerprint",
            "fingerprint is required",
            "give the fingerprint the preview returned",
        )
    })?;
    let view = writable_draft(host, &id)?;
    let (d, dv) = deposit_of(host, &id)?.ok_or_else(|| stale(&id))?;
    let a = deposit_attrs(&dv);
    if attr_str(&a, "fingerprint").as_deref() != Some(fp.as_str()) {
        return Err(stale(&id));
    }
    let status = attr_str(&a, "depositStatus");
    if status.as_deref() != Some("confirmed") {
        return Err(error(
            "mail.not_confirmed",
            "the deposit is not confirmed",
            json!({ "id": id, "depositStatus": status, "hint": "confirm the preview (confirmDeposit) first" }),
        ));
    }
    let way = attr_str(&a, "way");
    if way.as_deref().and_then(crate::work::way_room).is_none() {
        return Err(error(
            "mail.no_deposit_way",
            "no way module deposits drafts in this mailbox",
            json!({ "id": id, "deposit": d, "access": a.get("access"), "way": way, "hint": "this mailbox is not reached over IMAP or DavMail; send the mail instead" }),
        ));
    }
    let confirmed_at = time_attr(&a, "confirmedAt");
    if confirmed_at.is_none_or(|t| host.now() - t > chrono::Duration::days(CONFIRMATION_DAYS)) {
        return Err(error(
            "mail.preview_stale",
            "the confirmation is older than 7 days",
            json!({ "id": id, "hint": "ask for a new preview (depositPreview) and confirm that" }),
        ));
    }
    let (mb, mb_attrs) = mailbox_of(host, &view)?;
    // the mailbox may (still) be deposited in: `imap-oauth` never, an IMAP password only with the
    // switch `depositWithPassword`
    if let Some(reason) = deposit_refusal(&mb_attrs) {
        return Err(no_way(&id, &mb, attr_str(&mb_attrs, "access"), reason));
    }
    // the connection as previewed: its generation is checked again by the drone
    let conn = frozen_conn(&frozen_target(&a));
    let now_target = target(&id, &mb, &mb_attrs, conn.as_ref())
        .map_err(|_| stale(&id))?
        .to_string();
    if attr_str(&a, "target").as_deref() != Some(now_target.as_str()) {
        return Err(stale(&id));
    }
    // the caller reads the deposit of a draft it may write (profile `reader` and those including it)
    let eml = host.content(&d)?;
    if !intact(&a, &eml) {
        return Err(tampered(&id));
    }
    let now = host.now();
    let mut u = Map::new();
    u.insert("depositStatus".into(), json!("queued"));
    u.insert("queuedAt".into(), json!(stamp(now)));
    u.insert("depositAttempts".into(), json!(0));
    for k in ["retryAfter", "depositError", "pendingSince", "begun"] {
        u.insert(k.into(), Value::Null);
    }
    system_update(host, &d, &dv, u)?;
    Ok(json!({ "mail": id, "deposit": d, "depositStatus": "queued" }))
}

/// Whether the stored message and target still give the stored fingerprint: only the module writes
/// them, but the drone's write right on a queued deposit would reach them too.
fn intact(a: &Map<String, Value>, eml: &[u8]) -> bool {
    match (
        attr_str(a, "target"),
        a.get("fingerprint").and_then(Value::as_str),
    ) {
        (Some(t), Some(fp)) => fingerprint(eml, &t) == fp,
        _ => false,
    }
}

fn tampered(id: &str) -> String {
    error(
        "mail.preview_stale",
        "the deposit no longer matches its fingerprint",
        json!({ "id": id, "hint": "ask for a new preview (depositPreview) and confirm that" }),
    )
}

fn not_queued(id: &str, st: Option<String>) -> String {
    error(
        "mail.not_deposit_queued",
        "the deposit is not queued",
        json!({ "id": id, "depositStatus": st, "hint": "take deposits from the filter readyToDeposit" }),
    )
}

fn not_depositor(id: &str) -> String {
    error(
        "mail.not_depositor",
        "the deposit is not queued for you",
        json!({ "id": id, "hint": "take deposits from the filter readyToDeposit, as the depositing drone" }),
    )
}

/// A queued deposit the caller can read.
fn queued(host: &dyn Host, id: &str) -> Result<(Value, Map<String, Value>), String> {
    let view = host.get(id).map_err(|_| not_depositor(id))?;
    let a = part(&view, DEPOSIT).cloned().ok_or_else(|| {
        error(
            "mail.not_depositor",
            "the object is not a deposit",
            json!({ "id": id, "hint": "give the id of a mail:Deposit" }),
        )
    })?;
    let st = attr_str(&a, "depositStatus");
    if st.as_deref() != Some("queued") {
        return Err(not_queued(id, st));
    }
    Ok((view, a))
}

/// A queued deposit that lies in the work room of the depositing drone, and the caller holds the
/// marker `mail:Report` there.
fn queued_for_drone(host: &dyn Host, id: &str) -> Result<(Value, Map<String, Value>), String> {
    let (view, a) = queued(host, id)?;
    match crate::work::report(host, id, crate::work::WORK_DEPOSIT)? {
        crate::work::Report::Ok => Ok((view, a)),
        crate::work::Report::NotWaiting => {
            Err(crate::work::not_waiting(id, crate::work::WORK_DEPOSIT))
        }
        crate::work::Report::Denied => Err(not_depositor(id)),
    }
}

/// The note of a begun append (`beginDeposit`), if any.
fn begun_of(a: &Map<String, Value>) -> Option<Value> {
    a.get("begun").filter(|b| b.is_object()).cloned()
}

/// `beginDeposit {id}`: the drone notes, right before its `APPEND`, that it begins to append the
/// queued deposit `id` (`begun: {at}`, as the carrier). The same call again answers the note
/// already there with `repeated: true` and writes nothing; the drone then does not append. Taken
/// only for a queued deposit in the work room `mail-work/imap-proposal`, from a caller who holds
/// the marker `mail:Report` there and the right the lock needs (`write@mail:Deposit`). The write
/// expects the version read and runs with the locks of the calling order: a deposit another account
/// holds locked is refused by the kernel (`lock.held`), one changed since it was read
/// (`version.changed`). Module code cannot ask the kernel which locks the caller holds, so a call
/// on a deposit nobody holds locked is not refused. A deposit whose mailbox may no longer be
/// deposited in (`depositWithPassword` switched off, `access` changed) is refused with
/// `mail.no_deposit_way` before anything is noted. Returns `{deposit, begun}`.
pub fn begin_deposit(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the deposit) is required",
            "give the id of the queued deposit you locked",
        )
    })?;
    let (view, a) = queued_for_drone(host, &id)?;
    if !host.may(&id, MAY_LOCK)? {
        return Err(crate::protect::or_refused(
            host,
            &id,
            MAY_LOCK,
            not_depositor(&id),
        ));
    }
    if let Some(b) = begun_of(&a) {
        return Ok(json!({ "deposit": id, "begun": b, "repeated": true }));
    }
    // no append begins in a mailbox that may no longer be deposited in (switched off after the
    // deposit was queued): the drone reports the deposit `failed` with this code, or mail ends it
    // once the drone's lock is gone (`endDeposits`, the phase `depositRights` of `prepareStock`)
    if let Some(mb) = frozen_target(&a)["mailbox"].as_str()
        && let Ok((_, mb_attrs)) = mailbox_by_id(host, mb)
        && let Some(reason) = deposit_refusal(&mb_attrs)
    {
        return Err(no_way(&id, mb, attr_str(&mb_attrs, "access"), reason));
    }
    // to the millisecond, so that a note another holder wrote in the same second is not taken for
    // the reporter's own (the echo is compared as an instant: a note of 0.22.4 in whole seconds
    // still matches its echo)
    let b = json!({ "at": host.now().to_rfc3339_opts(SecondsFormat::Millis, true) });
    let mut u = Map::new();
    u.insert("begun".into(), b.clone());
    system_update(host, &id, &view, u)?;
    Ok(json!({ "deposit": id, "begun": b }))
}

/// `depositJob {id}`: what the drone needs for one queued deposit: the message (`eml`, base64), the
/// frozen target, `depositId`, `messageId`, the flags, and who confirmed it when (`confirmedBy`,
/// `confirmedAt`), and `begun` when an append was begun (`beginDeposit`) and not settled by a
/// report. Reads only: the deposit in the caller's identity (`mail.not_depositor` when it cannot),
/// then its mailbox as the carrier; a deposit without `begun` whose mailbox may no longer be
/// deposited in (`deposit_refusal`) is refused with `mail.no_deposit_way`.
pub fn deposit_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the deposit) is required",
            "give the id of a queued deposit",
        )
    })?;
    let (_, a) = queued(host, &id)?;
    // a mailbox that may no longer be deposited in hands out no job, so that a drone that skips
    // `beginDeposit` does not append either; with a begun append the job is handed out as before,
    // so that the drone searches and reports
    // (the mailbox read as the carrier, after the caller's own read of the queued deposit above,
    // so that the gate holds also for a mailbox the drone no longer reads; the deposit's target
    // names the mailbox already, so a caller learns nothing it could not read)
    if begun_of(&a).is_none()
        && let Some(mb) = frozen_target(&a)["mailbox"].as_str()
        && let Ok((_, mb_attrs)) = mailbox_by_id(host, mb)
        && let Some(reason) = deposit_refusal(&mb_attrs)
    {
        return Err(no_way(&id, mb, attr_str(&mb_attrs, "access"), reason));
    }
    let target: Value = attr_str(&a, "target")
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let eml = host.content(&id)?;
    if !intact(&a, &eml) {
        return Err(tampered(&id));
    }
    let mut out = json!({
        "eml": B64.encode(&eml), "target": target, "mailbox": target["mailbox"], "depositId": attr_str(&a, "depositId"), "messageId": attr_str(&a, "messageId"),
        "flags": FLAGS, "fingerprint": attr_str(&a, "fingerprint"), "confirmedBy": attr_str(&a, "confirmedBy"), "confirmedAt": time_attr(&a, "confirmedAt").map(stamp),
    });
    if let Some(b) = begun_of(&a) {
        out["begun"] = b;
    }
    Ok(out)
}

/// A word of an error class or code: letters, digits, `.`, `_` and `-`, at most 100 characters.
fn word(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    (!s.is_empty()
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
    .then(|| s.to_string())
}

/// What a `deposited` report is about.
enum Reported {
    /// A queued deposit in the work room, reported by a caller who holds the marker there.
    Queued(Value, Map<String, Value>),
    /// A late `deposited` for a deposit reported `unclear`, which has left the work room.
    Late(Value, Map<String, Value>),
    /// The same report again on a deposit it settled already: answered, nothing written.
    Repeated(Value),
}

/// Whether the values a report names are the ones stored at the deposit (a value the report
/// leaves out counts as the same).
fn same_values(
    a: &Map<String, Value>,
    folder: Option<&str>,
    uid: Option<i64>,
    uid_validity: Option<i64>,
) -> bool {
    folder.is_none_or(|f| attr_str(a, "folder").as_deref() == Some(clean::cut_bytes(f, 500)))
        && uid.is_none_or(|u| a.get("uid").and_then(Value::as_i64) == Some(u))
        && uid_validity.is_none_or(|v| a.get("uidValidity").and_then(Value::as_i64) == Some(v))
}

/// The deposit a `deposited` report is about. A deposit reported `unclear` or `deposited` has left
/// the work room; from a caller who holds the marker `mail:Report` in the work room a late
/// `deposited` for an unclear deposit is still taken, and the same report again on a deposit it
/// settled (same status, same folder, uid and UIDVALIDITY) is answered `repeated`. Otherwise the
/// deposit is queued, lies in the work room and the caller holds the marker there.
fn reported(
    host: &dyn Host,
    id: &str,
    status: &str,
    folder: Option<&str>,
    uid: Option<i64>,
    uid_validity: Option<i64>,
) -> Result<Reported, String> {
    if let Ok(sv) = host.get_as_system(id)
        && let Some(a) = part(&sv, DEPOSIT).cloned()
        && let Some(st) =
            attr_str(&a, "depositStatus").filter(|s| matches!(s.as_str(), "unclear" | "deposited"))
        && crate::work::may_report(host, crate::work::WORK_DEPOSIT)?
    {
        if st == status && same_values(&a, folder, uid, uid_validity) {
            // the report names the values stored: whether they differ from the target, as the
            // first report answered
            let target = frozen_target(&a);
            let stored_folder = attr_str(&a, "folder");
            let mismatch = stored_folder
                .as_deref()
                .is_some_and(|f| target["folder"].as_str() != Some(f))
                || a.get("uidValidity")
                    .and_then(Value::as_i64)
                    .is_some_and(|u| target["uidValidity"].as_i64().is_some_and(|t| t != u));
            return Ok(Reported::Repeated(json!({
                "deposit": id, "depositStatus": st, "depositAttempts": a.get("depositAttempts").cloned().unwrap_or(Value::Null),
                "folderMismatch": mismatch, "repeated": true,
            })));
        }
        if st == "unclear" && status == "deposited" {
            // a deposit that froze with its mail meanwhile takes no report any more: the
            // module's refusal, not the kernel's `object.frozen` at the write
            if frozen_with_mail(host, &sv, &a) {
                return Err(error(
                    "mail.not_deposit_queued",
                    "the deposit froze with its mail and takes no report any more",
                    json!({ "id": id, "depositStatus": st, "frozen": true, "hint": "nothing to report: the deposit stays unclear; a person checks the drafts folder" }),
                ));
            }
            return Ok(Reported::Late(sv, a));
        }
        return Err(not_queued(id, Some(st)));
    }
    if let Ok(sv) = host.get_as_system(id)
        && part(&sv, DEPOSIT)
            .and_then(|a| attr_str(a, "depositStatus"))
            .as_deref()
            == Some("unclear")
    {
        // an unclear deposit has left the work room: only the drone's marker reaches it. A
        // protection of the work room takes the marker away: the drone gets `room.protected`,
        // only when it reads the deposit (else the answer would tell that the id is an unclear
        // deposit)
        let rid = crate::work::room_id(host, crate::work::WORK_DEPOSIT)?;
        if host.get(id).is_ok()
            && let Some(e) =
                crate::protect::refusal_at_work_room(host, &rid, id, crate::work::MAY_REPORT)
        {
            return Err(e);
        }
        return Err(not_depositor(id));
    }
    let (view, a) = queued_for_drone(host, id)?;
    Ok(Reported::Queued(view, a))
}

/// `deposited {id, status, uid?, uidValidity?, folder, error?, retryAfter?, written?, begun?, at?}`:
/// what the drone reports for a queued deposit: `deposited`, `retry` (queued again after a wait:
/// 1, 5, 15, then 60 minutes, or the drone's `retryAfter` in seconds when longer; ended from the
/// 8th report; a `retry` with error class `pending` counts as no attempt for 30 minutes from the
/// first one), `failed` (certainly nothing was written) or `unclear` (an append was begun and the
/// drone cannot tell whether the draft lies in the folder: the deposit ends and a person decides).
/// The note of a begun append (`begun`, from `beginDeposit`) is cleared only by `failed` or a
/// `retry` with `written: false` that echo its time (`begun`, the `at` the reporter's own
/// `beginDeposit` wrote): a `retry` with `written: false` but without that echo counts as a plain
/// `retry`, and a `failed` without it ends `unclear`. A `retry` that keeps the note and uses up
/// the last attempt ends `unclear` instead of `failed`. A `folder` (or `uidValidity`) other than
/// the target's makes it `failed` (`mail.folder_mismatch`), or `unclear` while the note may stand
/// for a draft in the folder (it is kept), and the drafts folder recorded at the mailbox is
/// forgotten. A late `deposited` for a deposit reported `unclear` still makes it `deposited` (with
/// a mismatch it stays `unclear`). The same `unclear` or `deposited` report again answers
/// `repeated: true` and writes nothing. `error` is `{class, code}`, nothing else is kept. Written
/// as the carrier after the deposit is found in the work room `mail-work/imap-proposal` and the
/// caller may create the marker `mail:Report` in that work room (the depositing drone's profile of
/// the way module).
pub fn deposited(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").ok_or_else(|| {
        bad(
            "id",
            "id (the deposit) is required",
            "give the id of the queued deposit",
        )
    })?;
    let status = match str_param(params, "status").as_deref() {
        Some(s @ ("deposited" | "retry" | "failed" | "unclear")) => s.to_string(),
        _ => {
            return Err(bad(
                "status",
                "status must be deposited, retry, failed or unclear",
                "report deposited, retry (trying again later), failed (giving up, nothing was written) or unclear (an append was begun and it is not known whether the draft lies in the folder)",
            ));
        }
    };
    let written = match params.get("written") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(w)) => Some(*w),
        Some(_) => {
            return Err(bad(
                "written",
                "written must be true or false",
                "give written: false with a retry when certainly nothing was written, else leave it out",
            ));
        }
    };
    // the time of the note the reporter's own beginDeposit wrote, echoed
    let echo = match params.get("begun") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) => Some(
            DateTime::parse_from_rfc3339(t)
                .map_err(|_| {
                    bad(
                        "begun",
                        "begun is not an RFC 3339 time",
                        "echo begun.at as beginDeposit answered it",
                    )
                })?
                .with_timezone(&Utc),
        ),
        Some(_) => {
            return Err(bad(
                "begun",
                "begun must be the time beginDeposit answered",
                "echo begun.at as beginDeposit answered it, or leave it out",
            ));
        }
    };
    // a retry or failure may come before the drone knew the folder (an unreadable job, no login)
    let folder = str_param(params, "folder");
    if status == "deposited" && folder.is_none() {
        return Err(bad(
            "folder",
            "a deposited draft needs folder",
            "give the folder the draft was appended to",
        ));
    }
    let at = match str_param(params, "at") {
        None => host.now(),
        Some(s) => DateTime::parse_from_rfc3339(&s)
            .map_err(|_| {
                bad(
                    "at",
                    "at is not an RFC 3339 time",
                    "for example 2026-12-03T19:00:00Z",
                )
            })?
            .with_timezone(&Utc),
    };
    // a drone's clock ahead of the module's does not date a deposit into the future
    let at = at.min(host.now());
    let uid_validity = params.get("uidValidity").and_then(Value::as_i64);
    if status == "deposited" && uid_validity.is_none() {
        return Err(bad(
            "uidValidity",
            "a deposited draft needs uidValidity",
            "give the UIDVALIDITY of the folder (and uid from APPENDUID when the server gives one)",
        ));
    }
    let uid = params.get("uid").and_then(Value::as_i64);
    let (view, a, late) = match reported(host, &id, &status, folder.as_deref(), uid, uid_validity)?
    {
        Reported::Repeated(out) => return Ok(out),
        Reported::Queued(v, a) => (v, a, false),
        Reported::Late(v, a) => (v, a, true),
    };
    let target: Value = attr_str(&a, "target")
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let mismatch = folder
        .as_deref()
        .is_some_and(|f| target["folder"].as_str() != Some(f))
        || uid_validity.is_some_and(|u| target["uidValidity"].as_i64().is_some_and(|t| t != u));
    let err = params.get("error").and_then(|e| {
        Some(json!({ "class": word(e.get("class"))?, "code": word(e.get("code"))? }))
    });
    let mut u = Map::new();
    // a drone not ready yet (class `pending`) does not use up attempts, for a while
    let before = a
        .get("depositAttempts")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pending_since = time_attr(&a, "pendingSince");
    let pending = status == "retry"
        && !mismatch
        && err.as_ref().is_some_and(|e| e["class"] == "pending")
        && pending_since
            .is_none_or(|t| host.now() - t <= chrono::Duration::minutes(PENDING_MINUTES));
    if pending && pending_since.is_none() {
        u.insert("pendingSince".into(), json!(stamp(host.now())));
    }
    let attempts = if pending { before } else { before + 1 };
    u.insert("depositAttempts".into(), json!(attempts));
    if let Some(f) = &folder {
        u.insert("folder".into(), json!(clean::cut_bytes(f, 500)));
    }
    // where the message may lie, also when the report fails it (for cleaning up)
    if let Some(uid) = uid {
        u.insert("uid".into(), json!(uid));
    }
    if let Some(v) = uid_validity {
        u.insert("uidValidity".into(), json!(v));
    }
    // a begun append whose outcome the drone does not know: the draft may lie in the folder. Only
    // the holder whose own beginDeposit wrote the note (it echoes its time) may say nothing was
    // written
    let begun = begun_of(&a);
    let echoed = begun.as_ref().is_some_and(|b| {
        echo.is_some()
            && b.get("at")
                .and_then(Value::as_str)
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.with_timezone(&Utc))
                == echo
    });
    let maybe_written = begun.is_some()
        && match status.as_str() {
            "retry" => !(written == Some(false) && echoed),
            "failed" => !echoed,
            _ => true,
        };
    let new_status = if mismatch {
        u.insert(
            "depositError".into(),
            json!(json!({ "class": "target", "code": "mail.folder_mismatch" }).to_string()),
        );
        if status == "unclear" || late || maybe_written {
            "unclear"
        } else {
            "failed"
        }
    } else {
        if let Some(e) = &err {
            u.insert("depositError".into(), json!(e.to_string()));
        }
        match status.as_str() {
            "retry" if pending || attempts < MAX_DEPOSIT_ATTEMPTS => "retry",
            "retry" | "failed" if maybe_written => "unclear",
            "retry" => "failed",
            s => s,
        }
    }
    .to_string();
    match new_status.as_str() {
        "deposited" => {
            u.insert("depositStatus".into(), json!("deposited"));
            u.insert("depositedAt".into(), json!(stamp(at)));
            u.insert("retryAfter".into(), Value::Null);
            u.insert("depositError".into(), Value::Null);
        }
        "retry" => {
            // the wait counts from now, not from `at`; the drone may ask for a longer one
            let own = retry_wait(attempts.max(1));
            let asked = params
                .get("retryAfter")
                .and_then(Value::as_i64)
                .filter(|s| *s > 0)
                .map(|s| chrono::Duration::seconds(s.min(MAX_RETRY_AFTER)));
            let wait = asked.filter(|w| *w > own).unwrap_or(own);
            u.insert("retryAfter".into(), json!(stamp(host.now() + wait)));
            // certainly nothing written: the next attempt appends as if none had begun
            if begun.is_some() && !maybe_written {
                u.insert("begun".into(), Value::Null);
            }
        }
        "unclear" => {
            // the deposit ends; the note of the begun append stays as the reason
            u.insert("depositStatus".into(), json!("unclear"));
            u.insert("retryAfter".into(), Value::Null);
        }
        _ => {
            u.insert("depositStatus".into(), json!("failed"));
            u.insert("retryAfter".into(), Value::Null);
            if begun.is_some() {
                u.insert("begun".into(), Value::Null);
            }
        }
    }
    system_update(host, &id, &view, u)?;
    if mismatch {
        forget_drafts_folder(host, &target)?;
    }
    let shown = if new_status == "retry" {
        "queued"
    } else {
        new_status.as_str()
    };
    Ok(
        json!({ "deposit": id, "depositStatus": shown, "depositAttempts": attempts, "folderMismatch": mismatch }),
    )
}

/// After a folder mismatch the folder recorded at the mailbox is stale (renamed, or recreated with a
/// new UIDVALIDITY): it is cleared, if it is still the one the deposit was frozen with, so the
/// mailbox again has no drafts folder and new previews wait for the drone.
fn forget_drafts_folder(host: &dyn Host, target: &Value) -> Result<(), String> {
    let Some(mb) = target["mailbox"].as_str() else {
        return Ok(());
    };
    let Ok(view) = host.get_as_system(mb) else {
        return Ok(());
    };
    let Some(attrs) = part(&view, MAILBOX) else {
        return Ok(());
    };
    if attr_str(attrs, "draftsFolderName").as_deref() != target["folder"].as_str()
        || attrs.get("draftsUidValidity").and_then(Value::as_i64) != target["uidValidity"].as_i64()
    {
        return Ok(());
    }
    let u =
        json!({ "draftsFolderName": null, "draftsUidValidity": null, "draftsResolvedAt": null });
    let ops = json!([{ "op": "update", "id": mb, "types": { MAILBOX: u } }]);
    host.order_as_system(&json!({ "ops": ops, "expectVersions": { mb: need_version(&view)? } }))?;
    Ok(())
}

/// `draftsFolderFound {mailbox, name, uidValidity}`: the drone records the drafts folder it found in
/// the mailbox (`\Drafts`, or the one set as `draftsFolder`, which `name` must then equal). The
/// mailbox must lie in the work room `mail-work/imap-proposal` (filter `reachedOverImap`) and the
/// caller may create the marker `mail:Report` there; it gets no write right on mailboxes, which
/// would let it name itself a reader.
pub fn drafts_folder_found(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mb = str_param(params, "mailbox").ok_or_else(|| {
        bad(
            "mailbox",
            "mailbox is required",
            "give the id of the mailbox",
        )
    })?;
    let name = str_param(params, "name").ok_or_else(|| {
        bad(
            "name",
            "name is required",
            "give the name of the drafts folder",
        )
    })?;
    let uid_validity = params
        .get("uidValidity")
        .and_then(Value::as_i64)
        .filter(|v| *v > 0)
        .ok_or_else(|| {
            bad(
                "uidValidity",
                "uidValidity is required",
                "give the UIDVALIDITY of the folder",
            )
        })?;
    let no = || {
        error(
            "mail.not_depositor",
            "the mailbox is not open to you",
            json!({ "mailbox": mb, "hint": "report the drafts folder of mailboxes in your work room, as the depositing drone" }),
        )
    };
    let view = host.get(&mb).map_err(|_| no())?;
    let attrs = part(&view, MAILBOX).cloned().ok_or_else(no)?;
    // a mailbox the drone reaches lies in its work room
    match crate::work::report(host, &mb, crate::work::WORK_DEPOSIT)? {
        crate::work::Report::Ok => {}
        crate::work::Report::NotWaiting => {
            return Err(crate::work::not_waiting(&mb, crate::work::WORK_DEPOSIT));
        }
        crate::work::Report::Denied => return Err(no()),
    }
    // the same folder reported again changes nothing (and no version)
    if attr_str(&attrs, "draftsFolderName").as_deref() == Some(name.as_str())
        && attrs.get("draftsUidValidity").and_then(Value::as_i64) == Some(uid_validity)
    {
        return Ok(
            json!({ "mailbox": mb, "draftsFolderName": name, "draftsUidValidity": uid_validity, "draftsResolvedAt": attrs.get("draftsResolvedAt").cloned().unwrap_or(Value::Null), "unchanged": true }),
        );
    }
    if let Some(over) = attr_str(&attrs, "draftsFolder")
        && over != name
    {
        return Err(error(
            "mail.folder_mismatch",
            "the folder found is not the one set at the mailbox",
            json!({ "mailbox": mb, "draftsFolder": over, "hint": "use the folder set as draftsFolder, or report it as missing" }),
        ));
    }
    let now = host.now();
    let mut u = Map::new();
    u.insert(
        "draftsFolderName".into(),
        json!(clean::cut_bytes(&name, 500)),
    );
    u.insert("draftsUidValidity".into(), json!(uid_validity));
    u.insert("draftsResolvedAt".into(), json!(stamp(now)));
    let ops = json!([{ "op": "update", "id": mb, "types": { MAILBOX: u } }]);
    host.order_as_system(&json!({ "ops": ops, "expectVersions": { &mb: need_version(&view)? } }))?;
    Ok(
        json!({ "mailbox": mb, "draftsFolderName": name, "draftsUidValidity": uid_validity, "draftsResolvedAt": stamp(now) }),
    )
}

/// `checkDeposit`, the hook on `mail:Deposit`:
/// - phase `before` on `create` and `update`: only the module's carrier writes deposits
///   (`mail.deposit_fixed`); the drone's write right on a queued deposit serves only to lock it
///   for `beginDeposit` and `deposited`, and its create right only `draftsFolderFound`.
/// - phase `commit` on `link` or `unlink` of `mail:Deposit.mail` (a commit hook runs as the caller of
///   the whole call, so it checks the result): a deposit is linked only to the mail its target
///   names, and unlinked only when the deposit or the mail is deleted (`mail.deposit_fixed`).
pub fn check_deposit(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let fixed = |id: &str| {
        error(
            "mail.deposit_fixed",
            "a deposit is written only by the module",
            json!({ "id": id, "hint": "use depositPreview, confirmDeposit, deposit, beginDeposit or deposited" }),
        )
    };
    let id = str_param(params, "id").unwrap_or_default();
    let phase = params.get("phase").and_then(Value::as_str);
    match phase {
        Some("before") => {
            if host.is_system()? {
                Ok(json!({}))
            } else {
                Err(fixed(&id))
            }
        }
        Some("commit") => {
            let one = [params.clone()];
            let triggers = params
                .get("triggers")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&one);
            for t in triggers {
                if t.get("end")
                    .and_then(Value::as_str)
                    .is_some_and(|e| e != "mail")
                {
                    continue;
                }
                let on = t.get("on").and_then(Value::as_str);
                let other = t.get("other").and_then(Value::as_str).unwrap_or_default();
                // a deposit gone by the end of the order (deleted with its mail, or replaced) is fine
                let Ok(view) = host.get_as_system(&id) else {
                    continue;
                };
                match on {
                    Some("link") => {
                        if target_mail(&deposit_attrs(&view)).as_deref() != Some(other) {
                            return Err(fixed(&id));
                        }
                    }
                    Some("unlink") if host.get_as_system(other).is_ok() => return Err(fixed(&id)),
                    _ => {}
                }
            }
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}
