use super::*;
use std::cell::RefCell;

/// A kernel stand-in: answers queries from a fixed list and records orders.
struct Fake {
    existing: Vec<Value>,
    view: Value,
    orders: RefCell<Vec<Value>>,
}

impl Fake {
    fn new() -> Self {
        Fake { existing: vec![], view: Value::Null, orders: RefCell::new(vec![]) }
    }
}

impl Host for Fake {
    fn get(&self, _id: &str) -> Result<Value, String> {
        Ok(self.view.clone())
    }
    fn query(&self, _t: &str, _f: &Value) -> Result<Value, String> {
        Ok(Value::Array(self.existing.clone()))
    }
    fn order(&self, ops: &Value) -> Result<Value, String> {
        self.orders.borrow_mut().push(ops.clone());
        let mut out = Map::new();
        for o in ops.as_array().unwrap() {
            if o["op"] == "create" {
                let r = o["ref"].as_str().unwrap();
                out.insert(r.into(), json!(format!("id-{r}")));
            }
        }
        Ok(Value::Object(out))
    }
}

const PLAIN: &str = "Received: from mx.example.org by mail.example.com; Fri, 27 Nov 2026 10:15:00 +0100\r\n\
From: Alice Example <alice@example.org>\r\n\
To: bob@example.com, \"Carol\" <carol@example.com>\r\n\
Cc: bob@example.com, dave@example.com\r\n\
Date: Fri, 27 Nov 2026 10:00:00 +0100\r\n\
Subject: Quarterly report\r\n\
Message-ID: <abc-123@example.org>\r\n\
\r\n\
Hello Bob,\r\nthe report is attached.\r\n";

const HTML_ONLY: &str = "From: news@example.org\r\n\
Date: Thu, 26 Nov 2026 08:00:00 +0000\r\n\
Subject: News\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<html><body><p>Big <b>news</b> today.</p></body></html>\r\n";

const MIXED: &str = "From: alice@example.org\r\n\
To: bob@example.com\r\n\
Date: Fri, 27 Nov 2026 09:30:00 +0000\r\n\
Subject: =?UTF-8?Q?Rechnung_f=C3=BCr_November?=\r\n\
Message-ID: <mixed-1@example.org>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"outer\"\r\n\
\r\n\
--outer\r\n\
Content-Type: multipart/alternative; boundary=\"alt\"\r\n\
\r\n\
--alt\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Invoice attached.\r\n\
--alt\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<p>Invoice attached.</p>\r\n\
--alt--\r\n\
--outer\r\n\
Content-Type: application/pdf; name=\"invoice.pdf\"\r\n\
Content-Disposition: attachment; filename=\"invoice.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERi0xLjQK\r\n\
--outer\r\n\
Content-Type: text/csv\r\n\
Content-Disposition: attachment; filename=\"items.csv\"\r\n\
\r\n\
a;b\r\n1;2\r\n\
--outer--\r\n";

const NESTED: &str = "From: alice@example.org\r\n\
Date: Fri, 27 Nov 2026 09:30:00 +0000\r\n\
Subject: Fwd: old\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"b\"\r\n\
\r\n\
--b\r\n\
Content-Type: text/plain\r\n\
\r\n\
See below.\r\n\
--b\r\n\
Content-Type: message/rfc822\r\n\
Content-Disposition: attachment\r\n\
\r\n\
From: old@example.org\r\n\
Subject: old\r\n\
\r\n\
Old text.\r\n\
--b--\r\n";

fn params(raw: &str) -> Value {
    json!({ "room": "room-1", "base64": B64.encode(raw.as_bytes()) })
}

#[test]
fn plain_mail_header_and_text() {
    let p = parse(PLAIN.as_bytes(), None).unwrap();
    assert_eq!(stamp(p.received_at), "2026-11-27T09:15:00Z", "date of the topmost Received field, in UTC");
    assert_eq!(p.sender, "alice@example.org");
    assert_eq!(p.subject, "Quarterly report");
    assert_eq!(p.recipients, ["bob@example.com", "carol@example.com", "dave@example.com"]);
    assert_eq!(p.message_id.as_deref(), Some("abc-123@example.org"));
    assert!(p.markdown.as_deref().unwrap().contains("the report is attached"));
    assert_eq!(p.html, None);
    assert!(p.attachments.is_empty());
}

