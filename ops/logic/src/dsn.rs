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
/// An import that took longer than this (ms) leaves its report unread.
const IMPORT_MS: i64 = 4_000;

/// What `import` answers about a delivery status notification it stored: `{matched, recorded,
/// already, skipped, firstFailure}` when it matched a sent mail the caller may read; `None` for
/// every other message, a report that matches no mail (it is only imported) and one whose mail
/// the caller may not read (the answer does not tell that such a mail exists). A report not
/// looked at (the import took more than 4 s, or no sent mail of the mailbox among the first 200
/// with its id) answers `matched: 0` with its failed recipients in `skipped` and the reason in
/// `firstFailure` (`mail.dsn_time`, `mail.dsn_search_limit`), naming no mail.
///
/// The report is matched by the `Message-ID` of the message it returns (the header section of its
/// `message/rfc822` or `text/rfc822-headers` part; the module sets no envelope id) to a mail the
/// module sent (`outcome` or `sendStatus` `sent`) from the same mailbox object the report arrives
/// in, the first one found (the module gives each mail its own `Message-ID`). Each recipient with
/// `Action: failed` whose `Original-Recipient` (as written or `xtext` decoded) or
/// `Final-Recipient` is an envelope recipient of that mail is one bounce (`delayed`, `delivered`,
/// `relayed` and `expanded` are none, and neither is an address the mail was not sent to); a
/// recipient already recorded as bounced, from any source (`bouncedRecipients`, a bounce event, a
/// bounce `mail:DeliveryEvent` of the mail), counts in `already` and is not recorded again;
/// recipients beyond the reader's limit count in `skipped`. The bounces are recorded as
/// `recordDeliveryEvent` records them (`source` `dsn`, without `report`: the stored report is the
/// mail this import's open order wrote, which a transaction beside it may not name; instead
/// `reportMessageId`, the report's own `Message-ID`, as a trace; `at` its
/// `Arrival-Date` when it lies between the mail's sending and now, else now), as the carrier, all
/// in one transaction of its own (on a host without transactions in the open order, where a
/// refusal aborts the import): into the send log of the open mail, or beside a frozen one as
/// `mail:DeliveryEvent`s. A write refused with `version.changed` or `object.frozen` (the mail froze
/// meanwhile) is read again, and what is to be recorded is worked out anew from that view, once;
/// the kernel busy (`tx::busy`), the 2 s of the report spent or any other refusal counts the
/// bounces in `skipped` with the first failure named, and the import stays.
pub(crate) fn record(
    host: &dyn Host,
    raw: &[u8],
    mailbox: &str,
    report_id: &str,
    import_started: chrono::DateTime<chrono::Utc>,
) -> Option<Value> {
    let report = crate::dsn_read::read(raw)?;
    let failed: Vec<&crate::dsn_read::Recipient> = report
        .recipients
        .iter()
        .filter(|r| r.action == "failed")
        .collect();
    // what could not be looked at: the report and its counts, no mail named
    let passed_over = |error_id: &str, description: &str| {
        json!({ "matched": 0, "recorded": 0, "already": 0,
            "skipped": failed.len() + report.dropped,
            "firstFailure": { "mail": null, "error": error_id, "description": description } })
    };
    // the import took long already: the report is only imported
    if (host.now() - import_started).num_milliseconds() > IMPORT_MS {
        return Some(passed_over(
            "mail.dsn_time",
            "the import took too long to look for the reported mail",
        ));
    }
    let budget = crate::work::Budget::start_with(host, BUDGET_MS);
    let (sent, sv) = match report
        .message_id
        .as_deref()
        .map(|m| sent_mail(host, m, mailbox, report_id, &budget))
    {
        Some(Found::Mail(id, v)) => (id, v),
        Some(Found::Exhausted) => {
            return Some(passed_over(
                "mail.dsn_search_limit",
                "the reported mail was not found among the first mails with its Message-ID",
            ));
        }
        Some(Found::None) | None => return None,
    };
    // the answer tells only a caller who may read the mail
    let readable = host.get(&sent).is_ok();
    let at = arrival(host, &report, &sv);
    let reporter = host.me().unwrap_or_default();
    let (mut recorded, mut already, mut skipped) = (0, 0, report.dropped);
    let mut first: Option<Value> = None;
    let mut view = sv;
    for attempt in 0..2 {
        // what is to be recorded, from the view as read now (a retry reads it again)
        let envelope: Vec<String> = crate::send::attr_list(
            &part(&view, MAIL).cloned().unwrap_or_default(),
            "recipients",
        )
        .iter()
        .map(|r| r.to_lowercase())
        .collect();
        let mut bounced: Vec<String> = vec![];
        for r in &failed {
            let addr = [
                &r.original_recipient,
                &r.original_recipient_raw,
                &r.final_recipient,
            ]
            .into_iter()
            .flatten()
            .find(|a| envelope.contains(a));
            if let Some(a) = addr
                && !bounced.contains(a)
            {
                bounced.push(a.clone());
            }
        }
        let (old, fresh): (Vec<String>, Vec<String>) = bounced
            .into_iter()
            .partition(|r| recorded_before(host, &view, r));
        already = old.len();
        let events: Vec<crate::inbox::Event<'_>> = fresh
            .iter()
            .map(|r| crate::inbox::Event {
                kind: "bounce",
                at: at.clone(),
                reporter: reporter.clone(),
                recipient: Some(r.clone()),
                source: Some("dsn".into()),
                // the report is the mail the open order of this import just wrote: a transaction
                // beside that order may not name it anywhere (`tx.written_in_order`), so the
                // event names its source and the report's `Message-ID` (no UUID, which the kernel
                // rule looks for) instead; the import's answer names the report (`mail`)
                report: None,
                report_message_id: report
                    .own_message_id
                    .as_deref()
                    .map(|m| crate::clean::cut_bytes(m, 1000).to_string()),
            })
            .collect();
        if events.is_empty() {
            break;
        }
        let result = if budget.spent(host) {
            Err(crate::error(
                "mail.dsn_time",
                "the time of the call was spent before the bounces were recorded",
                json!({ "hint": "report them with recordDeliveryEvent" }),
            ))
        } else {
            crate::inbox::event_order(host, &sent, &view, &events)
                .and_then(|(order, _)| crate::tx::alone(host, &order, &budget))
                .map(|_| ())
        };
        match result {
            Ok(()) => {
                recorded = events.len();
                break;
            }
            Err(e)
                if attempt == 0
                    && !crate::tx::busy(&e)
                    && matches!(
                        crate::mailbox::error_id(&e).as_deref(),
                        Some("version.changed" | "object.frozen")
                    ) =>
            {
                match host.get_as_system(&sent) {
                    Ok(v) => view = v,
                    Err(e) => {
                        skipped += events.len();
                        first = Some(crate::mailbox::failure_entry(host, "mail", &sent, &e));
                        break;
                    }
                }
            }
            Err(e) => {
                skipped += events.len();
                eprintln!(
                    "mail: the bounces of a delivery report were not recorded ({})",
                    crate::mailbox::error_id(&e).unwrap_or_default()
                );
                first = Some(crate::mailbox::failure_entry(host, "mail", &sent, &e));
                break;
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

/// Delivery events of a frozen mail looked at.
const EVENTS_READ: usize = 500;

/// Whether a bounce of `recipient` is recorded at the mail already, from any source: in its send
/// log (`bouncedRecipients`, or a bounce event), or as a bounce `mail:DeliveryEvent` pointing to
/// it (its end `deliveryEvents`, the first `EVENTS_READ`).
fn recorded_before(host: &dyn Host, sv: &Value, recipient: &str) -> bool {
    if let Some(log) = crate::order::log_of(sv) {
        let listed = log
            .get("bouncedRecipients")
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|r| r.as_str() == Some(recipient)));
        let event = log
            .get("events")
            .and_then(Value::as_array)
            .is_some_and(|l| {
                l.iter()
                    .any(|e| e["kind"] == "bounce" && e["recipient"] == recipient)
            });
        if listed || event {
            return true;
        }
    }
    if !is_frozen(sv) {
        return false;
    }
    refs(sv, "deliveryEvents")
        .iter()
        .take(EVENTS_READ)
        .filter_map(|id| host.get_as_system(id).ok())
        .any(|v| {
            part(&v, crate::inbox::DELIVERY_EVENT).is_some_and(|a| {
                a.get("kind").and_then(Value::as_str) == Some("bounce")
                    && a.get("recipient").and_then(Value::as_str) == Some(recipient)
            })
        })
}

/// What looking for the reported mail found.
enum Found {
    Mail(String, Value),
    /// no sent mail of this mailbox with that id
    None,
    /// `PAGES` pages (or the budget) gone without finding it
    Exhausted,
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
) -> Found {
    if !crate::rendered::literal_ok(message_id) {
        return Found::None;
    }
    let w = format!("messageId = '{message_id}' and (outcome = 'sent' or sendStatus = 'sent')");
    let mut after: Option<String> = None;
    for _ in 0..PAGES {
        if budget.spent(host) {
            return Found::Exhausted;
        }
        let mut q = json!({ "where": w, "limit": PAGE });
        if let Some(a) = &after {
            q["after"] = json!(a);
        }
        let Ok(page) = host.query_as_system(MAIL, &q) else {
            return Found::None;
        };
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
        if let Some((id, v)) = found {
            return Found::Mail(id, v);
        }
        match next {
            Some(n) if after.as_deref() != Some(n.as_str()) => after = Some(n),
            _ => return Found::None,
        }
    }
    Found::Exhausted
}
