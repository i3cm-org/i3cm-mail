//! Reading delivery status notifications (RFC 3464): a message whose top-level type is
//! `multipart/report` with `report-type=delivery-status` (or `global-delivery-status`, RFC 6533),
//! as mail servers send back when they cannot deliver. [`read`] gives what the report says about
//! the message it reports on: its `Message-ID` (from the headers of the returned message), the
//! envelope id, the arrival date and, per recipient, the addresses and the action. Free of host
//! bindings. It reads the header section of a message first and gives up at once on any other
//! type; of a report it reads at most [`MAX_REPORT`] bytes, of the returned message only its
//! header section, so a large or hostile message costs no more than that.

/// Bytes of the header section of the message looked at.
pub const MAX_HEADER: usize = 64 * 1024;
/// Bytes of a report (after its header section) looked at.
pub const MAX_REPORT: usize = 256 * 1024;
/// Parts of a report looked at.
const MAX_PARTS: usize = 16;
/// Recipients read from one report.
pub const MAX_RECIPIENTS: usize = 100;

/// One recipient of a report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Recipient {
    /// `Final-Recipient`, the address only, lower case, as written
    pub final_recipient: Option<String>,
    /// `Original-Recipient`, the address only (`xtext` decoded), lower case
    pub original_recipient: Option<String>,
    /// `Original-Recipient` as written, not decoded, lower case
    pub original_recipient_raw: Option<String>,
    /// `Action`, lower case (`failed`, `delayed`, `delivered`, `relayed`, `expanded`)
    pub action: String,
}

/// What a delivery status notification says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// the `Message-ID` of the message reported on, without angle brackets
    pub message_id: Option<String>,
    /// the report's own `Message-ID`, without angle brackets
    pub own_message_id: Option<String>,
    /// `Original-Envelope-Id`
    pub envelope_id: Option<String>,
    /// `Arrival-Date`, as written (an RFC 5322 date)
    pub arrival_date: Option<String>,
    pub recipients: Vec<Recipient>,
    /// recipients beyond `MAX_RECIPIENTS`, not read
    pub dropped: usize,
}

/// The report in `raw` when it is a delivery status notification; `None` for every other
/// message, decided on its header section alone.
pub fn read(raw: &[u8]) -> Option<Report> {
    let (head, body) = head_and_body(raw, MAX_HEADER)?;
    let head = String::from_utf8_lossy(head);
    let h = fields(&lines(&head));
    let ct = header(&h, "content-type")?;
    if media_type(&ct) != "multipart/report"
        || !matches!(
            param(&ct, "report-type")
                .map(|r| r.to_ascii_lowercase())
                .as_deref(),
            Some("delivery-status" | "global-delivery-status")
        )
    {
        return None;
    }
    let boundary = param(&ct, "boundary").filter(|b| !b.is_empty() && b.len() <= 200)?;
    let body = String::from_utf8_lossy(&body[..body.len().min(MAX_REPORT)]);
    let body: Vec<&str> = lines(&body);
    let mut out = Report {
        own_message_id: header(&h, "message-id").and_then(|m| bare_id(&m)),
        ..Report::default()
    };
    for p in split(&body, &boundary).into_iter().take(MAX_PARTS) {
        let (ph, pb) = section(p);
        let ph = fields(ph);
        let media = header(&ph, "content-type")
            .map(|c| media_type(&c))
            .unwrap_or_else(|| "text/plain".into());
        match media.as_str() {
            "message/delivery-status" | "message/global-delivery-status" => {
                let text = decode(pb, header(&ph, "content-transfer-encoding").as_deref());
                status(&lines(&text), &mut out);
            }
            "message/rfc822"
            | "text/rfc822-headers"
            | "message/global"
            | "message/global-headers"
                if out.message_id.is_none() =>
            {
                // the returned message: its header section only
                let (oh, _) = section(pb);
                out.message_id = header(&fields(oh), "message-id").and_then(|m| bare_id(&m));
            }
            _ => {}
        }
    }
    Some(out)
}

/// A `Message-ID` without its angle brackets; `None` when nothing is left.
fn bare_id(m: &str) -> Option<String> {
    Some(
        m.trim()
            .trim_start_matches('<')
            .trim_end_matches('>')
            .trim()
            .to_string(),
    )
    .filter(|m| !m.is_empty())
}

/// The header section of `raw` (up to the first empty line, at most `max` bytes) and the rest;
/// `None` when no empty line ends a header section within `max`.
fn head_and_body(raw: &[u8], max: usize) -> Option<(&[u8], &[u8])> {
    let window = &raw[..raw.len().min(max)];
    let mut i = 0;
    while i < window.len() {
        if window[i] == b'\n' {
            let rest = &window[i + 1..];
            if rest.first() == Some(&b'\n') {
                return Some((&raw[..i], &raw[i + 2..]));
            }
            if rest.starts_with(b"\r\n") {
                return Some((&raw[..i], &raw[i + 3..]));
            }
        }
        i += 1;
    }
    None
}