#[test]
fn import_writes_one_order() {
    let host = Fake::new();
    let out = import(&host, &params(PLAIN)).unwrap();
    assert_eq!(out, json!({ "mail": "id-m", "attachments": [], "duplicate": false }));
    let orders = host.orders.borrow();
    assert_eq!(orders.len(), 1);
    let ops = orders[0].as_array().unwrap();
    assert_eq!(ops[0]["op"], "create");
    assert_eq!(ops[0]["room"], "room-1");
    assert_eq!(ops[0]["types"][MAIL]["receivedAt"], "2026-11-27T09:15:00Z");
    assert_eq!(ops[1]["op"], "content");
    assert_eq!(ops[1]["mediaType"], "message/rfc822");
    assert_eq!(ops[1]["filename"], "mail.eml");
    assert_eq!(B64.decode(ops[1]["base64"].as_str().unwrap()).unwrap(), PLAIN.as_bytes());
    assert_eq!(ops[2]["textType"], TEXT_MARKDOWN);
    assert_eq!(ops.len(), 3);
}

#[test]
fn received_at_parameter_overrides() {
    let host = Fake::new();
    let mut p = params(PLAIN);
    p["receivedAt"] = json!("2026-12-01T12:00:00+01:00");
    p["filename"] = json!("report.eml");
    import(&host, &p).unwrap();
    let ops = host.orders.borrow()[0].clone();
    assert_eq!(ops[0]["types"][MAIL]["receivedAt"], "2026-12-01T11:00:00Z");
    assert_eq!(ops[1]["filename"], "report.eml");
}

#[test]
fn html_only_gets_markdown_from_html() {
    let p = parse(HTML_ONLY.as_bytes(), None).unwrap();
    assert_eq!(stamp(p.received_at), "2026-11-26T08:00:00Z", "Date field without Received");
    assert!(p.html.as_deref().unwrap().contains("<b>news</b>"));
    let md = p.markdown.unwrap();
    assert!(md.contains("news") && !md.contains("<b>"), "text made from the HTML part: {md}");
    assert!(p.recipients.is_empty());
}

#[test]
fn mixed_with_two_attachments() {
    let p = parse(MIXED.as_bytes(), None).unwrap();
    assert_eq!(p.subject, "Rechnung für November", "RFC 2047 decoded");
    assert_eq!(p.markdown.as_deref().map(str::trim), Some("Invoice attached."));
    assert_eq!(p.html.as_deref().map(str::trim), Some("<p>Invoice attached.</p>"));
    assert_eq!(p.attachments.len(), 2);
    assert_eq!(p.attachments[0].title, "invoice.pdf");
    assert_eq!(p.attachments[0].media_type, "application/pdf");
    assert_eq!(p.attachments[0].data, b"%PDF-1.4\n");
    assert_eq!(p.attachments[1].filename.as_deref(), Some("items.csv"));
    assert_eq!(p.attachments[1].media_type, "text/csv");

    let host = Fake::new();
    let out = import(&host, &params(MIXED)).unwrap();
    assert_eq!(out["attachments"], json!(["id-a1", "id-a2"]));
    let ops = host.orders.borrow()[0].clone();
    let ops = ops.as_array().unwrap();
    let a1 = ops.iter().position(|o| o["ref"] == "a1").unwrap();
    assert_eq!(ops[a1]["types"][ATTACHMENT], json!({ "title": "invoice.pdf", "documentDate": "2026-11-27" }));
    assert_eq!(ops[a1 + 1], json!({ "op": "link", "reference": LINK, "from": "a1", "to": "m" }));
    assert_eq!(ops[a1 + 2]["op"], "content");
    assert_eq!(ops[a1 + 2]["filename"], "invoice.pdf");
    assert!(ops.iter().any(|o| o["textType"] == TEXT_HTML));
}

#[test]
fn nested_mail_stays_an_attachment() {
    let p = parse(NESTED.as_bytes(), None).unwrap();
    assert_eq!(p.attachments.len(), 1);
    let a = &p.attachments[0];
    assert_eq!(a.media_type, "message/rfc822");
    assert!(a.title.ends_with(".eml"));
    assert!(String::from_utf8_lossy(&a.data).contains("Old text."));
}

#[test]
fn duplicate_writes_nothing() {
    let mut host = Fake::new();
    host.existing = vec![json!({ "id": "known" })];
    let out = import(&host, &params(PLAIN)).unwrap();
    assert_eq!(out, json!({ "mail": "known", "attachments": [], "duplicate": true }));
    assert!(host.orders.borrow().is_empty());
}

