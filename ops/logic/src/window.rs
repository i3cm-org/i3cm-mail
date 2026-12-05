//! The send window of a mailbox: of its queued mails at most `sendWindow` (default 10) are
//! `inWindow` and so stand in the filters of the sending drone; the others wait queued (`inWindow`
//! `false`) until a place is free. Every mail in the window occupies a place, also one that waits
//! for its `retryAfter`. A `retry` report takes the mail out of the window and puts it at the back
//! of the queue (`queuedAt` now), so an unreachable domain rotates instead of blocking, and the
//! window never holds more than `sendWindow` mails (a soft limit: the count is not locked, so
//! orders at the same moment may put a few more in). A mail moved in whose `retryAfter` lies ahead
//! waits in the filter `needsSend` until it is due.
//!
//! The window is filled again (oldest waiting mails first) whenever something happens in the
//! mailbox: a mail is queued (`send`, `sendRendered`), the drone reports one (`sent`), or the
//! mailbox's `sendWindow` is written (hook `fillWindow`). A place freed by deleting a mail is filled
//! by the next of these in that mailbox.
//!
//! The kernel's queries are ordered by id, not by `queuedAt`, so the oldest waiting mails are found
//! by narrowing: one page of waiting mails gives a cut-off (the `n`-th oldest `queuedAt` in it), and
//! the mails queued before the cut-off are read again until they fit in one page. Ids are random,
//! so one page is a sample and the first narrowing nearly always fits; reads stay bounded however
//! many mails wait.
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
/// Pages read when counting the occupied places (500 each): a window holds at most 1000, so three
/// pages show whether it is full also with some legacy or concurrent extra mails.
const COUNT_PAGES: usize = 3;
/// Waiting mails read per query when filling places: one page.
const WAITING_READ: usize = 500;
/// Narrowing rounds when more mails wait than one page holds.
const NARROW_ROUNDS: usize = 8;

/// The window of a mailbox (its attributes).
pub fn size(mailbox: &Map<String, Value>) -> i64 {
    mailbox.get("sendWindow").and_then(Value::as_i64).filter(|w| (1..=1000).contains(w)).unwrap_or(DEFAULT_SEND_WINDOW)
}

/// The window of a mailbox read as the carrier (the default when it cannot be read).
pub fn size_of(host: &dyn Host, mailbox: &str) -> i64 {
    host.get_as_system(mailbox).ok().and_then(|v| part(&v, MAILBOX).map(size)).unwrap_or(DEFAULT_SEND_WINDOW)
}

/// A mail of a query: its id and attributes.
type Found = (String, Map<String, Value>);

/// The mails of a query as the carrier, page by page.
fn query(host: &dyn Host, where_: &str, limit: usize, pages: usize) -> Result<Vec<Found>, String> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..pages {
        let mut filter = json!({ "where": where_, "limit": limit });
        if let Some(a) = &after {
            filter["after"] = json!(a);
        }
        let page = host.query_as_system(MAIL, &filter)?;
        for i in page.get("items").and_then(Value::as_array).cloned().unwrap_or_default() {
            let Some(id) = i.get("id").and_then(Value::as_str) else { continue };
            let attrs = part(&i, MAIL).cloned().or_else(|| i.get("attributes").and_then(Value::as_object).cloned()).unwrap_or_default();
            out.push((id.to_string(), attrs));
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
        Err(error("mail.bad_params", "the mailbox id cannot be used in a query", json!({ "mailbox": mailbox, "hint": "report this to the operator of the instance" })))
    }
}

/// Ids of the mails occupying the window of a mailbox now: queued and in the window.
pub fn occupied(host: &dyn Host, mailbox: &str) -> Result<Vec<String>, String> {
    let mb = mailbox_literal(mailbox)?;
    let w = format!("sendStatus = 'queued' and inWindow = true and queueMailbox = '{mb}'");
    Ok(query(host, &w, 500, COUNT_PAGES)?.into_iter().map(|(id, _)| id).collect())
}

