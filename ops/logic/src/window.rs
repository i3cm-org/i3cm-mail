//! The send window of a mailbox: of its queued mails at most `sendWindow` (default 10) are
//! `inWindow` and so stand in the filters of the sending drone; the others wait queued (`inWindow`
//! `false`) until a place is free. Every mail in the window occupies a place, also one that waits
//! for its `retryAfter`, except the mails of a paused or cancelled campaign (the drone is not
//! offered them; of at most ten such campaigns per fill, beyond that their mails count); the
//! window never holds more than `sendWindow` mails (a soft limit: the count is not locked, so
//! orders at the same moment may put a few more in, and after a campaign is resumed its mails in
//! the window count again, above `sendWindow` until enough of them are sent).
//!
//! A `retry` report takes the mail out of the window and puts it at the back of the queue
//! (`queuedAt` now). It may wait for its `retryAfter` inside the window ("parked") only while fewer
//! than half the window (at least one) is parked in that mailbox; otherwise it waits outside, and a
//! waiting mail whose `retryAfter` lies ahead is moved in only under the same rule. So an
//! unreachable domain rotates and holds at most half the places, and fresh mails still get in. With
//! a window of 1 the one place may be parked: that mailbox then waits up to the retry wait.
//!
//! The window is filled again (oldest waiting mails first) whenever something happens in the
//! mailbox: a mail is queued (`send`, `sendRendered`), the drone reports one (`sent`), a campaign
//! is cancelled or resumed (`cancelCampaign`, `resumeCampaign`), or the mailbox's `sendWindow` is written (hook `fillWindow`). A
//! place freed by deleting a mail is filled by the next of these in that mailbox.
//!
//! The kernel's queries are ordered by id, not by `queuedAt`, so the oldest waiting mails are found
//! by narrowing: one page of waiting mails gives a cut-off (the `n`-th oldest `queuedAt` in it), and
//! the mails queued before the cut-off are read again until they fit in one page. Ids are random,
//! so one page is a sample and each narrowing shrinks the rest by about the page size over the
//! number sought; reads stay bounded (pages of 100, at most four narrowings) however many mails
//! wait. The counts of the window and of its parked mails read no more than the window holds (the
//! count of the window again, leaving out the mails of campaigns found to hold back). One
//! fill moves at most ten mails in: every object read or written costs time in the operation.
//!
//! Waiting mails of a campaign move in only while its `mail:Campaign` is neither `paused` nor
//! `cancelled` and its mailing (read as the carrier) is `approved`: a paused or cancelled mailing
//! holds them back as well. A mailing the carrier cannot read
//! holds nothing back. Mails passed over (a stopped campaign, a parked mail beyond the cap)
//! are left out by a further query. One fill reads at most ten mailings; when they are used up,
//! new mails enter anyway, so stopped campaigns at the head of the queue never stall the mailbox.
//!
//! `queueMailbox` (the id of the mailbox, an attribute of the mail so that a query can pick the
//! mails of one mailbox) and `inWindow` are written only by the module, as its carrier. Mails
//! queued before the window existed have no `inWindow`: the filters count them as in the window,
//! so they are sent as before; they occupy no place, and once the drone reports on one it is
//! handled like any other.

use serde_json::{Map, Value, json};

use crate::import::part;
use crate::rendered::literal_ok;
use crate::{Host, MAIL, MAILBOX, error};

/// Places of a mailbox that names no `sendWindow`.
pub const DEFAULT_SEND_WINDOW: i64 = 10;
/// Waiting mails read per query when filling places. Every object read costs time in the
/// operation, so the page is small; narrowing finds the oldest ones anyway.
const WAITING_READ: usize = 100;
/// Narrowing rounds when more mails wait than one page holds.
const NARROW_ROUNDS: usize = 4;
/// Oldest waiting mails looked at when filling places: the places to fill and some that may be
/// passed over (parked ones), at most half a page so that narrowing shrinks quickly.
const CANDIDATES_MAX: usize = WAITING_READ / 2;
/// Waiting mails moved into the window by one fill: every write costs time in the operation, so a
/// window enlarged by much fills over the following events in the mailbox.
pub const PROMOTE_MAX: usize = 10;

