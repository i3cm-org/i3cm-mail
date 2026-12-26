//! `mail:Campaign`: the state of the mails of one mailing sent from one mailbox. It lies in the
//! room of the mailbox, names the mailing by its id (`mailing`, a plain value: the mailing module
//! is optional and the campaign never holds it) and the mailbox by its id (`queueMailbox`), and
//! carries `paused` and `cancelled`. It is never frozen. The module writes it, as its carrier
//! (`checkModuleOnly` refuses everyone else).
//!
//! `sendRendered` creates it with the first mails of a mailing from a mailbox; `pauseCampaign`,
//! `resumeCampaign` and `cancelCampaign` change only it (and `cancelCampaign` the queued mails);
//! `deleteCampaign` deletes it once no open mail of it is left. The mails of a campaign point to it
//! (`campaignRef`) while they are open; the link ends when a mail freezes, so a frozen mail never
//! holds a campaign.
//!
//! **One per mailing and mailbox.** `slot` (`<mailing>|<mailbox>`) is declared `@unique` (per
//! tenant), and every write that creates a campaign looks for it first. Two orders open at the same
//! moment could both create one: the kernel's unique index refuses the second when it writes the
//! campaign (`value.not_unique`, its `constraint` ending in `_slot_u`), and the call answers
//! `mail.campaign_busy`; called again, it finds the first. `sendRendered` and `deleteCampaign` also
//! expect the version of the
//! mailbox and count its `queueSeq` up, so they never run side by side in one mailbox;
//! `pauseCampaign`
//! and `cancelCampaign` rely on the unique slot alone.

use serde_json::{Map, Value, json};

use crate::import::part;
use crate::rendered::{MAILING, literal_ok};
use crate::send::{SEND_RIGHT, bad, mailbox, str_param};
use crate::{CAMPAIGN, Host, LINK_CAMPAIGN, MAIL, MAILBOX, error};

/// A campaign as stored, read as the carrier.
#[derive(Debug, Clone)]
pub struct Campaign {
    pub id: String,
    pub version: Option<i64>,
    pub paused: bool,
    pub cancelled: bool,
    /// where `deleteCampaign` goes on in the mails still pointing to the campaign (`unlinkAfter`)
    pub unlink_after: Option<String>,
}

/// The unique slot of a campaign: the mailing and the mailbox.
pub fn campaign_slot(mailing: &str, mailbox: &str) -> String {
    format!("{mailing}|{mailbox}")
}

