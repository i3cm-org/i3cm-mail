//! The send window of a mailbox: of its queued mails at most `sendWindow` (default 10) occupy the
//! window and so stand in the filters of the sending drone; the others wait queued (`inWindow`
//! `false`) until a place is free. A mail waiting after a `retry` keeps `inWindow` (it stays in the
//! filters and waits for `retryAfter` as before) but occupies no place while it waits. One mailbox
//! with thousands of queued mails thus cannot fill the drone's work list.
//!
//! The window is filled again (oldest waiting mails first) whenever something happens in the
//! mailbox: a mail is queued (`send`, `sendRendered`), the drone reports one (`sent`), the
//! mailbox's `sendWindow` changes, or a mail of the window is deleted (hook `fillWindow`). So any
//! sending in the mailbox also repairs a window that was left short. It is a soft limit: the count
//! is not locked, so concurrent orders may put a few more mails into the window than it holds, and
//! a mail whose retry wait ends occupies its place again even when the window was filled meanwhile.
//!
//! "Oldest" is approximate: the kernel's queries are ordered by id, so the module reads one page
//! (500) of waiting mails and takes the oldest of them by `queuedAt`; reads stay bounded however
//! many mails wait. Ids grow with the time of creation, so this is the order of queueing as long as
//! mails are queued about when they are created (mailings, which make long queues, always are).
//!
//! `queueMailbox` (the id of the mailbox, an attribute of the mail so that a query can pick the
//! mails of one mailbox) and `inWindow` are written only by the module, as its carrier. Mails
//! queued before the window existed have no `inWindow`: the filters count them as in the window,
//! so they are sent as before; they do not occupy places, and once the drone reports on one it is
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
/// Waiting mails read when filling places: one page.
const WAITING_READ: usize = 500;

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

/// Ids of the mails occupying the window of a mailbox now: queued, in the window and not waiting
/// after a retry.
pub fn occupied(host: &dyn Host, mailbox: &str) -> Result<Vec<String>, String> {
    let mb = mailbox_literal(mailbox)?;
    let w = format!("sendStatus = 'queued' and inWindow = true and queueMailbox = '{mb}' and (retryAfter.empty() or retryAfter <= now())");
    Ok(query(host, &w, 500, COUNT_PAGES)?.into_iter().map(|(id, _)| id).collect())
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
    let mb = mailbox_literal(mailbox)?;
    let used = occupied(host, mailbox)?.into_iter().filter(|i| !leaving.contains(&i.as_str())).count() as i64;
    let mut free = usize::try_from((window - used).max(0)).unwrap_or(0);
    let mut promoted = Vec::new();
    if free > 0 {
        let w = format!("sendStatus = 'queued' and inWindow = false and queueMailbox = '{mb}'");
        let mut waiting: Vec<(String, String)> = query(host, &w, WAITING_READ, 1)?
            .into_iter()
            .filter(|(id, _)| !leaving.contains(&id.as_str()))
            .map(|(id, a)| (a.get("queuedAt").and_then(Value::as_str).unwrap_or_default().to_string(), id))
            .collect();
        waiting.sort();
        for (_, id) in waiting.into_iter().take(free) {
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

/// `fillWindow` (hook): after an update of a mailbox that writes `sendWindow`, and when a mail
/// leaves the filter `needsSend` by being deleted, the window of that mailbox is filled again.
pub fn fill_window(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mailbox = if params.get("filter").is_some() {
        if params.get("deleted").and_then(Value::as_bool) != Some(true) {
            return Ok(json!({}));
        }
        let old = params.get("old").cloned().unwrap_or(Value::Null);
        let from_attr = part(&old, MAIL).and_then(|a| a.get("queueMailbox")).and_then(Value::as_str).map(String::from);
        from_attr.or_else(|| old.get("references").and_then(|r| r.get("mailbox")).and_then(Value::as_array).and_then(|l| l.first()).and_then(Value::as_str).map(String::from))
    } else {
        let writes = params.get("op").and_then(|o| o.get("types")).and_then(|t| t.get(MAILBOX)).is_some_and(|m| m.get("sendWindow").is_some());
        if !writes {
            return Ok(json!({}));
        }
        params.get("id").and_then(Value::as_str).map(String::from)
    };
    let Some(mb) = mailbox else { return Ok(json!({})) };
    if !literal_ok(&mb) {
        return Ok(json!({}));
    }
    let f = fill(host, &mb, size_of(host, &mb), &[], 0)?;
    if !f.promoted.is_empty() {
        host.order_as_system(&Value::Array(f.promoted))?;
    }
    Ok(json!({}))
}