fn lines(s: &str) -> Vec<&str> {
    s.split('\n').map(|l| l.trim_end_matches('\r')).collect()
}

/// The fields of the `message/delivery-status` part: the fields of the message, then the fields
/// of each recipient, blocks apart by an empty line. A block is read as a whole: its fields in
/// any order belong to one recipient, and a second field of a kind already there
/// (`Final-Recipient`, `Original-Recipient`, `Action`) begins the next one (a sender that leaves
/// out the empty lines between recipients). Recipients beyond `MAX_RECIPIENTS` are counted in
/// `dropped`.
fn status(lines: &[&str], out: &mut Report) {
    let mut rest = lines;
    while !rest.is_empty() {
        let end = rest
            .iter()
            .position(|l| l.trim().is_empty())
            .unwrap_or(rest.len());
        let block = fields(&rest[..end]);
        rest = &rest[end..];
        while rest.first().is_some_and(|l| l.trim().is_empty()) {
            rest = &rest[1..];
        }
        let recipient_block = block
            .iter()
            .any(|(n, _)| n == "final-recipient" || n == "original-recipient");
        if !recipient_block {
            for (name, value) in &block {
                let v = Some(value.trim().to_string()).filter(|v| !v.is_empty());
                match name.as_str() {
                    "original-envelope-id" if out.envelope_id.is_none() => out.envelope_id = v,
                    "arrival-date" if out.arrival_date.is_none() => out.arrival_date = v,
                    _ => {}
                }
            }
            continue;
        }
        let mut cur = Recipient::default();
        let mut found: Vec<Recipient> = vec![];
        for (name, value) in &block {
            let taken = match name.as_str() {
                "final-recipient" => cur.final_recipient.is_some(),
                "original-recipient" => cur.original_recipient_raw.is_some(),
                "action" => !cur.action.is_empty(),
                _ => continue,
            };
            if taken {
                found.push(std::mem::take(&mut cur));
            }
            match name.as_str() {
                "final-recipient" => cur.final_recipient = address(value, false),
                "original-recipient" => {
                    cur.original_recipient_raw = address(value, false);
                    cur.original_recipient = address(value, true);
                }
                _ => {
                    cur.action = value
                        .split(|c: char| c.is_whitespace() || c == '(')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                }
            }
        }
        found.push(cur);
        for r in found
            .into_iter()
            .filter(|r| r.final_recipient.is_some() || r.original_recipient.is_some())
        {
            if out.recipients.len() < MAX_RECIPIENTS {
                out.recipients.push(r);
            } else {
                out.dropped += 1;
            }
        }
    }
}

/// The address of a recipient field (`rfc822; user@example.com`): after the address type, without
/// angle brackets and comments, lower case; with `xtext` decoded (`+2B` is `+`, RFC 3461), which
/// only `Original-Recipient` uses.
fn address(v: &str, decode_xtext: bool) -> Option<String> {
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
    let a = if decode_xtext {
        xtext(a)
    } else {
        a.to_string()
    };
    (!a.is_empty() && a.contains('@') && a.len() <= 320).then(|| a.to_lowercase())
}

fn xtext(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let hex = |c: u8| (c as char).to_digit(16);
    while i < b.len() {
        if b[i] == b'+'
            && let (Some(h), Some(l)) = (
                b.get(i + 1).and_then(|c| hex(*c)),
                b.get(i + 2).and_then(|c| hex(*c)),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The header lines of `lines` up to the first empty line, and the lines after it.
fn section<'a, 'b>(lines: &'b [&'a str]) -> (&'b [&'a str], &'b [&'a str]) {
    match lines.iter().position(|l| l.trim().is_empty()) {
        Some(i) => (&lines[..i], &lines[i + 1..]),
        None => (lines, &lines[lines.len()..]),
    }
}

/// The header fields of `lines` (folded lines joined), names in lower case.
fn fields(lines: &[&str]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for l in lines {
        if l.starts_with([' ', '\t']) {
            if let Some((_, v)) = out.last_mut()
                && v.len() < 4096
            {
                v.push(' ');
                v.push_str(l.trim());
            }
        } else if let Some((n, v)) = l.split_once(':') {
            out.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    out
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

/// A parameter of a header value (`; name=value` or `; name="value"`, a quoted value may hold
/// `;`), the name in any case.
fn param(v: &str, name: &str) -> Option<String> {
    let mut parts: Vec<String> = vec![];
    let (mut cur, mut quoted, mut escaped) = (String::new(), false, false);
    for c in v.chars() {
        if escaped {
            cur.push(c);
            escaped = false;
        } else if quoted && c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == ';' && !quoted {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts.iter().skip(1).find_map(|p| {
        let (n, val) = p.split_once('=')?;
        n.trim()
            .eq_ignore_ascii_case(name)
            .then(|| val.trim().to_string())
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
            if parts.len() >= MAX_PARTS {
                return parts;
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

/// Base64 as far as it goes: characters outside the alphabet are passed over, `=` ends it.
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