/// The window of a mailbox (its attributes).
pub fn size(mailbox: &Map<String, Value>) -> i64 {
    mailbox
        .get("sendWindow")
        .and_then(Value::as_i64)
        .filter(|w| (1..=1000).contains(w))
        .unwrap_or(DEFAULT_SEND_WINDOW)
}

/// The window of a mailbox read as the carrier (the default when it cannot be read).
pub fn size_of(host: &dyn Host, mailbox: &str) -> i64 {
    host.get_as_system(mailbox)
        .ok()
        .and_then(|v| part(&v, MAILBOX).map(size))
        .unwrap_or(DEFAULT_SEND_WINDOW)
}

/// Ids of at most `max` mails of a query as the carrier, page by page (the kernel has no count:
/// every mail read costs time, so a count reads no more than it needs).
fn ids_upto(host: &dyn Host, where_: &str, max: usize) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    while out.len() < max {
        let mut filter = json!({ "where": where_, "limit": (max - out.len()).min(500) });
        if let Some(a) = &after {
            filter["after"] = json!(a);
        }
        let page = host.query_as_system(MAIL, &filter)?;
        for i in page
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if let Some(id) = i.get("id").and_then(Value::as_str) {
                out.push(id.to_string());
            }
        }
        match page.get("next").and_then(Value::as_str) {
            Some(n) => after = Some(n.to_string()),
            None => break,
        }
    }
    Ok(out)
}

fn mailbox_literal(mailbox: &str) -> Result<&str, String> {
    if literal_ok(mailbox) {
        Ok(mailbox)
    } else {
        Err(error(
            "mail.bad_params",
            "the mailbox id cannot be used in a query",
            json!({ "mailbox": mailbox, "hint": "report this to the operator of the instance" }),
        ))
    }
}

