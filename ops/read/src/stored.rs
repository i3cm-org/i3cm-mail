//! The values the mail module keeps of a mail read from an original, in the form a re-check
//! compares them: what `recheckJob` hands out as `stored`. The module stores a mail with what
//! [`parse::parse_with`] reads (header data as they are, the key, the plain and HTML body as texts,
//! one attachment per part in [`parse::Mail::attachments`]); a reader that re-checks a mail reads
//! the original with [`parse::parse_limited`] or [`parse::read_streaming`] and builds the same
//! values with [`Stored::of_mail`] or [`Stored::of_streamed`].
//!
//! `None` (JSON `null`) means "nothing stored, not compared": an empty string, an empty `to` list
//! and an empty body count as none.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};

use crate::hash;
use crate::parse::{Mail, StreamedMail};

/// What is compared of a mail.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    /// The key (`contentHash`, `mailv2:<hex>`).
    pub content_hash: Option<String>,
    /// Message-ID without brackets.
    pub message_id: Option<String>,
    pub subject: Option<String>,
    /// The bare sender address.
    pub from: Option<String>,
    /// The bare `To` addresses as read; compared as a set. `None` when there are none.
    pub to: Option<Vec<String>>,
    /// The `Date` of the mail as RFC 3339 in UTC, whole seconds, `Z`.
    pub sent_at: Option<String>,
    /// The mail's own attachments, inline parts included; nested mails and their parts are not
    /// counted (a nested mail too deep to be read as a mail is an attachment and counts).
    pub attachments: usize,
    /// SHA-256 (lower-case hex) over the UTF-8 bytes of the plain-text body as read
    /// ([`parse::Mail::txt`]: decoded, no Markdown, no further cleaning).
    pub txt: Option<String>,
    /// SHA-256 (lower-case hex) over the UTF-8 bytes of the HTML body as read
    /// ([`parse::Mail::html`]: decoded, tags kept, not cleaned).
    pub html: Option<String>,
}

fn some(s: Option<&str>) -> Option<String> {
    s.filter(|s| !s.is_empty()).map(String::from)
}

/// The SHA-256 (lower-case hex) of a text as the module stores it; `None` for none or an empty
/// one.
pub fn text_sha256(text: Option<&str>) -> Option<String> {
    text.filter(|t| !t.is_empty())
        .map(|t| hash::sha256_hex(t.as_bytes()))
}

/// A time as `sentAt` is compared: RFC 3339 in UTC, whole seconds, `Z`.
pub fn utc(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl Stored {
    fn build(
        h: &crate::parse::Header,
        key: Option<&str>,
        txt: Option<&str>,
        html: Option<&str>,
        attachments: usize,
    ) -> Stored {
        let to: Vec<String> = h.to.iter().filter(|a| !a.is_empty()).cloned().collect();
        Stored {
            content_hash: some(key),
            message_id: some(h.message_id.as_deref()),
            subject: some(h.subject.as_deref()),
            from: some(h.from.as_deref()),
            to: (!to.is_empty()).then_some(to),
            sent_at: h.sent_at.map(utc),
            attachments,
            txt: text_sha256(txt),
            html: text_sha256(html),
        }
    }

    /// The values of a mail read with [`parse::parse`], [`parse::parse_with`] or
    /// [`parse::parse_limited`] (the imported mail: nested mails have no key).
    pub fn of_mail(m: &Mail) -> Stored {
        Stored::build(
            &m.header,
            m.key.as_deref(),
            m.txt.as_deref(),
            m.html.as_deref(),
            m.attachments.len(),
        )
    }

    /// The values of a mail read with [`parse::read_streaming`]; the same as [`Stored::of_mail`]
    /// gives for the same message (Markdown switched off or not).
    pub fn of_streamed(m: &StreamedMail) -> Stored {
        Stored::build(
            &m.header,
            m.key.as_deref(),
            m.txt.as_deref(),
            m.html.as_deref(),
            m.attachments.len(),
        )
    }

    /// As `recheckJob` hands it out: `{contentHash, messageId, subject, from, to, sentAt,
    /// attachments, texts: {txt, html}}`, every field present, `null` for none.
    pub fn to_json(&self) -> Value {
        json!({
            "contentHash": self.content_hash,
            "messageId": self.message_id,
            "subject": self.subject,
            "from": self.from,
            "to": self.to,
            "sentAt": self.sent_at,
            "attachments": self.attachments,
            "texts": { "txt": self.txt, "html": self.html },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{Limits, StreamOptions, parse, read_streaming};

    const MSG: &str = "From: Jane <jane@example.org>\r\nTo: bob@example.org, Carl <carl@example.org>\r\nSubject: Report\r\nDate: Tue, 1 Dec 2026 10:00:00 +0100\r\nMessage-ID: <abc@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: multipart/alternative; boundary=\"c\"\r\n\r\n--c\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello Bob\r\n--c\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hello <b>Bob</b></p>\r\n--c--\r\n--b\r\nContent-Type: application/pdf; name=\"a.pdf\"\r\nContent-Disposition: attachment; filename=\"a.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--b--\r\n";

    #[test]
    fn both_readers_give_the_same_values() {
        let p = parse(MSG.as_bytes(), None).unwrap();
        let s = Stored::of_mail(&p.mail);
        assert_eq!(s.message_id.as_deref(), Some("abc@example.org"));
        assert_eq!(s.from.as_deref(), Some("jane@example.org"));
        assert_eq!(
            s.to,
            Some(vec![
                "bob@example.org".to_string(),
                "carl@example.org".to_string()
            ])
        );
        assert_eq!(s.sent_at.as_deref(), Some("2026-12-01T09:00:00Z"));
        assert_eq!(s.attachments, 1);
        assert!(s.content_hash.as_deref().unwrap().starts_with(hash::PREFIX));
        assert_eq!(s.txt, text_sha256(p.mail.txt.as_deref()));
        assert_eq!(s.html, text_sha256(p.mail.html.as_deref()));
        assert!(s.txt.is_some() && s.html.is_some());
        for markdown in [true, false] {
            let r = read_streaming(
                MSG.as_bytes(),
                None,
                Limits::MODULE,
                StreamOptions { markdown },
                |_, _| Ok(()),
            )
            .unwrap();
            assert_eq!(Stored::of_streamed(&r.mail), s, "markdown {markdown}");
        }
    }

    #[test]
    fn none_is_null_and_not_compared() {
        let msg = "From: jane@example.org\r\nDate: Tue, 1 Dec 2026 10:00:00 +0000\r\n\r\n";
        let s = Stored::of_mail(&parse(msg.as_bytes(), None).unwrap().mail);
        let j = s.to_json();
        assert_eq!(j["to"], Value::Null);
        assert_eq!(j["subject"], Value::Null);
        assert_eq!(j["messageId"], Value::Null);
        assert_eq!(j["texts"], json!({ "txt": null, "html": null }));
        assert_eq!(j["attachments"], 0);
        assert_eq!(text_sha256(Some("")), None);
    }
}