/// The campaign of a mailing from a mailbox, read as the carrier; `None` when there is none (or the
/// ids cannot stand in a query).
pub fn find_campaign(
    host: &dyn Host,
    mailing: &str,
    mailbox: &str,
) -> Result<Option<Campaign>, String> {
    if !literal_ok(mailing) || !literal_ok(mailbox) {
        return Ok(None);
    }
    let w = format!("slot = '{}'", campaign_slot(mailing, mailbox));
    let found = host.query_as_system(CAMPAIGN, &json!({ "where": w, "limit": 2 }))?;
    let Some(i) = found
        .get("items")
        .and_then(Value::as_array)
        .and_then(|l| l.first())
    else {
        return Ok(None);
    };
    let Some(id) = i.get("id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let a = part(i, CAMPAIGN).or_else(|| i.get("attributes").and_then(Value::as_object));
    let flag = |k: &str| {
        a.and_then(|a| a.get(k))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    Ok(Some(Campaign {
        id: id.to_string(),
        version: i.get("_version").and_then(Value::as_i64),
        paused: flag("paused"),
        cancelled: flag("cancelled"),
        unlink_after: a
            .and_then(|a| a.get("unlinkAfter"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from),
    }))
}

/// Whether the campaign of a mailing from a mailbox holds its mails back: it is paused or
/// cancelled. No campaign (mails queued before campaigns existed) holds nothing back. A read that
/// fails is passed on: each caller decides on the safe side (the window moves no mail in, an
/// occupied place counts).
pub fn holds_back(host: &dyn Host, mailing: &str, mailbox: &str) -> Result<bool, String> {
    Ok(find_campaign(host, mailing, mailbox)?.is_some_and(|c| c.paused || c.cancelled))
}

/// `mail.campaign_busy`: the kernel refused a campaign created at the same moment by another order
/// (the unique `slot`).
pub fn busy_error(mailing: &str, mailbox: &str) -> String {
    error(
        "mail.campaign_busy",
        "the campaign was created by another call at the same moment",
        json!({ "campaign": mailing, "mailbox": mailbox, "retry": true, "hint": "call again: the campaign is then found" }),
    )
}

/// Whether a kernel error is the refusal of a second campaign of the same slot: the unique index
/// refuses the write (`value.not_unique`; a `constraint` named, it is the index of `slot`), or a
/// kernel that checks uniqueness at the end of the order (`integrity.not_unique` naming the
/// attribute `slot`).
fn slot_taken(e: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(e) else {
        return false;
    };
    match v.get("error_id").and_then(Value::as_str) {
        Some("value.not_unique") => v
            .get("params")
            .and_then(|p| p.get("constraint"))
            .and_then(Value::as_str)
            .is_none_or(|c| c.is_empty() || c.ends_with("_slot_u")),
        Some("integrity.not_unique") => {
            v.get("params")
                .and_then(|p| p.get("attribute"))
                .and_then(Value::as_str)
                == Some("slot")
        }
        _ => false,
    }
}

/// An order that creates a campaign, as the carrier: the kernel's refusal of a second campaign of
/// the slot (another order created it first) becomes `mail.campaign_busy`, which the caller
/// retries.
pub(crate) fn order_creating(
    host: &dyn Host,
    order: &Value,
    creates: bool,
    mailing: &str,
    mailbox: &str,
) -> Result<Value, String> {
    host.order_as_system(order).map_err(|e| {
        if creates && slot_taken(&e) {
            busy_error(mailing, mailbox)
        } else {
            e
        }
    })
}

/// `mail.campaign_paused`: the sending drone is handed no mail of a paused campaign. The drone
/// releases its lock and reports the mail `sent {status: "retry", errorId: "mail.campaign_paused"}`
/// (or an `error` that starts with that id):
/// that takes the mail out of the send window, where it waits while the campaign is paused (also a
/// mail queued before campaigns existed, which `readyToSend` still offers); it counts no attempt
/// and sets `retryAfter` one minute ahead, which this error names.
pub fn paused_error(mailing: &str, mailbox: &str, retry_after: &str) -> String {
    error(
        "mail.campaign_paused",
        "the campaign of the mail is paused",
        json!({ "campaign": mailing, "mailbox": mailbox, "retry": true, "retryAfter": retry_after, "hint": "release the lock and report the mail with sent, status retry, errorId mail.campaign_paused: it leaves the send window and waits until the campaign is resumed" }),
    )
}

/// The operation creating the campaign of a mailing from a mailbox, under the local name `r`, in
/// the room of the mailbox.
pub fn create_op(
    r: &str,
    room: &str,
    mailing: &str,
    mailbox: &str,
    paused: bool,
    cancelled: bool,
) -> Value {
    let mut a = Map::new();
    a.insert("mailing".into(), json!(mailing));
    a.insert("queueMailbox".into(), json!(mailbox));
    a.insert("slot".into(), json!(campaign_slot(mailing, mailbox)));
    if paused {
        a.insert("paused".into(), json!(true));
    }
    if cancelled {
        a.insert("cancelled".into(), json!(true));
    }
    json!({ "op": "create", "ref": r, "room": room, "types": { CAMPAIGN: a } })
}

/// The operation linking a mail (id or local name) to its campaign (id or local name).
pub fn link_op(mail: &str, campaign: &str) -> Value {
    json!({ "op": "link", "reference": LINK_CAMPAIGN, "from": mail, "to": campaign })
}

/// The operation that ends the link of a mail to its campaign, when it has one: a frozen mail
/// would hold the campaign for good, and it could never be deleted. The mail keeps the mailing's id
/// in `campaign`. Transitional: drop this once the kernel lets a reference from a frozen object no
/// longer block deleting its target.
pub fn unlink_ops(mail: &str, view: &Value) -> Vec<Value> {
    if crate::freeze::refs(view, "campaignRef").is_empty() {
        return vec![];
    }
    vec![json!({ "op": "unlink", "id": mail, "end": "campaignRef", "reference": LINK_CAMPAIGN })]
}

/// `mail.campaign_cancelled`: no mail is queued into a cancelled campaign, and the sending drone is
/// handed none of it (it drops the mail without a report; `cancelCampaign` takes it out).
pub fn cancelled_error(mailing: &str, mailbox: &str) -> String {
    error(
        "mail.campaign_cancelled",
        "the campaign is cancelled: nothing more is queued in it",
        json!({ "campaign": mailing, "mailbox": mailbox, "hint": "a cancelled campaign stays cancelled; delete it with deleteCampaign once no open mail is left, then queue the mailing anew" }),
    )
}

/// Whether the caller is the dispatcher of the mailing, read in the caller's identity (whatever
/// its status).
pub(crate) fn is_dispatcher(host: &dyn Host, mailing: &str) -> Result<bool, String> {
    let me = host.me()?;
    Ok(host.get(mailing).ok().is_some_and(|v| {
        part(&v, MAILING)
            .and_then(|a| a.get("dispatcher"))
            .and_then(Value::as_str)
            == Some(me.as_str())
    }))
}

/// `mail.not_campaign_dispatcher`.
pub(crate) fn not_dispatcher(mailing: &str, hint: &str) -> String {
    error(
        "mail.not_campaign_dispatcher",
        "you are not the dispatcher of the campaign",
        json!({ "campaign": mailing, "hint": hint }),
    )
}

/// The mailbox and campaign of a call `{mailbox, campaign}`: the mailbox's attributes and room,
/// and the mailing's id. Checks that the caller may create mails in the room of the mailbox (as for
/// `sendRendered`, else `mail.not_sender`).
pub(crate) fn call_params(
    host: &dyn Host,
    params: &Value,
) -> Result<(String, Map<String, Value>, String, String), String> {
    let mb = str_param(params, "mailbox").ok_or_else(|| {
        bad(
            "mailbox",
            "mailbox is required",
            "give the id of the mailbox the campaign is sent from",
        )
    })?;
    let campaign = str_param(params, "campaign")
        .map(|c| c.trim().to_string())
        .filter(|c| literal_ok(c))
        .ok_or_else(|| {
            bad(
                "campaign",
                "campaign must be the id of a mailing",
                "give the id of the mailing",
            )
        })?;
    let (mb_attrs, room) = mailbox(host, &mb)?;
    if !literal_ok(&mb) {
        return Err(bad(
            "mailbox",
            "the mailbox id cannot be used in a query",
            "give the id of a mailbox",
        ));
    }
    // asked at the room of the mailbox, as `sendRendered` asks
    if !host.may(&room, "create@mail:Mail")? {
        return Err(error(
            "mail.not_sender",
            "you may not queue mails in this mailbox",
            json!({ "mailbox": mb, "hint": "ask for the right to create mails in the room of the mailbox (profile importer or drafter)" }),
        ));
    }
    Ok((mb, mb_attrs, room, campaign))
}

/// Whether the caller writes for the mailing module (`create@mail:CampaignWrite` at the room of
/// the mailbox, its carrier) and reads `mailing` as a mailing: it may cancel and delete that
/// campaign without being the mailing's dispatcher and without the mailing being `cancelled` (it
/// retires old mailings on its upgrade). The marker opens nothing for an id it cannot read.
pub(crate) fn campaign_writer(host: &dyn Host, room: &str, mailing: &str) -> Result<bool, String> {
    Ok(host.may(room, crate::guard::CAMPAIGN_WRITE)?
        && host
            .get(mailing)
            .ok()
            .is_some_and(|v| part(&v, crate::rendered::MAILING).is_some()))
}

/// Who may pause, resume or delete a campaign: the mailing's dispatcher, or anyone who may send
/// from the mailbox (`create@mail:SendRight` at its room, profile `sender`).
fn may_steer(host: &dyn Host, dispatcher: bool, mailing: &str, room: &str) -> Result<(), String> {
    if dispatcher || host.may(room, SEND_RIGHT)? {
        return Ok(());
    }
    Err(not_dispatcher(
        mailing,
        "only the dispatcher of a mailing, or anyone who may send from the mailbox (profile sender), steers its campaign",
    ))
}

/// `pauseCampaign {mailbox, campaign}`: the campaign of the mailing (`campaign`, its id) from the
/// mailbox becomes `paused` (created when there is none yet, as for mails queued before
/// campaigns existed: when a mail of the mailing was queued from the mailbox, or by the dispatcher
/// at the mailbox the mailing points to, else `mail.campaign_not_released`; for a sender nothing
/// changes otherwise). Its waiting mails no longer move into the send window, and the sending drone
/// is no longer offered its mails (`readyToSend`); nothing else changes. Returns `{campaign,
/// mailing, mailbox, paused, cancelled, changed}`.
pub fn pause_campaign(host: &dyn Host, params: &Value) -> Result<Value, String> {
    set_paused(host, params, true)
}

/// `resumeCampaign {mailbox, campaign}`: ends the pause; waiting mails then take free places of
/// the send window (the module fills it at once). Without a campaign nothing changes. Returns as
/// `pauseCampaign`, with `promoted` (mails moved into the window).
pub fn resume_campaign(host: &dyn Host, params: &Value) -> Result<Value, String> {
    set_paused(host, params, false)
}

/// Whether any mail of the mailing was queued from the mailbox (read as the carrier).
fn has_mails(host: &dyn Host, mailing: &str, mailbox: &str) -> Result<bool, String> {
    let w = format!("campaign = '{mailing}' and queueMailbox = '{mailbox}'");
    let page = host.query_as_system(MAIL, &json!({ "where": w, "limit": 1 }))?;
    Ok(page
        .get("items")
        .and_then(Value::as_array)
        .is_some_and(|l| !l.is_empty()))
}

/// Whether the mailing (read in the caller's identity) points to the mailbox (`mailbox`), as
/// `sendRendered` requires of the mailings it queues.
fn mailing_of_mailbox(host: &dyn Host, mailing: &str, mailbox: &str) -> bool {
    host.get(mailing).is_ok_and(|v| {
        crate::freeze::refs(&v, "mailbox")
            .iter()
            .any(|m| m == mailbox)
    })
}

/// Creates the campaign of a mailing from a mailbox, paused, as the carrier; its id and that it is
/// not cancelled.
fn create_paused(
    host: &dyn Host,
    room: &str,
    mailing: &str,
    mailbox: &str,
) -> Result<(String, bool), String> {
    let r = order_creating(
        host,
        &json!([create_op("campaign", room, mailing, mailbox, true, false)]),
        true,
        mailing,
        mailbox,
    )?;
    let id = r.get("campaign").and_then(Value::as_str).ok_or_else(|| {
        error(
            "mail.order_result",
            "the kernel did not report a created object",
            json!({ "ref": "campaign", "hint": "report this to the operator of the instance" }),
        )
    })?;
    Ok((id.to_string(), false))
}

fn set_paused(host: &dyn Host, params: &Value, paused: bool) -> Result<Value, String> {
    let (mb, mb_attrs, room, mailing) = call_params(host, params)?;
    let dispatcher = is_dispatcher(host, &mailing)?;
    may_steer(host, dispatcher, &mailing, &room)?;
    let found = find_campaign(host, &mailing, &mb)?;
    let answer = |id: Option<&str>, cancelled: bool, changed: bool| json!({ "campaign": id, "mailing": mailing, "mailbox": mb, "paused": paused, "cancelled": cancelled, "changed": changed });
    let (id, cancelled) = match &found {
        Some(c) if c.paused == paused => return Ok(answer(Some(&c.id), c.cancelled, false)),
        Some(c) => {
            let op =
                json!({ "op": "update", "id": c.id, "types": { CAMPAIGN: { "paused": paused } } });
            match c.version {
                Some(v) => {
                    host.order_as_system(&json!({ "ops": [op], "expectVersions": { &c.id: v } }))?
                }
                None => host.order_as_system(&json!([op]))?,
            };
            (c.id.clone(), c.cancelled)
        }
        // nothing to resume
        None if !paused => return Ok(answer(None, false, false)),
        // a campaign is created only for a mailing with mails queued here, or by its dispatcher
        // for its own mailbox (as `sendRendered` queues it): a sender creates none otherwise, and
        // the dispatcher none for another mailbox
        None if !has_mails(host, &mailing, &mb)? => {
            if !dispatcher {
                return Ok(answer(None, false, false));
            }
            if !mailing_of_mailbox(host, &mailing, &mb) {
                return Err(error(
                    "mail.campaign_not_released",
                    "the mailing is not one of this mailbox",
                    json!({ "campaign": mailing, "mailbox": mb, "hint": "pause the campaign at the mailbox the mailing points to" }),
                ));
            }
            create_paused(host, &room, &mailing, &mb)?
        }
        None => create_paused(host, &room, &mailing, &mb)?,
    };
    let mut out = answer(Some(&id), cancelled, true);
    if !paused {
        // the waiting mails take the free places; read after the campaign's new state is written
        let f = crate::window::fill(host, &mb, crate::window::size(&mb_attrs), &[], 0, None)?;
        out["promoted"] = json!(f.promoted.len());
        if !f.promoted.is_empty() {
            host.order_as_system(&Value::Array(f.promoted))?;
        }
    }
    Ok(out)
}

/// Mails of a campaign `deleteCampaign` reads to tell how many still hold it.
pub const OPEN_READ: usize = 100;
/// Cancelled mails of the send window `deleteCampaign` releases per call, and the most a `limit`
/// of `deleteCampaign` and `cancelCampaign` may ask for (its default).
pub const RELEASE_CHUNK: usize = 50;

/// `limit` of `cancelCampaign` and `deleteCampaign`: the writes of one call, a whole number from 1
/// to [`RELEASE_CHUNK`] (the default), so that a caller with little time left gets smaller steps.
pub(crate) fn limit_param(params: &Value) -> Result<usize, String> {
    match params.get("limit") {
        None | Some(Value::Null) => Ok(RELEASE_CHUNK),
        // a whole number, also written as one with a point (`5.0`)
        Some(v) => v
            .as_f64()
            .filter(|n| n.fract() == 0.0 && (1.0..=RELEASE_CHUNK as f64).contains(n))
            .map(|n| n as usize)
            .ok_or_else(|| {
                bad(
                    "limit",
                    "limit must be a whole number from 1 to 50",
                    "leave it out for 50",
                )
            }),
    }
}

/// `deleteCampaign {mailbox, campaign}`: deletes the campaign of the mailing from the mailbox once
/// no open mail of it is left. First it releases the cancelled mails of the campaign that were in
/// the send window when they were cancelled: they stay protected while the sending drone may still
/// hold them, and nothing else ends that. As the carrier it writes them `inWindow: false`, at most
/// `limit` per call (a whole number from 1 to 50, default 50, else `mail.bad_params`), expecting
/// the versions it read; a mail the drone holds (its lock, `lock.held`) or
/// reports meanwhile (`version.changed`) fails the call, and the caller calls again later. With
/// more left it answers `{deleted: false, released, more: true}`: call again. Released, they are
/// ordinary cancelled mails that whoever may delete mails there deletes.
///
/// Then it counts the open mails: every mail of the campaign that is neither frozen nor
/// cancelled (nor withdrawn, its send log says), sent ones too (they may still get reports); while
/// any is left the call is refused
/// with `mail.campaign_in_use`, naming how many (`open`, counted up to 100, `more` when there are
/// more; `sent` of them sent, `failed` of them failed (delete them, or send them again), `until`
/// the end of their last waiting period, `null` while sent mails freeze at once). Frozen mails do
/// not hold it (their link ended when they froze), cancelled ones
/// neither: they let go of it (below). Who may: as for `pauseCampaign`, and the mailing
/// module's carrier (`create@mail:CampaignWrite` at the mailbox's room). Without a campaign
/// it answers `{deleted: false}`; else `{deleted: true, campaign, released, unlinked}`.
///
/// A delete keeps the links (kernel 0.13.0-beta.1), and a live mail that still points to the
/// campaign refuses it (`object.referenced`): the mails not frozen yet that point to it (cancelled
/// or withdrawn) let go of it in the same order (`unlinked`); with more than `limit` of them a call
/// unlinks those it found and answers `{deleted: false, released, unlinked, more: true}`: call
/// again (a call looks through at most 10 pages of `limit` mails, and no further page once half
/// of its time budget of 4 s is spent; where it stopped is kept at the campaign,
/// `unlinkAfter`, and the next call and the probe go on from there). The mails let go of the
/// campaign in the order before its delete; the delete's hook `releaseReferences` releases a mail
/// linked meanwhile. Mails deleted already (also by the caller earlier in the same order) need no
/// unlink. A
/// reference of another module to the campaign still refuses the delete with the kernel's
/// `object.referenced`.
///
/// With `probe: true` it only looks: nothing is released or deleted, and the state of the campaign
/// is no error. Answers `{probe: true, campaign, mailing, mailbox, releasable, open, sent, failed,
/// more, until, unlinkable, unlinkMore, deletable}`: `unlinkable` the mails still pointing to the
/// campaign a call would unlink (up to `limit`), `unlinkMore` whether more are left beyond
/// what a call looks through from where the last call stopped (it then unlinks and does not delete
/// yet); `releasable` the cancelled mails a call would release (counted up to
/// 100), `open`, `sent`, `failed`, `more` and `until` as in `mail.campaign_in_use` (`open` counted
/// up to 100, `more` when there are more), `deletable` whether a call would delete the campaign
/// now (nothing to release, nothing open, nothing beyond the counts, at most one page to unlink).
/// Without a
/// campaign `campaign` is null and `deletable` false; a probe that may delete adds `allowed: true`.
/// Parameters and rights are checked as for a call; the refusals `mail.not_a_mailbox`,
/// `mail.not_sender` and `mail.not_campaign_dispatcher` come back as data, `{probe: true, allowed:
/// false, reason, mailing, mailbox, hint?}` (`reason` the error id, `hint` when the refusal gives
/// one), since a failed module call aborts the whole request of a module that probes. Every other
/// error (a parameter error, a kernel or host failure) fails the probe as it fails a call.
pub fn delete_campaign(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let probe = match params.get("probe") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(bad(
                "probe",
                "probe must be true or false",
                "give probe: true to only look",
            ));
        }
    };
    if !probe {
        return delete_or_probe(host, params, false);
    }
    match delete_or_probe(host, params, true) {
        Ok(mut out) => {
            out["allowed"] = json!(true);
            Ok(out)
        }
        Err(e) => refused_probe(params, e),
    }
}

/// The refusals a probe answers as data: the caller may not use the mailbox, may not queue mails
/// in it, or may not steer the mailing's campaign. Every other error (parameters, kernel or host
/// failures) stays an error.
const PROBE_REFUSALS: [&str; 3] = [
    "mail.not_a_mailbox",
    "mail.not_sender",
    "mail.not_campaign_dispatcher",
];

/// A refused probe as data; any error that is no refusal of [`PROBE_REFUSALS`] stays an error.
fn refused_probe(params: &Value, e: String) -> Result<Value, String> {
    let Ok(v) = serde_json::from_str::<Value>(&e) else {
        return Err(e);
    };
    let Some(reason) = v
        .get("error_id")
        .and_then(Value::as_str)
        .filter(|id| PROBE_REFUSALS.contains(id))
    else {
        return Err(e);
    };
    // the ids as the call reads them (trimmed), as an allowed probe names them
    let mut out = json!({
        "probe": true, "allowed": false, "reason": reason,
        "mailing": str_param(params, "campaign"), "mailbox": str_param(params, "mailbox"),
    });
    if let Some(h) = v
        .get("hint")
        .or_else(|| v.get("params").and_then(|p| p.get("hint")))
        .filter(|h| h.is_string())
    {
        out["hint"] = h.clone();
    }
    Ok(out)
}

fn delete_or_probe(host: &dyn Host, params: &Value, probe: bool) -> Result<Value, String> {
    let limit = limit_param(params)?;
    let budget = crate::work::Budget::start(host);
    let (mb, _, room, mailing) = call_params(host, params)?;
    // the mailing module's carrier deletes the campaigns of the mailings it retires
    if !campaign_writer(host, &room, &mailing)? {
        may_steer(host, is_dispatcher(host, &mailing)?, &mailing, &room)?;
    }
    let Some(c) = find_campaign(host, &mailing, &mb)? else {
        if probe {
            return Ok(
                json!({ "probe": true, "campaign": null, "mailing": mailing, "mailbox": mb, "releasable": 0, "open": 0, "sent": 0, "failed": 0, "more": false, "until": null, "unlinkable": 0, "unlinkMore": false, "deletable": false }),
            );
        }
        return Ok(
            json!({ "deleted": false, "campaign": null, "mailing": mailing, "mailbox": mb }),
        );
    };
    if probe {
        let releasable = crate::import::items(&host.query_as_system(
            MAIL,
            &json!({ "where": window_cancelled_where(&mailing, &mb), "limit": OPEN_READ }),
        )?)
        .0
        .len();
        let o = open_mails(host, &mailing, &mb)?;
        // the mails still pointing to the campaign: a call unlinks up to `limit` with the delete
        let (unlinks, unlink_next) = holding_mails(
            host,
            &mailing,
            &mb,
            &c.id,
            c.unlink_after.clone(),
            limit,
            &budget,
        )?;
        let unlink_more = unlink_next.is_some();
        return Ok(json!({
            "probe": true, "campaign": c.id, "mailing": mailing, "mailbox": mb,
            "releasable": releasable, "open": o.open, "sent": o.sent, "failed": o.failed,
            "more": o.more, "until": null, "unlinkable": unlinks.len(), "unlinkMore": unlink_more,
            "deletable": releasable == 0 && o.open == 0 && !o.more && !unlink_more,
        }));
    }
    // the mailbox's version is read before the count: a `sendRendered` that queues into the
    // campaign after the count changes it, and the delete then fails with `version.changed`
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
    // the cancelled mails of the window first: they no longer count as open, and once released
    // they can be deleted
    let (released, more) = release_cancelled(host, &mailing, &mb, limit)?;
    if more {
        return Ok(
            json!({ "deleted": false, "campaign": c.id, "mailing": mailing, "mailbox": mb, "released": released, "more": true }),
        );
    }
    let o = open_mails(host, &mailing, &mb)?;
    let (open, sent, failed, more) = (o.open, o.sent, o.failed, o.more);
    if open > 0 {
        // `until`: the end of the last waiting period of the sent ones; sent mails freeze at once
        // today, so there is none to name yet
        return Err(error(
            "mail.campaign_in_use",
            "open mails of the campaign still point to it",
            json!({ "campaign": c.id, "mailing": mailing, "mailbox": mb, "open": open, "sent": sent, "failed": failed, "until": null, "more": more,
                "hint": "cancel the campaign or delete the mails not sent, or wait until the sent ones are frozen, then call again" }),
        ));
    }
    // a delete keeps the links, and a live mail that still points to the campaign (a cancelled
    // or withdrawn one) refuses it: those mails let go of it first, at most `limit` per call (more
    // left: call again)
    let (unlinks, next) = holding_mails(
        host,
        &mailing,
        &mb,
        &c.id,
        c.unlink_after.clone(),
        limit,
        &budget,
    )?;
    if let Some(next) = next {
        // where the next call goes on is kept at the campaign, not handed to the caller (a mail
        // id the caller may not read)
        let n = unlinks.len();
        let mut ops = unlinks;
        ops.push(
            json!({ "op": "update", "id": c.id, "types": { CAMPAIGN: { "unlinkAfter": next } } }),
        );
        let mut expect = Map::new();
        if let Some(v) = c.version {
            expect.insert(c.id.clone(), json!(v));
        }
        host.order_as_system(&json!({ "ops": ops, "expectVersions": expect }))?;
        return Ok(
            json!({ "deleted": false, "campaign": c.id, "mailing": mailing, "mailbox": mb, "released": released, "unlinked": n, "more": true }),
        );
    }
    let unlinked = unlinks.len();
    let mut expect = Map::new();
    expect.insert(mb.clone(), json!(version));
    if let Some(v) = c.version {
        expect.insert(c.id.clone(), json!(v));
    }
    // the mails let go of the campaign before it is deleted: the delete runs the hook
    // `releaseReferences` at once, which would release them itself (an unlink after it finds no
    // reference left and fails the order); the hook still releases a mail linked meanwhile
    let mut ops = unlinks;
    ops.push(json!({ "op": "delete", "id": c.id }));
    ops.push(json!({ "op": "update", "id": mb, "types": { MAILBOX: { "queueSeq": seq + 1 } } }));
    host.order_as_system(&json!({ "ops": ops, "expectVersions": expect }))?;
    Ok(
        json!({ "deleted": true, "campaign": c.id, "mailing": mailing, "mailbox": mb, "released": released, "unlinked": unlinked }),
    )
}

/// Pages of mails `deleteCampaign` looks through per call for mails still pointing to the
/// campaign (of `limit` each, `RELEASE_CHUNK` by default).
pub const HOLD_PAGES: usize = 10;

/// The unlinks of the mails of a campaign not frozen yet that still point to it (cancelled or
/// withdrawn ones, once no open one is left), read as the carrier: page after page from `after`
/// (where the previous call stopped, `unlinkAfter` of the campaign), pages of `limit`, until
/// `limit` unlinks are found, `HOLD_PAGES` pages are read or half of the call's `budget` is spent
/// (after a page, so that one page is always read); and where to go on (`None` when every mail
/// was looked at). Mails that let go
/// of the campaign already stay in the query (it cannot ask for the reference), so the cursor,
/// not the query, moves on. A mail the carrier no longer reads (deleted, also earlier in the
/// same order) needs none: a deleted object holds no reference that counts.
fn holding_mails(
    host: &dyn Host,
    mailing: &str,
    mb: &str,
    campaign: &str,
    after: Option<String>,
    limit: usize,
    budget: &crate::work::Budget,
) -> Result<(Vec<Value>, Option<String>), String> {
    let w = format!("campaign = '{mailing}' and queueMailbox = '{mb}' and _frozen = false");
    let mut ops = vec![];
    let mut cursor = after;
    for _ in 0..HOLD_PAGES {
        // never more than `limit` unlinks a call: the page shrinks by those found
        let mut q = json!({ "where": w, "limit": limit - ops.len() });
        if let Some(a) = &cursor {
            q["after"] = json!(a);
        }
        let (items, next) = crate::import::items(&host.query_as_system(MAIL, &q)?);
        for i in &items {
            let Some(id) = i.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Ok(v) = host.get_as_system(id) else {
                continue;
            };
            if v.get("deleted").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            if crate::freeze::refs(&v, "campaignRef")
                .iter()
                .any(|r| r == campaign)
            {
                ops.push(json!({ "op": "unlink", "id": id, "end": "campaignRef", "reference": LINK_CAMPAIGN, "target": campaign }));
            }
        }
        match next {
            // a cursor that does not move on ends the walk
            Some(n) if cursor.as_deref() != Some(n.as_str()) => cursor = Some(n),
            _ => return Ok((ops, None)),
        }
        if ops.len() >= limit || budget.half_spent(host) {
            break;
        }
    }
    Ok((ops, cursor))
}

/// The open mails of a campaign `deleteCampaign` counts (up to `OPEN_READ`).
struct OpenMails {
    open: usize,
    sent: usize,
    failed: usize,
    more: bool,
}

/// Every mail of the campaign that is neither frozen nor cancelled nor withdrawn, counted.
fn open_mails(host: &dyn Host, mailing: &str, mb: &str) -> Result<OpenMails, String> {
    let w = format!(
        "campaign = '{mailing}' and queueMailbox = '{mb}' and _frozen = false and (sendStatus.empty() or sendStatus != 'cancelled') and not(outcome = 'withdrawn')"
    );
    let page = host.query_as_system(MAIL, &json!({ "where": w, "limit": OPEN_READ }))?;
    let items = page
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let open = items.len();
    // by `sendStatus` of earlier versions, or by the outcome in the send log
    let with_status = |s: &str| {
        items
            .iter()
            .filter(|i| {
                part(i, MAIL)
                    .or_else(|| i.get("attributes").and_then(Value::as_object))
                    .and_then(|a| a.get("sendStatus"))
                    .and_then(Value::as_str)
                    == Some(s)
                    || crate::order::outcome(i).as_deref() == Some(s)
            })
            .count()
    };
    let (sent, failed) = (with_status("sent"), with_status("failed"));
    let more = page.get("next").and_then(Value::as_str).is_some();
    Ok(OpenMails {
        open,
        sent,
        failed,
        more,
    })
}

/// The cancelled mails of a campaign still counted in the send window (`inWindow` true, or
/// missing for mails queued before the window).
fn window_cancelled_where(mailing: &str, mailbox: &str) -> String {
    format!(
        "campaign = '{mailing}' and queueMailbox = '{mailbox}' and sendStatus = 'cancelled' and (inWindow.empty() or inWindow = true) and _frozen = false"
    )
}

/// Releases up to `limit` cancelled mails of a campaign that are still counted in the send
/// window (`inWindow` true, or missing for mails queued before the window), as the carrier,
/// expecting the versions read. Returns how many, and whether more are left.
fn release_cancelled(
    host: &dyn Host,
    mailing: &str,
    mailbox: &str,
    limit: usize,
) -> Result<(usize, bool), String> {
    let w = window_cancelled_where(mailing, mailbox);
    let page = host.query_as_system(MAIL, &json!({ "where": w, "limit": limit }))?;
    let more = page.get("next").and_then(Value::as_str).is_some();
    let mut ops = Vec::new();
    let mut versions = Map::new();
    for i in page
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let Some(id) = i.get("id").and_then(Value::as_str) else {
            continue;
        };
        if let Some(v) = i.get("_version").and_then(Value::as_i64) {
            versions.insert(id.to_string(), json!(v));
        }
        ops.push(json!({ "op": "update", "id": id, "types": { MAIL: { "inWindow": false } } }));
    }
    if ops.is_empty() {
        return Ok((0, false));
    }
    let n = ops.len();
    if versions.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    } else {
        host.order_as_system(&json!({ "ops": ops, "expectVersions": versions }))?;
    }
    Ok((n, more))
}

/// The operations that mark the campaign of a mailing from a mailbox `cancelled` (creating it when
/// there is none), with the version to expect; none when it is cancelled already.
pub(crate) fn cancel_ops(
    found: Option<&Campaign>,
    room: &str,
    mailing: &str,
    mailbox: &str,
) -> (Vec<Value>, Option<(String, i64)>) {
    match found {
        Some(c) if c.cancelled => (vec![], None),
        Some(c) => (
            vec![
                json!({ "op": "update", "id": c.id, "types": { CAMPAIGN: { "cancelled": true } } }),
            ],
            c.version.map(|v| (c.id.clone(), v)),
        ),
        None => (
            vec![create_op("campaign", room, mailing, mailbox, false, true)],
            None,
        ),
    }
}
