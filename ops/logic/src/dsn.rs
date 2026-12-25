//! Delivery status notifications arriving in a mailbox: `import` of a `multipart/report` with
//! `report-type=delivery-status` (RFC 3464) records its bounces at the mail it reports on.

use serde_json::{Value, json};

use crate::freeze::{is_frozen, refs};
use crate::import::part;
use crate::{Host, MAIL};

/// Mails with the reported `Message-ID` read per page while looking for the sent one.
const PAGE: usize = 20;
/// Pages read at most.
const PAGES: usize = 10;
/// Time a report may take, after the import itself (ms).
const BUDGET_MS: i64 = 2_000;

/// What `import` answers about a delivery status notification it stored: `{matched, recorded,
/// already, skipped, firstFailure}` when it matched a sent mail the caller may read; `None` for
/// every other message, a report that matches no mail (it is only imported) and one whose mail
/// the caller may not read (the answer does not tell that such a mail exists).
///
/// The report is matched by the `Message-ID` of the message it returns (the header section of its
/// `message/rfc822` or `text/rfc822-headers` part; the module sets no envelope id) to a mail the
/// module sent (`outcome` or `sendStatus` `sent`) from the same mailbox object the report arrives
/// in. Each recipient with `Action: failed` whose `Original-Recipient` or `Final-Recipient` is an
/// envelope recipient of that mail is one bounce (`delayed`, `delivered`, `relayed` and
/// `expanded` are none, and neither is an address the mail was not sent to); a recipient already
/// recorded as bounced from a report (`bouncedRecipients`, an event with `source` `dsn`, a
/// `mail:DeliveryEvent` with `source` `dsn`) counts in `already` and is not recorded again. The
/// bounces are recorded as `recordDeliveryEvent` records them (`source` `dsn`, `report` the
/// stored report, `at` its `Arrival-Date` when it lies between the mail's sending and now, else
/// now), as the carrier, all in one transaction of its own: into the send log of the open mail,
/// or beside a frozen one as `mail:DeliveryEvent`s. A write refused with `version.changed` or
/// `object.frozen` (the mail froze meanwhile) is read and tried once more; the kernel busy
/// (`tx::busy`), the time of the call spent or any other refusal counts the bounces in `skipped`
/// with the first failure named, and the import stays.
pub(crate) fn record(host: &dyn Host, raw: &[u8], mailbox: &str, report_id: &str) -> Option<Value> {
    let report = crate::dsn_read::read(raw)?;
    let budget = crate::work::Budget::start_with(host, BUDGET_MS);
    let (sent, sv) = report
        .message_id
        .as_deref()
        .and_then(|m| sent_mail(host, m, mailbox, report_id, &budget))?;
    // the answer tells only a caller who may read the mail
    let readable = host.get(&sent).is_ok();
    let envelope: Vec<String> =
        crate::send::attr_list(&part(&sv, MAIL).cloned().unwrap_or_default(), "recipients")
            .iter()
            .map(|r| r.to_lowercase())
            .collect();
    let mut bounced: Vec<String> = vec![];
    for r in report.recipients.iter().filter(|r| r.action == "failed") {
        let addr = [&r.original_recipient, &r.final_recipient]
            .into_iter()
            .flatten()
            .find(|a| envelope.contains(a));
        if let Some(a) = addr
            && !bounced.contains(a)
        {
            bounced.push(a.clone());
        }
    }
    let at = arrival(host, &report, &sv);
    let reporter = host.me().unwrap_or_default();
    let mut already = 0;
    let mut first: Option<Value> = None;
    let mut fresh: Vec<String> = vec![];
    for r in bounced {
        if recorded_before(host, &sent, &sv, &r) {
            already += 1;
        } else {
            fresh.push(r);
        }
    }
    let events: Vec<crate::inbox::Event<'_>> = fresh
        .iter()
        .map(|r| crate::inbox::Event {
            kind: "bounce",
            at: at.clone(),
            reporter: reporter.clone(),
            recipient: Some(r.clone()),
            source: Some("dsn".into()),
            report: Some(report_id.to_string()),
        })
        .collect();
    let mut recorded = 0;
    let mut skipped = 0;
    if !events.is_empty() {
        let mut result: Result<(), String> = Ok(());
        for attempt in 0..2 {
            if budget.spent(host) {
                result = Err(crate::error(
                    "mail.dsn_time",
                    "the time of the call was spent before the bounces were recorded",
                    json!({ "hint": "report them with recordDeliveryEvent" }),
                ));
                break;
            }
            result = host
                .get_as_system(&sent)
                .and_then(|v| crate::inbox::event_order(host, &sent, &v, &events))
                .and_then(|(order, _)| crate::tx::alone(host, &order, &budget))
                .map(|_| ());
            match &result {
                Err(e)
                    if attempt == 0
                        && !crate::tx::busy(e)
                        && matches!(
                            crate::mailbox::error_id(e).as_deref(),
                            Some("version.changed" | "object.frozen")
                        ) => {}
                _ => break,
            }
        }
        match result {
            Ok(()) => recorded = events.len(),
            Err(e) => {
                skipped = events.len();
                eprintln!(
                    "mail: the bounces of a delivery report were not recorded ({})",
                    crate::mailbox::error_id(&e).unwrap_or_default()
                );
                first = Some(crate::mailbox::failure_entry(host, "mail", &sent, &e));
            }
        }
    }
    readable.then(|| {
        json!({ "matched": 1, "recorded": recorded, "already": already, "skipped": skipped,
            "firstFailure": first })
    })
}