#[test]
fn errors() {
    let host = Fake::new();
    let id = |r: Result<Value, String>| serde_json::from_str::<Value>(&r.unwrap_err()).unwrap()["error_id"].as_str().unwrap().to_string();
    assert_eq!(id(import(&host, &json!({ "room": "r", "base64": "%%%" }))), "mail.bad_base64");
    assert_eq!(id(import(&host, &json!({ "base64": "AAAA" }))), "mail.bad_params");
    assert_eq!(id(import(&host, &json!({ "room": "r" }))), "mail.bad_params");
    let no_from = "Date: Fri, 27 Nov 2026 09:30:00 +0000\r\nSubject: x\r\n\r\nbody\r\n";
    assert_eq!(id(import(&host, &params(no_from))), "mail.no_sender");
    let no_date = "From: a@example.org\r\nSubject: x\r\n\r\nbody\r\n";
    assert_eq!(id(import(&host, &params(no_date))), "mail.no_date");
    let big = "A".repeat((MAX_ORIGINAL / 3 + 2) * 4);
    assert_eq!(id(import(&host, &json!({ "room": "r", "base64": big }))), "mail.too_large");
    assert!(host.orders.borrow().is_empty());
}

#[test]
fn missing_subject() {
    let p = parse(b"From: a@example.org\r\nDate: Fri, 27 Nov 2026 09:30:00 +0000\r\n\r\nbody\r\n", None).unwrap();
    assert_eq!(p.subject, NO_SUBJECT);
}

#[test]
fn reply_draft() {
    let mut host = Fake::new();
    host.view = json!({ "parts": [ { "type": MAIL, "attributes": {
        "sender": "alice@example.org", "subject": "Quarterly report", "messageId": "abc-123@example.org", "receivedAt": "2026-11-27T09:15:00Z" } } ] });
    let out = reply(&host, &json!({ "id": "m1" })).unwrap();
    assert_eq!(out["to"], json!(["alice@example.org"]));
    assert_eq!(out["subject"], "Re: Quarterly report");
    assert_eq!(out["inReplyTo"], "abc-123@example.org");
    let eml = String::from_utf8(B64.decode(out["eml"].as_str().unwrap()).unwrap()).unwrap();
    assert!(eml.contains("In-Reply-To: <abc-123@example.org>\r\n"));
    assert!(eml.starts_with("To: alice@example.org\r\nSubject: Re: Quarterly report\r\n"));
    assert!(host.orders.borrow().is_empty(), "reply writes nothing");
    assert_eq!(reply_subject("RE: x"), "RE: x");
}

#[test]
fn reply_needs_a_mail() {
    let mut host = Fake::new();
    host.view = json!({ "parts": [ { "type": "dms:Document", "attributes": {} } ] });
    assert!(reply(&host, &json!({ "id": "d1" })).unwrap_err().contains("mail.not_a_mail"));
}

#[test]
fn reply_subject_with_multibyte_characters() {
    assert_eq!(reply_subject("Grüße"), "Re: Grüße");
    assert_eq!(reply_subject("Ü"), "Re: Ü");
    assert_eq!(reply_subject("über"), "Re: über");
    assert_eq!(reply_subject("Re: Grüße"), "Re: Grüße");
    assert_eq!(reply_subject(""), "Re: ");
}

/// The object view as the kernel's `get` returns it (types, parts per type and supertype,
/// content metadata, text names, references), for a mail with a non-ASCII subject.
#[test]
fn reply_against_the_kernel_view() {
    let mut host = Fake::new();
    host.view = json!({
        "id": "0b6f2c1e-0000-4000-8000-000000000001", "room": "0b6f2c1e-0000-4000-8000-000000000002",
        "deleted": false, "created_by": null, "created_at": "2026-11-27T12:50:00.123456Z",
        "types": [ { "type": MAIL, "implied": false, "displayName": "a@example.org - Grüße", "displayDescription": "" } ],
        "parts": [ { "type": MAIL, "attributes": {
            "receivedAt": "2026-11-26T09:00:00+00:00", "sender": "a@example.org", "subject": "Grüße",
            "recipients": ["b@example.com"], "messageId": "m-1@example.org" } } ],
        "content": { "mediaType": "message/rfc822", "filename": "mail.eml", "size": 1234, "sha256": "00" },
        "texts": [ TEXT_MARKDOWN, TEXT_HTML ],
        "references": { "attachments": ["0b6f2c1e-0000-4000-8000-000000000003"] }
    });
    let out = reply(&host, &json!({ "id": "0b6f2c1e-0000-4000-8000-000000000001" })).unwrap();
    assert_eq!(out["subject"], "Re: Grüße");
    let eml = String::from_utf8(B64.decode(out["eml"].as_str().unwrap()).unwrap()).unwrap();
    assert!(eml.contains("Subject: =?UTF-8?B?"), "non-ASCII subject encoded: {eml}");
    assert!(eml.contains("2026-11-26T09:00:00+00:00"));
    // a mail without messageId and with missing optional attributes
    host.view["parts"][0]["attributes"] = json!({ "receivedAt": "2026-11-26T09:00:00+00:00", "sender": "a@example.org", "subject": "x" });
    let out = reply(&host, &json!({ "id": "m" })).unwrap();
    assert_eq!(out["inReplyTo"], Value::Null);
}

