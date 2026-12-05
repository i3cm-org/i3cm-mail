//! The send window of a mailbox: of its queued mails at most `sendWindow` (default 10) are
//! `inWindow` and so in the filters of the sending drone; the others wait queued until a report of
//! the drone (`sent`) frees a place, oldest first by `queuedAt`. One mailbox with thousands of
//! queued mails thus cannot fill the drone's work list. `queueMailbox` (the id of the mailbox, an
//! attribute of the mail so that a query can pick the mails of one mailbox) and `inWindow` are
//! written only by the module, as its carrier.
//!
//! Mails queued before the window existed have no `inWindow`: the filters count them as in the
//! window, so they are sent as before; they do not count against the window, and once the drone
//! reports on one it is handled like any other.

use serde_json::{Map, Value, json};

use crate::rendered::literal_ok;
use crate::{Host, MAIL, error};

/// Places of a mailbox that names no `sendWindow`.
pub const DEFAULT_SEND_WINDOW: i64 = 10;
/// Pages read when looking for waiting mails (500 each).
const MAX_PAGES: usize = 40;

/// The window of a mailbox (its attributes).
pub fn size(mailbox: &Map<String, Value>) -> i64 {
    mailbox.get("sendWindow").and_then(Value::as_i64).filter(|w| (1..=1000).contains(w)).unwrap_or(DEFAULT_SEND_WINDOW)
}

/// A mail of a query: its id and attributes.
type Found = (String, Map<String, Value>);

/// Every mail of a query as the carrier, page by page: `(id, attributes)`.
fn query_all(host: &dyn Host, where_: &str, pages: usize) -> Result<Vec<Found>, String> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..pages {
        let mut filter = json!({ "where": where_, "limit": 500 });
        if let Some(a) = &after {
            filter["after"] = json!(a);
        }
        let page = host.query_as_system(MAIL, &filter)?;
        let items = page.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        for i in items {
            let Some(id) = i.get("id").and_then(Value::as_str) else { continue };
            let attrs = crate::import::part(&i, MAIL).cloned().or_else(|| i.get("attributes").and_then(Value::as_object).cloned()).unwrap_or_default();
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

/// Ids of the mails of a mailbox that are queued and in its window now, read as the carrier.
pub fn in_window(host: &dyn Host, mailbox: &str) -> Result<Vec<String>, String> {
    let mb = mailbox_literal(mailbox)?;
    let w = format!("sendStatus = 'queued' and inWindow = true and queueMailbox = '{mb}'");
    // a window holds at most 1000: two pages show whether it is full
    Ok(query_all(host, &w, 3)?.into_iter().map(|(id, _)| id).collect())
}

/// How many of `n` mails entering the queue now get a place in the window (the first ones).
pub fn places(host: &dyn Host, mailbox: &str, window: i64, n: usize) -> Result<usize, String> {
    let used = in_window(host, mailbox)?.len() as i64;
    Ok(usize::try_from((window - used).max(0)).unwrap_or(0).min(n))
}

/// After a report on `reported` (which leaves the window in the same order): the oldest waiting
/// mails of the mailbox, by `queuedAt`, take the free places. `candidate` is the reported mail
/// itself with its `queuedAt` when it stays queued (a `retry`): it waits like the others. Returns
/// the update operations (to be written as the carrier).
pub fn promote(host: &dyn Host, mailbox: &str, window: i64, reported: &str, candidate: Option<(String, String)>) -> Result<Vec<Value>, String> {
    let mb = mailbox_literal(mailbox)?;
    let used = in_window(host, mailbox)?.into_iter().filter(|i| i != reported).count() as i64;
    let free = usize::try_from((window - used).max(0)).unwrap_or(0);
    if free == 0 {
        return Ok(Vec::new());
    }
    let w = format!("sendStatus = 'queued' and inWindow = false and queueMailbox = '{mb}'");
    let mut waiting: Vec<(String, String)> = query_all(host, &w, MAX_PAGES)?
        .into_iter()
        .filter(|(id, _)| id != reported)
        .map(|(id, a)| (a.get("queuedAt").and_then(Value::as_str).unwrap_or_default().to_string(), id))
        .collect();
    if let Some((id, at)) = candidate {
        waiting.push((at, id));
    }
    waiting.sort();
    Ok(waiting.into_iter().take(free).map(|(_, id)| json!({ "op": "update", "id": id, "types": { MAIL: { "inWindow": true } } })).collect())
}

/// The window of a mailbox read as the carrier (the default when it cannot be read).
pub fn size_of(host: &dyn Host, mailbox: &str) -> i64 {
    host.get_as_system(mailbox).ok().and_then(|v| crate::import::part(&v, crate::MAILBOX).map(size)).unwrap_or(DEFAULT_SEND_WINDOW)
}

/// A mail of `mailbox` that has just entered the queue: in the window while there is a place,
/// else waiting. Writes `inWindow` and `queueMailbox` as the carrier; returns whether it is in.
pub fn enter(host: &dyn Host, mail: &str, mailbox: &str) -> Result<bool, String> {
    let inside = places(host, mailbox, size_of(host, mailbox), 1)? == 1;
    host.order_as_system(&json!([{ "op": "update", "id": mail, "types": { MAIL: { "inWindow": inside, "queueMailbox": mailbox } } }]))?;
    Ok(inside)
}