/// When the bounces happened: the report's `Arrival-Date` while it lies between the sending of
/// the mail (`sentAt`, else the start of its send log) and now, else now.
fn arrival(host: &dyn Host, report: &crate::dsn_read::Report, sv: &Value) -> String {
    let now = host.now();
    let parse = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|d| d.with_timezone(&chrono::Utc))
    };
    let sent_at = part(sv, MAIL)
        .and_then(|a| a.get("sentAt"))
        .and_then(Value::as_str)
        .and_then(parse);
    let at = report
        .arrival_date
        .as_deref()
        .and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok())
        .map(|d| d.with_timezone(&chrono::Utc))
        .filter(|d| *d <= now && sent_at.is_none_or(|s| *d >= s))
        .unwrap_or(now);
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Whether a bounce of `recipient` from a report is recorded at the mail already: in its send log
/// (`bouncedRecipients`, or an event with `source` `dsn`), or as a `mail:DeliveryEvent` with
/// `source` `dsn` pointing to it.
fn recorded_before(host: &dyn Host, mail: &str, sv: &Value, recipient: &str) -> bool {
    if let Some(log) = crate::order::log_of(sv) {
        let listed = log
            .get("bouncedRecipients")
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|r| r.as_str() == Some(recipient)));
        let event = log
            .get("events")
            .and_then(Value::as_array)
            .is_some_and(|l| {
                l.iter().any(|e| {
                    e["kind"] == "bounce" && e["source"] == "dsn" && e["recipient"] == recipient
                })
            });
        if listed || event {
            return true;
        }
    }
    if !is_frozen(sv) || !crate::rendered::literal_ok(recipient) {
        return false;
    }
    let w = format!("kind = 'bounce' and source = 'dsn' and recipient = '{recipient}'");
    let Ok(page) = host.query_as_system(
        crate::inbox::DELIVERY_EVENT,
        &json!({ "where": w, "limit": 100 }),
    ) else {
        return false;
    };
    crate::import::items(&page).0.iter().any(|i| {
        i.get("id")
            .and_then(Value::as_str)
            .and_then(|id| host.get_as_system(id).ok())
            .is_some_and(|v| refs(&v, "mail").iter().any(|m| m == mail))
    })
}

/// The mail the module sent from `mailbox` with this `Message-ID`, read as the carrier: `(id,
/// view)`; not the report itself. The query asks for sent mails with that id, page after page
/// (at most `PAGES` of `PAGE`, within the budget), so other mails with the same id (copies in
/// other mailboxes) do not push it out.
fn sent_mail(
    host: &dyn Host,
    message_id: &str,
    mailbox: &str,
    report_id: &str,
    budget: &crate::work::Budget,
) -> Option<(String, Value)> {
    if !crate::rendered::literal_ok(message_id) {
        return None;
    }
    let w = format!("messageId = '{message_id}' and (outcome = 'sent' or sendStatus = 'sent')");
    let mut after: Option<String> = None;
    for _ in 0..PAGES {
        if budget.spent(host) {
            return None;
        }
        let mut q = json!({ "where": w, "limit": PAGE });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let page = host.query_as_system(MAIL, &q).ok()?;
        let (items, next) = crate::import::items(&page);
        let found = items.iter().find_map(|i| {
            let id = i.get("id").and_then(Value::as_str)?.to_string();
            if id == report_id {
                return None;
            }
            let v = host.get_as_system(&id).ok()?;
            let same_id = part(&v, MAIL)
                .and_then(|a| a.get("messageId"))
                .and_then(Value::as_str)
                == Some(message_id);
            (same_id
                && crate::order::is_sent(&v)
                && refs(&v, "mailbox").iter().any(|m| m == mailbox))
            .then_some((id, v))
        });
        if found.is_some() {
            return found;
        }
        match next {
            Some(n) if after.as_deref() != Some(n.as_str()) => after = Some(n),
            _ => return None,
        }
    }
    None
}
