//! Reading delivery status notifications (RFC 3464): a message of type `multipart/report` with
//! `report-type=delivery-status`, as mail servers send back when they cannot deliver. [`read`]
//! gives what the report says about the message it reports on: its `Message-ID` (from the
//! returned message or its headers), the envelope id, the arrival date and, per recipient, the
//! addresses and the action. Free of host bindings; it reads the bytes itself and only as far as
//! a report needs.

/// Parts looked at, all levels together.
const MAX_PARTS: usize = 64;
/// Levels of `multipart` a report may sit in.
const MAX_DEPTH: usize = 3;
/// Recipients read from one report.
pub const MAX_RECIPIENTS: usize = 100;

/// One recipient of a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipient {
    /// `Final-Recipient`, the address only, lower case
    pub final_recipient: Option<String>,
    /// `Original-Recipient`, the address only, lower case
    pub original_recipient: Option<String>,
    /// `Action`, lower case (`failed`, `delayed`, `delivered`, `relayed`, `expanded`)
    pub action: String,
}

/// What a delivery status notification says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// the `Message-ID` of the message reported on, without angle brackets
    pub message_id: Option<String>,
    /// `Original-Envelope-Id`
    pub envelope_id: Option<String>,
    /// `Arrival-Date`, as written (an RFC 5322 date)
    pub arrival_date: Option<String>,
    pub recipients: Vec<Recipient>,
}

/// The report in `raw`, when it is a delivery status notification (at the top or inside a
/// `multipart` up to three levels deep); `None` for every other message.
pub fn read(raw: &[u8]) -> Option<Report> {
    let text = String::from_utf8_lossy(raw);
    let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let mut seen = 0;
    find(&lines, 0, &mut seen)
}

fn find(lines: &[&str], depth: usize, seen: &mut usize) -> Option<Report> {
    let (headers, body) = headers(lines);
    let ct = header(&headers, "content-type")?;
    let media = media_type(&ct);
    if !media.starts_with("multipart/") || depth > MAX_DEPTH {
        return None;
    }
    let boundary = param(&ct, "boundary")?;
    let parts = split(body, &boundary);
    let report_type = param(&ct, "report-type").map(|r| r.to_ascii_lowercase());
    if media == "multipart/report"
        && matches!(
            report_type.as_deref(),
            Some("delivery-status" | "global-delivery-status")
        )
    {
        return Some(report(&parts, seen));
    }
    for p in parts {
        *seen += 1;
        if *seen > MAX_PARTS {
            return None;
        }
        if let Some(r) = find(p, depth + 1, seen) {
            return Some(r);
        }
    }
    None
}

fn report(parts: &[&[&str]], seen: &mut usize) -> Report {
    let mut out = Report::default();
    for p in parts {
        *seen += 1;
        if *seen > MAX_PARTS {
            break;
        }
        let (h, body) = headers(p);
        let media = header(&h, "content-type")
            .map(|c| media_type(&c))
            .unwrap_or_else(|| "text/plain".into());
        let decoded = decode(body, header(&h, "content-transfer-encoding").as_deref());
        let lines: Vec<&str> = decoded
            .split('\n')
            .map(|l| l.trim_end_matches('\r'))
            .collect();
        match media.as_str() {
            "message/delivery-status" | "message/global-delivery-status" => {
                status(&lines, &mut out)
            }
            "message/rfc822"
            | "text/rfc822-headers"
            | "message/global"
            | "message/global-headers"
                if out.message_id.is_none() =>
            {
                let (oh, _) = headers(&lines);
                out.message_id = header(&oh, "message-id")
                    .map(|m| {
                        m.trim()
                            .trim_start_matches('<')
                            .trim_end_matches('>')
                            .trim()
                            .to_string()
                    })
                    .filter(|m| !m.is_empty());
            }
            _ => {}
        }
    }
    out
}

