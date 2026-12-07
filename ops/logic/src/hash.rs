//! The duplicate key of a mail: a SHA-256 over the parsed and normalised content, not over the raw
//! bytes, so that the same mail delivered through different routes (other `Received` lines, other
//! transfer encoding) gets the same key.
//!
//! Inputs, joined with `|`: Message-ID (with brackets), subject, sender address, sorted `To`
//! addresses (joined with `,`), date in UTC, plain-text body, HTML body without tags, and a SHA-256
//! over the sorted descriptors (`name|media type|size|sha256`, one per line) of all parts that are
//! not bodies; a nested mail is such a part, with its bytes. The header values and bodies are
//! trimmed and lower-cased; in Message-ID, subject and bodies whitespace is collapsed. The
//! descriptors are taken as they are: the name is the cleaned file name of the part.

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

/// Prefix of a mail key in `contentHash`; it keeps the method apart from file hashes (`sha256:`).
pub const PREFIX: &str = "mailv2:";

/// One part that is not a body, as it enters the key.
pub struct PartKey<'a> {
    pub name: &'a str,
    pub media_type: &'a str,
    pub size: u64,
    pub sha256_hex: String,
}

/// What the key is computed from.
pub struct KeyInput<'a> {
    pub message_id: Option<&'a str>,
    pub subject: Option<&'a str>,
    pub from: Option<&'a str>,
    pub to: &'a [String],
    pub date: Option<DateTime<Utc>>,
    pub text: Option<&'a str>,
    pub html: Option<&'a str>,
    pub parts: Vec<PartKey<'a>>,
}

/// Length of bytes as u64 (the same on 32- and 64-bit targets).
pub fn len(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX)
}

/// Lower-case hex of SHA-256.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whitespace collapsed to single spaces, trimmed, lower case.
fn collapse(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Line endings normalised, whitespace collapsed, lower case.
fn body(s: &str) -> String {
    collapse(&s.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Tags (`<` followed by at least one character other than `>`, then `>`) replaced by a space,
/// then normalised like a plain-text body.
fn html_body(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(rest.get(..i).unwrap_or(""));
        let after = rest.get(i + 1..).unwrap_or("");
        match after.find('>') {
            Some(j) if j > 0 => {
                out.push(' ');
                rest = after.get(j + 1..).unwrap_or("");
            }
            _ => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    body(&out)
}

/// The Message-ID as it enters the key: in angle brackets, whitespace collapsed, lower case.
fn message_id(id: Option<&str>) -> String {
    match id.map(str::trim).filter(|s| !s.is_empty()) {
        None => String::new(),
        Some(s) if s.starts_with('<') => collapse(s),
        Some(s) => collapse(&format!("<{s}>")),
    }
}

/// The key as lower-case hex (without prefix).
pub fn mail_key(k: &KeyInput<'_>) -> String {
    let mut to: Vec<String> =
        k.to.iter()
            .filter(|a| !a.is_empty())
            .map(|a| a.trim().to_lowercase())
            .collect();
    to.sort();
    let date = k
        .date
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S+00:00").to_string())
        .unwrap_or_default();
    let mut lines: Vec<String> = k
        .parts
        .iter()
        .map(|p| format!("{}|{}|{}|{}", p.name, p.media_type, p.size, p.sha256_hex))
        .collect();
    lines.sort();
    let parts_digest = Sha256::digest(lines.join("\n").as_bytes());

    let fields: [Vec<u8>; 8] = [
        message_id(k.message_id).into_bytes(),
        collapse(k.subject.unwrap_or("")).into_bytes(),
        k.from.unwrap_or("").trim().to_lowercase().into_bytes(),
        to.join(",").into_bytes(),
        date.into_bytes(),
        body(k.text.unwrap_or("")).into_bytes(),
        html_body(k.html.unwrap_or("")).into_bytes(),
        parts_digest.to_vec(),
    ];
    hex(&Sha256::digest(fields.join(&b'|')))
}
