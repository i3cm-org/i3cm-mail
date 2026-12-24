//! Forwarding: `forward` makes a new draft from a mail. On top the new text, below the original as
//! a quote with its header, and the attachments of the original as references to the same objects
//! (`forwarded`), not copies; with `asAttachment` the original itself goes along as a file
//! `<subject>.eml`. Images of the quoted original become their alternative text. The draft is then sent (`send`) or deposited (`depositPreview`) like any other.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::import::part;
use crate::send::{MAX_ATTACHMENTS, draft_with};
use crate::{ATTACHMENT, DOCUMENT, Host, MAIL, TEXT_MD, TEXT_TXT, clean, error, html};

/// Default prefix of the subject.
pub const FORWARD_PREFIX: &str = "Fwd: ";
/// Longest `subjectPrefix` in characters.
pub const MAX_PREFIX: usize = 20;

fn attr(view: &Value, key: &str) -> Option<String> {
    let get = |t: &str| {
        part(view, t)
            .and_then(|a| a.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    get(MAIL).or_else(|| get(DOCUMENT))
}

fn attr_list(view: &Value, key: &str) -> Vec<String> {
    part(view, MAIL)
        .and_then(|a| a.get(key))
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

/// The subject with `prefix` once: a subject that already starts with it (case ignored) stays.
pub fn forward_subject(subject: &str, prefix: &str) -> String {
    let s = subject.trim();
    let p = prefix.trim();
    let ends_word =
        |rest: &str| p.ends_with(':') || rest.is_empty() || rest.starts_with([':', ' ']);
    if !p.is_empty()
        && s.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p))
        && ends_word(&s[p.len()..])
    {
        return s.to_string();
    }
    format!("{prefix}{s}")
}

/// Plain text as Markdown that shows as written: characters Markdown would read as markup are
/// escaped, and so are markers at the start of a line (headings, quotes, lists).
pub fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let body = line.trim_start();
        out.push_str(&line[..line.len() - body.len()]);
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        let list_number = digits > 0
            && matches!(body.as_bytes().get(digits), Some(b'.' | b')'))
            && matches!(body.as_bytes().get(digits + 1), None | Some(b' ' | b'\t'));
        let mut chars = body.chars().peekable();
        if list_number {
            out.push_str(&body[..digits]);
            out.push('\\');
            chars = body[digits..].chars().peekable();
        } else if matches!(chars.peek(), Some('#' | '>' | '-' | '+' | '=')) {
            out.push('\\');
        }
        for c in chars {
            if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '~' | '|') {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

/// Markdown with every image replaced by its alternative text (escaped, so it shows as written): a
/// quoted original then never names an image the message cannot carry, whatever the images are
/// built as.
pub fn images_as_text(md: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    let mut out = String::with_capacity(md.len());
    let mut copied = 0;
    let mut depth = 0usize;
    let mut span = 0..0;
    let mut alt = String::new();
    for (event, range) in Parser::new_ext(md, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Image { .. }) => {
                if depth == 0 {
                    span = range;
                    alt.clear();
                }
                depth += 1;
            }
            Event::End(TagEnd::Image) if depth > 0 => {
                depth -= 1;
                if depth == 0 && span.start >= copied && span.end <= md.len() {
                    out.push_str(&md[copied..span.start]);
                    out.push_str(&escape_markdown(alt.trim()));
                    copied = span.end;
                }
            }
            Event::Text(t) | Event::Code(t) if depth > 0 => alt.push_str(&t),
            Event::SoftBreak | Event::HardBreak if depth > 0 => alt.push(' '),
            _ => {}
        }
    }
    out.push_str(&md[copied..]);
    out
}

/// The text of a mail as Markdown: its `md` text, else its plain text escaped, else nothing.
fn original_markdown(host: &dyn Host, id: &str, view: &Value) -> Result<String, String> {
    let has = |t: &str| {
        view.get("texts")
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(t)))
    };
    if has(TEXT_MD) {
        return host.text(id, TEXT_MD);
    }
    if has(TEXT_TXT) {
        return Ok(escape_markdown(&host.text(id, TEXT_TXT)?));
    }
    Ok(String::new())
}

/// The new text from `additionalText` (`{md}`, `{txt}` or `{html}`, exactly one) as Markdown.
fn additional(params: &Value) -> Result<String, String> {
    let Some(v) = params.get("additionalText").filter(|v| !v.is_null()) else {
        return Ok(String::new());
    };
    let hint = "give {\"md\": …}, {\"txt\": …} or {\"html\": …}";
    let o = v.as_object().filter(|o| o.len() == 1).ok_or_else(|| {
        bad(
            "additionalText",
            "additionalText takes exactly one of md, txt and html",
            hint,
        )
    })?;
    let (k, t) = o
        .iter()
        .next()
        .map(|(k, t)| (k.as_str(), t.as_str()))
        .unwrap_or_default();
    let t = t.ok_or_else(|| bad("additionalText", "additionalText must be a string", hint))?;
    match k {
        "md" => Ok(clean::text(t)),
        "txt" => Ok(escape_markdown(&clean::text(t))),
        // until the shared function of i3cm-text converts it
        "html" => html::to_markdown(t, &HashMap::new())
            .map(|c| clean::text(&c.markdown))
            .map_err(|_| {
                bad(
                    "additionalText",
                    "the HTML cannot be converted (too large, too deeply nested, or not readable)",
                    "send it as md or txt",
                )
            }),
        _ => Err(bad(
            "additionalText",
            "additionalText takes exactly one of md, txt and html",
            hint,
        )),
    }
}