/// The fields of the `message/delivery-status` part: the fields of the message, then one group
/// per recipient, groups apart by an empty line.
fn status(lines: &[&str], out: &mut Report) {
    let mut rest = lines;
    loop {
        while let Some((first, more)) = rest.split_first() {
            if first.trim().is_empty() {
                rest = more;
            } else {
                break;
            }
        }
        if rest.is_empty() {
            break;
        }
        let end = rest
            .iter()
            .position(|l| l.trim().is_empty())
            .unwrap_or(rest.len());
        let (group, _) = headers(&rest[..end]);
        rest = &rest[end..];
        let final_recipient = header(&group, "final-recipient").and_then(|v| address(&v));
        let original_recipient = header(&group, "original-recipient").and_then(|v| address(&v));
        if final_recipient.is_some() || original_recipient.is_some() {
            if out.recipients.len() < MAX_RECIPIENTS {
                out.recipients.push(Recipient {
                    final_recipient,
                    original_recipient,
                    action: header(&group, "action")
                        .map(|a| {
                            a.split(|c: char| c.is_whitespace() || c == '(')
                                .next()
                                .unwrap_or_default()
                                .to_ascii_lowercase()
                        })
                        .unwrap_or_default(),
                });
            }
        } else {
            if out.envelope_id.is_none() {
                out.envelope_id = header(&group, "original-envelope-id")
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty());
            }
            if out.arrival_date.is_none() {
                out.arrival_date = header(&group, "arrival-date")
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty());
            }
        }
    }
}

/// The address of a recipient field (`rfc822; user@example.com`): after the address type, without
/// angle brackets and comments, lower case.
fn address(v: &str) -> Option<String> {
    let a = match v.split_once(';') {
        Some((_, a)) => a,
        None => v,
    };
    let a = a.split('(').next().unwrap_or_default();
    let a = a
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim();
    (!a.is_empty() && a.contains('@')).then(|| a.to_lowercase())
}

/// The header fields of `lines` up to the first empty line (folded lines joined), names in lower
/// case, and the lines after it.
fn headers<'a, 'b>(lines: &'b [&'a str]) -> (Vec<(String, String)>, &'b [&'a str]) {
    let mut out: Vec<(String, String)> = vec![];
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if l.trim().is_empty() {
            return (out, &lines[i + 1..]);
        }
        if l.starts_with([' ', '\t']) {
            if let Some((_, v)) = out.last_mut() {
                v.push(' ');
                v.push_str(l.trim());
            }
        } else if let Some((n, v)) = l.split_once(':') {
            out.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
        i += 1;
    }
    (out, &lines[lines.len()..])
}

fn header(h: &[(String, String)], name: &str) -> Option<String> {
    h.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
}

fn media_type(ct: &str) -> String {
    ct.split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// A parameter of a header value (`; name=value` or `; name="value"`), the name in any case.
fn param(v: &str, name: &str) -> Option<String> {
    v.split(';').skip(1).find_map(|p| {
        let (n, val) = p.split_once('=')?;
        (n.trim().eq_ignore_ascii_case(name)).then(|| val.trim().trim_matches('"').to_string())
    })
}

/// The parts of a multipart body between the delimiter lines of `boundary`.
fn split<'a, 'b>(body: &'b [&'a str], boundary: &str) -> Vec<&'b [&'a str]> {
    let open = format!("--{boundary}");
    let close = format!("--{boundary}--");
    let mut parts = vec![];
    let mut start: Option<usize> = None;
    for (i, l) in body.iter().enumerate() {
        let t = l.trim_end();
        if t == close {
            if let Some(s) = start {
                parts.push(&body[s..i]);
            }
            return parts;
        }
        if t == open {
            if let Some(s) = start {
                parts.push(&body[s..i]);
            }
            start = Some(i + 1);
        }
    }
    if let Some(s) = start {
        parts.push(&body[s..]);
    }
    parts
}

/// The body of a part as text, decoded from base64 or quoted-printable when it says so.
fn decode(body: &[&str], encoding: Option<&str>) -> String {
    let joined = body.join("\n");
    match encoding.map(|e| e.trim().to_ascii_lowercase()).as_deref() {
        Some("base64") => String::from_utf8_lossy(&base64(&joined)).into_owned(),
        Some("quoted-printable") => {
            String::from_utf8_lossy(&quoted_printable(&joined)).into_owned()
        }
        _ => joined,
    }
}

fn base64(s: &str) -> Vec<u8> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = vec![];
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        if c == b'=' {
            break;
        }
        let Some(v) = val(c) else { continue };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn quoted_printable(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    let hex = |c: u8| (c as char).to_digit(16);
    while i < b.len() {
        if b[i] == b'=' {
            // a soft line break
            if b.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            if let (Some(h), Some(l)) = (
                b.get(i + 1).and_then(|c| hex(*c)),
                b.get(i + 2).and_then(|c| hex(*c)),
            ) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}
