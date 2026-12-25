//! Delivery status notifications arriving in a mailbox: `import` of a `multipart/report` with
//! `report-type=delivery-status` (RFC 3464) records its bounces at the mail it reports on.

use serde_json::{Value, json};

use crate::freeze::refs;
use crate::import::part;
use crate::{Host, MAIL};

/// Mails with the reported `Message-ID` looked at.
const CANDIDATES: usize = 10;

/// What `import` answers about a delivery status notification it stored: `{matched, recorded,
/// skipped, firstFailure}`, or `None` when the message is no such report.
///
/// The report is matched by the `Message-ID` of the message it returns (its `message/rfc822` or
/// `text/rfc822-headers` part; the module sets no envelope id) to a mail the module sent from the
/// same mailbox object the report arrives in. Each recipient with `Action: failed` whose
/// `Original-Recipient` or `Final-Recipient` is an envelope recipient of that mail is one bounce
/// (`delayed`, `delivered`, `relayed` and `expanded` are none, and neither is an address the
/// mail was not sent to). A bounce is recorded as `recordDeliveryEvent` records one (`source`
/// `dsn`, `report` the stored report, `at` its `Arrival-Date`, else now), as the carrier, each in
/// a transaction of its own: into the send log of the open mail, or beside a frozen one as a
/// `mail:DeliveryEvent`. A write refused with `version.changed` or `object.frozen` (the mail froze
/// meanwhile) is read and tried once more; any other refusal is counted in `skipped` and the first
/// one named, and the import stays. A report that matches no mail is only imported (`matched: 0`).
pub(crate) fn record(host: &dyn Host, raw: &[u8], mailbox: &str, report_id: &str) -> Option<Value> {
    let report = crate::dsn_read::read(raw)?;
    let mut out = json!({ "matched": 0, "recorded": 0, "skipped": 0, "firstFailure": null });
    let Some(sent) = report
        .message_id
        .as_deref()
        .and_then(|m| sent_mail(host, m, mailbox, report_id))
    else {
        return Some(out);
    };
    out["matched"] = json!(1);
    let envelope: Vec<String> = crate::send::attr_list(
        &part(&sent.1, MAIL).cloned().unwrap_or_default(),
        "recipients",
    )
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
    let at = report
        .arrival_date
        .as_deref()
        .and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok())
        .map(|d| d.with_timezone(&chrono::Utc))
        .unwrap_or_else(|| host.now());
    let reporter = host.me().unwrap_or_default();
    let budget = crate::work::Budget::start(host);
    let (mut recorded, mut skipped) = (0, 0);
    let mut first: Option<Value> = None;
    for r in bounced {
        let event = crate::inbox::Event {
            kind: "bounce",
            at: at.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            reporter: reporter.clone(),
            recipient: Some(r),
            source: Some("dsn".into()),
            report: Some(report_id.to_string()),
        };
        let mut result = Err(String::new());
        for attempt in 0..2 {
            result = host
                .get_as_system(&sent.0)
                .and_then(|sv| crate::inbox::event_order(host, &sent.0, &sv, &event))
                .and_then(|(order, _)| crate::tx::alone(host, &order, &budget));
            match &result {
                Err(e)
                    if attempt == 0
                        && matches!(
                            crate::mailbox::error_id(e).as_deref(),
                            Some("version.changed" | "object.frozen")
                        ) => {}
                _ => break,
            }
        }
        match result {
            Ok(_) => recorded += 1,
            Err(e) => {
                skipped += 1;
                eprintln!("mail: a bounce of report {report_id} was not recorded ({e})");
                first.get_or_insert_with(|| {
                    crate::mailbox::failure_entry(host, "mail", &sent.0, &e)
                });
            }
        }
    }
    out["recorded"] = json!(recorded);
    out["skipped"] = json!(skipped);
    out["firstFailure"] = first.unwrap_or(Value::Null);
    Some(out)
}

/// The mail the module sent from `mailbox` with this `Message-ID`, read as the carrier: `(id,
/// view)`; not the report itself.
fn sent_mail(
    host: &dyn Host,
    message_id: &str,
    mailbox: &str,
    report_id: &str,
) -> Option<(String, Value)> {
    if !crate::rendered::literal_ok(message_id) {
        return None;
    }
    let w = format!("messageId = '{message_id}'");
    let page = host
        .query_as_system(MAIL, &json!({ "where": w, "limit": CANDIDATES }))
        .ok()?;
    crate::import::items(&page).0.into_iter().find_map(|i| {
        let id = i.get("id").and_then(Value::as_str)?.to_string();
        if id == report_id {
            return None;
        }
        let v = host.get_as_system(&id).ok()?;
        let same_id = part(&v, MAIL)
            .and_then(|a| a.get("messageId"))
            .and_then(Value::as_str)
            == Some(message_id);
        (same_id && crate::order::is_sent(&v) && refs(&v, "mailbox").iter().any(|m| m == mailbox))
            .then_some((id, v))
    })
}