/// The header of the quoted original, one field per line, values escaped.
fn quote_header(view: &Value) -> String {
    let mut lines = vec!["---------- Forwarded message ----------".to_string()];
    let from = match (attr(view, "sender"), attr(view, "from")) {
        (Some(n), Some(a)) if n != a => format!("{n} <{a}>"),
        (_, Some(a)) => a,
        (Some(n), None) => n,
        (None, None) => String::new(),
    };
    let date = attr(view, "dateAsWritten")
        .or_else(|| attr(view, "sentAt"))
        .or_else(|| attr(view, "receivedAt"))
        .unwrap_or_default();
    let subject = attr(view, "subject")
        .or_else(|| attr(view, "title"))
        .unwrap_or_default();
    for (k, v) in [
        ("From", from),
        ("Date", date),
        ("Subject", subject),
        ("To", attr_list(view, "to").join(", ")),
        ("Cc", attr_list(view, "cc").join(", ")),
    ] {
        if !v.is_empty() {
            // not escaped: header values carry no line-start markers, and `<address>` reads as an
            // autolink; escapes would show as backslashes in a plain text part
            lines.push(format!("{k}: {}", clean::line(&v)));
        }
    }
    lines.join("\n")
}

/// `forward {id, to?, cc?, bcc?, mailbox?, subjectPrefix?, additionalText?, asAttachment?}`: a new
/// draft forwarding the mail `id`, in the caller's identity (it must read the mail and write in the
/// mailbox). `mailbox` defaults to the mailbox of the original. Without `asAttachment` the text is
/// the new text, then the original quoted below its header, and `forwarded` names the attachments of
/// the original (not the inline ones); with `asAttachment` the text is only the new text and
/// `forwarded` names the original mail, sent as the file `<subject>.eml`. Returns `{mail, forwarded}`.
pub fn forward(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            bad(
                "id",
                "id (the mail) is required",
                "give the id of the mail to forward",
            )
        })?;
    let view = host.get(id)?;
    // read as the carrier: a caller may not read the mail's `mail:CutRecord`
    crate::uncut::refuse_uncut(id, &host.get_as_system(id)?)?;
    if part(&view, MAIL).is_none() {
        return Err(error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": id, "hint": "give the id of a mail:Mail" }),
        ));
    }
    let as_attachment = match params.get("asAttachment") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(bad(
                "asAttachment",
                "asAttachment must be true or false",
                "leave it out to quote the original",
            ));
        }
    };
    let prefix = match params.get("subjectPrefix") {
        None | Some(Value::Null) => FORWARD_PREFIX.to_string(),
        Some(Value::String(p)) if p.chars().count() <= MAX_PREFIX => {
            p.chars().filter(|c| !c.is_control()).collect()
        }
        Some(Value::String(_)) => {
            return Err(bad(
                "subjectPrefix",
                "subjectPrefix is too long",
                "at most 20 characters, for example \"Fwd: \"",
            ));
        }
        Some(_) => {
            return Err(bad(
                "subjectPrefix",
                "subjectPrefix must be a string",
                "for example \"Fwd: \"",
            ));
        }
    };
    let mailbox = match params
        .get("mailbox")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        Some(m) => m.trim().to_string(),
        None => view
            .get("references")
            .and_then(|r| r.get("mailbox"))
            .and_then(Value::as_array)
            .and_then(|l| l.first())
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| {
                bad(
                    "mailbox",
                    "the mail belongs to no mailbox you can read",
                    "give the mailbox to send from",
                )
            })?,
    };
    let new_text = additional(params)?;
    let subject = forward_subject(&attr(&view, "subject").unwrap_or_default(), &prefix);

    let (markdown, forwarded) = if as_attachment {
        if view.get("content").is_none_or(|c| !c.is_object()) {
            return Err(error(
                "mail.no_content",
                "the mail has no original to attach",
                json!({ "final": true, "id": id, "hint": "forward it quoted (asAttachment false)" }),
            ));
        }
        (new_text, vec![id.to_string()])
    } else {
        let original = images_as_text(&original_markdown(host, id, &view)?);
        let original = original.trim_end();
        let quoted: String = if original.is_empty() {
            String::new()
        } else {
            original
                .split('\n')
                .map(|l| {
                    if l.is_empty() {
                        ">".to_string()
                    } else {
                        format!("> {l}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let mut md = String::new();
        if !new_text.trim().is_empty() {
            md.push_str(new_text.trim_end());
            md.push_str("\n\n");
        }
        md.push_str(&quote_header(&view));
        if !quoted.is_empty() {
            md.push_str("\n\n");
            md.push_str(&quoted);
        }
        let too_many = || {
            error(
                "mail.too_many_parts",
                "the mail has more attachments than one message takes",
                json!({ "id": id, "limit": MAX_ATTACHMENTS, "hint": "forward it as an attachment (asAttachment)" }),
            )
        };
        if view
            .get("referencesTruncated")
            .and_then(Value::as_array)
            .is_some_and(|t| t.iter().any(|x| x.as_str() == Some("attachments")))
        {
            return Err(too_many());
        }
        let mut files = Vec::new();
        let listed = |end: &str| {
            view.get("references")
                .and_then(|r| r.get(end))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        for a in listed("attachments").iter().filter_map(Value::as_str) {
            let av = host.get(a).map_err(|_| error("mail.forward_unreadable", "an attachment of the mail cannot be read", json!({ "id": id, "attachment": a, "hint": "forward it as an attachment (asAttachment), or ask for read access" })))?;
            let p = part(&av, ATTACHMENT);
            let inline = p
                .and_then(|p| p.get("inline"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cid = p
                .and_then(|p| p.get("contentId"))
                .and_then(Value::as_str)
                .is_some_and(|c| !c.trim().is_empty());
            // an inline image of the HTML body stays out (the quote has no HTML); a file marked
            // inline without a Content-ID is a file like any other
            if !(inline && cid) {
                if av.get("content").is_none_or(|c| !c.is_object()) {
                    return Err(error(
                        "mail.no_content",
                        "an attachment of the mail holds no file",
                        json!({ "final": true, "id": id, "attachment": a, "hint": "forward it as an attachment (asAttachment)" }),
                    ));
                }
                files.push(a.to_string());
            }
        }
        // mails attached to the original (stored as its nested mails) go along as files `<subject>.eml`
        if view
            .get("referencesTruncated")
            .and_then(Value::as_array)
            .is_some_and(|t| t.iter().any(|x| x.as_str() == Some("embedded")))
        {
            return Err(too_many());
        }
        for e in listed("embedded").iter().filter_map(Value::as_str) {
            let ev = host.get(e).map_err(|_| error("mail.forward_unreadable", "a mail attached to the mail cannot be read", json!({ "id": id, "attachment": e, "hint": "forward it as an attachment (asAttachment), or ask for read access" })))?;
            if ev.get("content").is_some_and(Value::is_object) {
                files.push(e.to_string());
            }
        }
        if files.len() > MAX_ATTACHMENTS {
            return Err(too_many());
        }
        (md, files)
    };

    let mut p = Map::new();
    p.insert("mailbox".into(), json!(mailbox));
    for k in ["to", "cc", "bcc"] {
        if let Some(v) = params.get(k) {
            p.insert(k.into(), v.clone());
        }
    }
    p.insert("subject".into(), json!(subject));
    p.insert("markdown".into(), json!(markdown));
    let mut more = Map::new();
    if !forwarded.is_empty() {
        more.insert("forwarded".into(), json!(forwarded));
    }
    let out = draft_with(host, &Value::Object(p), more)?;
    Ok(json!({ "mail": out["mail"], "forwarded": forwarded }))
}

/// `checkForwarded`: hook before every create and update of a `mail:Mail` that writes `forwarded`.
/// The writer must read every object named there and it must hold a file, so that nobody hands a
/// draft objects only the later sender may read (`mail.forward_unreadable`, `mail.no_content`); at
/// most 50 (`mail.too_many_parts`). Runs in the identity of the order.
pub fn check_forwarded(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let Some(f) = params
        .get("op")
        .and_then(|o| o.get("types"))
        .and_then(|t| t.get(MAIL))
        .and_then(|m| m.get("forwarded"))
    else {
        return Ok(json!({}));
    };
    if f.is_null() {
        return Ok(json!({}));
    }
    let list = f
        .as_array()
        .filter(|l| l.iter().all(Value::is_string))
        .ok_or_else(|| {
            bad(
                "forwarded",
                "forwarded must be a list of object ids",
                "for example [\"<id of an attachment>\"]",
            )
        })?;
    if list.len() > MAX_ATTACHMENTS {
        return Err(error(
            "mail.too_many_parts",
            "forwarded names more objects than one message takes",
            json!({ "id": params.get("id"), "limit": MAX_ATTACHMENTS, "hint": "forward fewer files" }),
        ));
    }
    for x in list.iter().filter_map(Value::as_str) {
        let v = host.get(x).map_err(|_| error("mail.forward_unreadable", "an object in forwarded cannot be read by the writer", json!({ "id": params.get("id"), "forwarded": x, "hint": "name only objects you may read" })))?;
        if part(&v, DOCUMENT).is_none() && part(&v, MAIL).is_none()
            || v.get("content").is_none_or(|c| !c.is_object())
        {
            return Err(error(
                "mail.no_content",
                "an object in forwarded holds no file",
                json!({ "final": true, "id": params.get("id"), "forwarded": x, "hint": "name documents with a file, or mails with their original" }),
            ));
        }
    }
    Ok(json!({}))
}