/// The mails in the window of a mailbox now, at most `max`, with their campaign (empty when none);
/// the mails of the `skip` campaigns are left out by the query.
fn in_window(
    host: &dyn Host,
    mailbox: &str,
    skip: &[String],
    max: usize,
) -> Result<Vec<(String, String)>, String> {
    let mb = mailbox_literal(mailbox)?;
    let mut where_ = format!("sendStatus = 'queued' and inWindow = true and queueMailbox = '{mb}'");
    let skip: Vec<String> = skip
        .iter()
        .filter(|c| literal_ok(c))
        .map(|c| format!("campaign != '{c}'"))
        .collect();
    if !skip.is_empty() {
        where_.push_str(&format!(
            " and (campaign.empty() or ({}))",
            skip.join(" and ")
        ));
    }
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    while out.len() < max {
        let mut filter = json!({ "where": where_, "limit": (max - out.len()).min(500) });
        if let Some(a) = &after {
            filter["after"] = json!(a);
        }
        let page = host.query_as_system(MAIL, &filter)?;
        for i in page
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if let Some(id) = i.get("id").and_then(Value::as_str) {
                let campaign = part(&i, MAIL)
                    .or_else(|| i.get("attributes").and_then(Value::as_object))
                    .and_then(|a| a.get("campaign"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                out.push((id.to_string(), campaign));
            }
        }
        match page.get("next").and_then(Value::as_str) {
            Some(n) => after = Some(n.to_string()),
            None => break,
        }
    }
    Ok(out)
}

/// How many places of the window are taken: the mails in it, without the `leaving` ones and
/// without those of a campaign that holds them back (paused or cancelled: they are not offered to
/// the drone, so they take no place). Counted in steps: a page of the window (its size plus the
/// leaving mails) names the campaigns of its mails, which are looked up; when one is found to hold
/// back, the window is read again with its mails left out by the query, so that they hide no
/// others, until a page brings no new held-back campaign. At most `CAMPAIGN_READS` campaigns are
/// looked up per fill: the mails of further ones count, and so do those of a campaign whose lookup
/// fails. After a campaign is resumed its mails take places again, so the window may hold more
/// than `sendWindow` mails for a while; no new mail enters until it is below again.
fn used_places(
    host: &dyn Host,
    mailbox: &str,
    wsize: usize,
    leaving: &[&str],
) -> Result<usize, String> {
    // campaigns found to hold back (left out of the next page) and those found not to
    let mut held: Vec<String> = Vec::new();
    let mut running: Vec<String> = Vec::new();
    // every page but the last learns a campaign: at most `CAMPAIGN_READS` + 1 pages
    loop {
        let mut used = 0;
        let mut learned = false;
        for (id, campaign) in in_window(host, mailbox, &held, wsize + leaving.len())? {
            if leaving.contains(&id.as_str()) {
                continue;
            }
            if held.contains(&campaign) {
                continue;
            }
            if !campaign.is_empty()
                && !running.contains(&campaign)
                && held.len() + running.len() < CAMPAIGN_READS
                && literal_ok(&campaign)
            {
                if crate::campaign::holds_back(host, &campaign, mailbox).unwrap_or(false) {
                    held.push(campaign);
                    learned = true;
                    continue;
                }
                running.push(campaign);
            }
            used += 1;
        }
        if !learned {
            return Ok(used);
        }
    }
}

/// A waiting mail: `queuedAt`, id, `retryAfter` and `campaign` (empty when missing).
type Waiting = (String, String, String, String);

/// One page of a query, without the `leaving` mails, oldest first; and whether it is all.
fn waiting_page(
    host: &dyn Host,
    where_: &str,
    leaving: &[&str],
) -> Result<(Vec<Waiting>, bool), String> {
    let page = host.query_as_system(MAIL, &json!({ "where": where_, "limit": WAITING_READ }))?;
    let all = page.get("next").and_then(Value::as_str).is_none();
    let mut out: Vec<Waiting> = page
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|i| {
            let id = i.get("id").and_then(Value::as_str)?;
            let a = part(i, MAIL).or_else(|| i.get("attributes").and_then(Value::as_object));
            let s = |k: &str| {
                a.and_then(|a| a.get(k))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            Some((
                s("queuedAt"),
                id.to_string(),
                s("retryAfter"),
                s("campaign"),
            ))
        })
        .filter(|w| !leaving.contains(&w.1.as_str()))
        .collect();
    out.sort();
    Ok((out, all))
}

/// The `n` oldest waiting mails of a mailbox by `queuedAt` (ties in any order), and whether more
/// may wait. Mails of the `skip` campaigns are left out by the query (a large stopped campaign is
/// not read), and with `due_only` the mails whose `retryAfter` lies ahead.
pub fn oldest_waiting(
    host: &dyn Host,
    mailbox: &str,
    n: usize,
    leaving: &[&str],
    skip: &[String],
    due_only: bool,
) -> Result<(Vec<Waiting>, bool), String> {
    let mb = mailbox_literal(mailbox)?;
    let mut base = format!("sendStatus = 'queued' and inWindow = false and queueMailbox = '{mb}'");
    let skip: Vec<String> = skip
        .iter()
        .filter(|c| literal_ok(c))
        .map(|c| format!("campaign != '{c}'"))
        .collect();
    if !skip.is_empty() {
        base.push_str(&format!(
            " and (campaign.empty() or ({}))",
            skip.join(" and ")
        ));
    }
    if due_only {
        base.push_str(" and (retryAfter.empty() or retryAfter <= now())");
    }
    let (mut best, mut all) = waiting_page(host, &base, leaving)?;
    let first_all = all;
    // more than one page waits: everything older than the n-th oldest seen must be read
    let mut rounds = 0;
    while !all && n > 0 && !best.is_empty() && rounds < NARROW_ROUNDS {
        rounds += 1;
        let cut = best[n.min(best.len()) - 1].0.clone();
        if cut.is_empty() || !literal_ok(&cut) {
            break;
        }
        let (older, complete) =
            waiting_page(host, &format!("{base} and queuedAt < '{cut}'"), leaving)?;
        if complete {
            // all mails older than the cut-off, and the ties at it from the page before
            let ties: Vec<_> = best.into_iter().filter(|w| w.0 == cut).collect();
            best = older.into_iter().chain(ties).collect();
            all = true;
        } else {
            best = older;
        }
    }
    // after a narrowing the mails newer than the cut-off still wait
    let more = !first_all || best.len() > n;
    Ok((best.into_iter().take(n).collect(), more))
}

/// How many mails of a mailbox may wait for their `retryAfter` inside the window: half of it, at
/// least one.
pub fn park_cap(window: i64) -> usize {
    usize::try_from(window / 2).unwrap_or(0).max(1)
}

/// Ids of the mails parked in the window of a mailbox (queued, in it, waiting for `retryAfter`),
/// at most `max`.
pub fn parked(host: &dyn Host, mailbox: &str, max: usize) -> Result<Vec<String>, String> {
    let mb = mailbox_literal(mailbox)?;
    ids_upto(
        host,
        &format!(
            "sendStatus = 'queued' and inWindow = true and queueMailbox = '{mb}' and retryAfter > now()"
        ),
        max,
    )
}

/// Whether the mails of a campaign (the id of its mailing) from a mailbox may move into the window.
/// Its `mail:Campaign` holds them back while it is `paused` or `cancelled`. Its mailing is read as
/// the carrier as well: a mailing read that is not `approved` (or an object without a mailing part)
/// holds its waiting mails back; a read that fails (no right, or no such object) does not, so a
/// carrier that cannot read mailings never stops the window.
pub(crate) fn campaign_moves_on(host: &dyn Host, campaign: &str, mailbox: &str) -> bool {
    // the campaign first: one that holds back (or cannot be read) needs no read of the mailing
    if crate::campaign::holds_back(host, campaign, mailbox).unwrap_or(true) {
        return false;
    }
    match host.get_as_system(campaign) {
        Ok(v) => {
            part(&v, crate::rendered::MAILING)
                .and_then(|a| a.get("status"))
                .and_then(Value::as_str)
                == Some("approved")
        }
        Err(_) => true,
    }
}

/// Mailings one fill reads to learn whether their campaigns move on. A pass that learns something
/// (a stopped campaign, or that parked mails are full) is followed by one that leaves those mails
/// out in the query; when the reads are used up, new mails still enter (nothing is known to wait
/// ahead of them that could move in).
const CAMPAIGN_READS: usize = 10;
/// Passes of one fill at most: every pass but the last learned a campaign or the parking cap.
const FILL_PASSES_MAX: usize = CAMPAIGN_READS + 2;

/// What filling the window gives: updates moving waiting mails in (to be written as the carrier),
/// how many of the mails entering the queue now get a place, and whether one more mail may park.
pub struct Fill {
    pub promoted: Vec<Value>,
    pub entering: usize,
    pub may_park: bool,
}

/// Fills the free places of a mailbox's window: first with the oldest waiting mails (one waiting
/// for its `retryAfter` only while fewer than `park_cap` are parked; none of `skip_campaign` or of
/// a campaign whose mailing is not `approved`; at most `PROMOTE_MAX`), then with `new` mails
/// entering the queue now (none while waiting mails that could move in stay ahead). `leaving` are mails of the order that no longer
/// occupy a place (a reported mail, the mail being queued again, cancelled mails), whatever the
/// store still says.
pub fn fill(
    host: &dyn Host,
    mailbox: &str,
    window: i64,
    leaving: &[&str],
    new: usize,
    skip_campaign: Option<&str>,
) -> Result<Fill, String> {
    let wsize = usize::try_from(window).unwrap_or(0);
    let used = used_places(host, mailbox, wsize, leaving)?;
    let mut free = wsize.saturating_sub(used);
    let cap = park_cap(window);
    let mut parked_now = parked(host, mailbox, cap + leaving.len())?
        .into_iter()
        .filter(|i| !leaving.contains(&i.as_str()))
        .count();
    let mut promoted = Vec::new();
    let mut cut = false;
    if free > 0 {
        let now = crate::send::stamp(host.now());
        let want = free.min(PROMOTE_MAX);
        // read more than the places to fill: parked ones may be passed over
        let n = (want + cap).min(CANDIDATES_MAX);
        let mut stopped: Vec<String> = skip_campaign.map(String::from).into_iter().collect();
        let mut moving: Vec<String> = Vec::new();
        let mut taken: Vec<String> = leaving.iter().map(|l| l.to_string()).collect();
        let mut due_only = parked_now >= cap;
        let mut more = false;
        let mut reads = 0;
        let mut out_of_reads = false;
        let mut left_over = false;
        for _ in 0..FILL_PASSES_MAX {
            let skip: Vec<&str> = taken.iter().map(String::as_str).collect();
            let (candidates, m) = oldest_waiting(host, mailbox, n, &skip, &stopped, due_only)?;
            more = m;
            let mut learned = false;
            let count = candidates.len();
            for (i, (_, id, retry_after, campaign)) in candidates.into_iter().enumerate() {
                if promoted.len() == want {
                    left_over = i < count;
                    break;
                }
                if !campaign.is_empty() && !moving.contains(&campaign) {
                    if stopped.contains(&campaign) {
                        continue;
                    }
                    if reads == CAMPAIGN_READS {
                        // not known whether it may move: it stays for a later fill
                        out_of_reads = true;
                        continue;
                    }
                    reads += 1;
                    if !campaign_moves_on(host, &campaign, mailbox) {
                        stopped.push(campaign);
                        learned = true;
                        continue;
                    }
                    moving.push(campaign);
                }
                if !retry_after.is_empty() && retry_after > now {
                    if parked_now >= cap {
                        learned |= !due_only;
                        due_only = true;
                        continue;
                    }
                    parked_now += 1;
                }
                promoted.push(
                    json!({ "op": "update", "id": id, "types": { MAIL: { "inWindow": true } } }),
                );
                taken.push(id);
            }
            if promoted.len() == want || !more || !learned || out_of_reads {
                break;
            }
        }
        // waiting mails stay ahead of new ones: the promotions stopped at the most one fill moves
        // while more wait, or mails that could move in may wait beyond the ones read (unless the
        // reads of mailings ran out: then nothing known waits ahead, and new mails enter)
        cut = (promoted.len() == want && free > want && (more || left_over))
            || (promoted.len() < want && more && !out_of_reads);
        free -= promoted.len();
    }
    let entering = if cut { 0 } else { free.min(new) };
    Ok(Fill {
        promoted,
        entering,
        may_park: parked_now < cap,
    })
}

/// A mail of `mailbox` that has just entered the queue: waiting mails first, then it, take the
/// free places; a mail of a campaign (the id of its mailing) that does not move on waits outside.
/// Writes `inWindow` and `queueMailbox` (and the promotions) as the carrier; returns whether it is
/// in.
pub fn enter(
    host: &dyn Host,
    mail: &str,
    mailbox: &str,
    campaign: Option<&str>,
) -> Result<bool, String> {
    let f = fill(host, mailbox, size_of(host, mailbox), &[mail], 1, None)?;
    let inside = f.entering == 1 && campaign.is_none_or(|c| campaign_moves_on(host, c, mailbox));
    let mut ops = f.promoted;
    ops.push(json!({ "op": "update", "id": mail, "types": { MAIL: { "inWindow": inside, "queueMailbox": mailbox } } }));
    host.order_as_system(&Value::Array(ops))?;
    Ok(inside)
}

/// `fillWindow` (hook): after an update of a mailbox that writes `sendWindow`, its window is
/// filled again.
pub fn fill_window(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let writes = params
        .get("op")
        .and_then(|o| o.get("types"))
        .and_then(|t| t.get(MAILBOX))
        .is_some_and(|m| m.get("sendWindow").is_some());
    let Some(mb) = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|m| writes && literal_ok(m))
    else {
        return Ok(json!({}));
    };
    let f = fill(host, mb, size_of(host, mb), &[], 0, None)?;
    if !f.promoted.is_empty() {
        host.order_as_system(&Value::Array(f.promoted))?;
    }
    Ok(json!({}))
}