/// One page of a query as `(queuedAt, id)` without the `leaving` mails, and whether it is all.
fn waiting_page(host: &dyn Host, where_: &str, leaving: &[&str]) -> Result<(Vec<(String, String)>, bool), String> {
    let page = host.query_as_system(MAIL, &json!({ "where": where_, "limit": WAITING_READ }))?;
    let all = page.get("next").and_then(Value::as_str).is_none();
    let mut out: Vec<(String, String)> = page
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|i| {
            let id = i.get("id").and_then(Value::as_str)?;
            let a = part(i, MAIL).or_else(|| i.get("attributes").and_then(Value::as_object));
            Some((a.and_then(|a| a.get("queuedAt")).and_then(Value::as_str).unwrap_or_default().to_string(), id.to_string()))
        })
        .filter(|(_, id)| !leaving.contains(&id.as_str()))
        .collect();
    out.sort();
    Ok((out, all))
}

/// The `n` oldest waiting mails of a mailbox by `queuedAt` (ties in any order).
pub fn oldest_waiting(host: &dyn Host, mailbox: &str, n: usize, leaving: &[&str]) -> Result<Vec<String>, String> {
    let mb = mailbox_literal(mailbox)?;
    let base = format!("sendStatus = 'queued' and inWindow = false and queueMailbox = '{mb}'");
    let (mut best, mut all) = waiting_page(host, &base, leaving)?;
    // more than one page waits: everything older than the n-th oldest seen must be read
    let mut rounds = 0;
    while !all && n > 0 && !best.is_empty() && rounds < NARROW_ROUNDS {
        rounds += 1;
        let cut = best[n.min(best.len()) - 1].0.clone();
        if cut.is_empty() || !literal_ok(&cut) {
            break;
        }
        let (older, complete) = waiting_page(host, &format!("{base} and queuedAt < '{cut}'"), leaving)?;
        if complete {
            // all mails older than the cut-off, and the ties at it from the page before
            let ties: Vec<_> = best.into_iter().filter(|(t, _)| *t == cut).collect();
            best = older.into_iter().chain(ties).collect();
            all = true;
        } else {
            best = older;
        }
    }
    Ok(best.into_iter().take(n).map(|(_, id)| id).collect())
}

/// What filling the window gives: updates moving waiting mails in (to be written as the carrier),
/// and how many of the mails entering the queue now get a place.
pub struct Fill {
    pub promoted: Vec<Value>,
    pub entering: usize,
}

/// Fills the free places of a mailbox's window: first with the oldest waiting mails, then with
/// `new` mails entering the queue now. `leaving` are mails of the order that no longer occupy a
/// place (a reported mail, the mail being queued again), whatever the store still says.
pub fn fill(host: &dyn Host, mailbox: &str, window: i64, leaving: &[&str], new: usize) -> Result<Fill, String> {
    let used = occupied(host, mailbox)?.into_iter().filter(|i| !leaving.contains(&i.as_str())).count() as i64;
    let mut free = usize::try_from((window - used).max(0)).unwrap_or(0);
    let mut promoted = Vec::new();
    if free > 0 {
        for id in oldest_waiting(host, mailbox, free, leaving)? {
            promoted.push(json!({ "op": "update", "id": id, "types": { MAIL: { "inWindow": true } } }));
        }
        free -= promoted.len();
    }
    Ok(Fill { promoted, entering: free.min(new) })
}

/// A mail of `mailbox` that has just entered the queue: waiting mails first, then it, take the
/// free places. Writes `inWindow` and `queueMailbox` (and the promotions) as the carrier; returns
/// whether it is in.
pub fn enter(host: &dyn Host, mail: &str, mailbox: &str) -> Result<bool, String> {
    let f = fill(host, mailbox, size_of(host, mailbox), &[mail], 1)?;
    let inside = f.entering == 1;
    let mut ops = f.promoted;
    ops.push(json!({ "op": "update", "id": mail, "types": { MAIL: { "inWindow": inside, "queueMailbox": mailbox } } }));
    host.order_as_system(&Value::Array(ops))?;
    Ok(inside)
}

/// `fillWindow` (hook): after an update of a mailbox that writes `sendWindow`, its window is
/// filled again.
pub fn fill_window(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let writes = params.get("op").and_then(|o| o.get("types")).and_then(|t| t.get(MAILBOX)).is_some_and(|m| m.get("sendWindow").is_some());
    let Some(mb) = params.get("id").and_then(Value::as_str).filter(|m| writes && literal_ok(m)) else {
        return Ok(json!({}));
    };
    let f = fill(host, mb, size_of(host, mb), &[], 0)?;
    if !f.promoted.is_empty() {
        host.order_as_system(&Value::Array(f.promoted))?;
    }
    Ok(json!({}))
}
