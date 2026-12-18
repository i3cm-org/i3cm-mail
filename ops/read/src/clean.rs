//! Cleaning of values taken from a message. A message is untrusted input: values may carry NUL
//! bytes (refused by the database), line breaks (header injection in a reply draft), path
//! separators (path traversal in file names) or be arbitrarily long.

use std::collections::{HashMap, HashSet};

use unicode_normalization::UnicodeNormalization;

/// Longest single-line attribute kept, in characters.
pub const MAX_LINE: usize = 2000;
/// Most entries kept in one address list.
pub const MAX_ADDRESSES: usize = 500;
/// Longest file name kept, in bytes.
pub const MAX_FILENAME: usize = 200;

/// Text without NUL characters.
pub fn text(s: &str) -> String {
    s.replace('\0', "")
}

/// A single-line value: control characters (including CR, LF and NUL) become spaces, runs of
/// spaces collapse, the ends are trimmed, and the value is cut at `MAX_LINE` characters.
pub fn line(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(MAX_LINE));
    let mut space = false;
    let mut count = 0;
    for c in s.chars() {
        let c = if c.is_control() || c.is_whitespace() {
            ' '
        } else {
            c
        };
        if c == ' ' {
            if space || out.is_empty() {
                continue;
            }
            space = true;
        } else {
            space = false;
        }
        if count == MAX_LINE {
            break;
        }
        out.push(c);
        count += 1;
    }
    out.trim_end().to_string()
}

/// `line` for an optional value; empty results become `None`.
pub fn opt_line(s: Option<&str>) -> Option<String> {
    s.map(line).filter(|v| !v.is_empty())
}

/// The longest prefix of `s` with at most `max` bytes, cut at a character boundary.
pub fn cut_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or("")
}

/// A safe file name taken from a message: only the part after the last `/` or `\`, NFC, no control
/// characters, no leading dots or spaces, at most `MAX_FILENAME` bytes with the extension kept.
/// `None` when nothing usable remains (empty, `.`, `..`).
pub fn filename(raw: &str) -> Option<String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let nfc: String = base.nfc().filter(|c| !c.is_control()).collect();
    let name = nfc
        .trim()
        .trim_start_matches(['.', ' '])
        .trim_end()
        .to_string();
    if name.is_empty() {
        return None;
    }
    if name.len() <= MAX_FILENAME {
        return Some(name);
    }
    let (stem, ext) = split_ext(&name);
    let ext_len = ext.map_or(0, |e| e.len() + 1);
    if ext_len >= MAX_FILENAME / 2 {
        return Some(cut_bytes(&name, MAX_FILENAME).to_string());
    }
    let stem = cut_bytes(stem, MAX_FILENAME - ext_len).trim_end();
    Some(match ext {
        Some(e) => format!("{stem}.{e}"),
        None => stem.to_string(),
    })
}

/// Stem and extension (without the dot) of a file name; a leading dot does not start an extension.
pub fn split_ext(name: &str) -> (&str, Option<&str>) {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => {
            (name.get(..i).unwrap_or(name), name.get(i + 1..))
        }
        _ => (name, None),
    }
}

/// Makes the names of one mail unique: the second `a.pdf` becomes `a_2.pdf`, the third `a_3.pdf`,
/// in order, cut so that the name stays within `MAX_FILENAME`. Comparison ignores case (Unicode),
/// as file systems often do. Taken names are kept in a set, and each name remembers the last
/// number it reached, so many equal names do not make the work quadratic.
pub fn unique(names: &[String]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::with_capacity(names.len());
    // per name as given: the last number tried; every candidate up to it is taken
    let mut last: HashMap<&str, usize> = HashMap::new();
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let mut n = last.get(name.as_str()).copied().unwrap_or(1);
        let mut candidate = numbered(name, n);
        while seen.contains(&candidate.to_lowercase()) {
            n += 1;
            candidate = numbered(name, n);
        }
        last.insert(name.as_str(), n);
        seen.insert(candidate.to_lowercase());
        out.push(candidate);
    }
    out
}

/// `name` itself for `n` = 1, else `name` with `_n` before its extension, the stem cut so that the
/// result stays within `MAX_FILENAME`.
fn numbered(name: &str, n: usize) -> String {
    if n <= 1 {
        return name.to_string();
    }
    let (stem, ext) = split_ext(name);
    let suffix = format!("_{n}");
    let ext_len = ext.map_or(0, |e| e.len() + 1);
    // keep the result within MAX_FILENAME
    let stem = cut_bytes(stem, MAX_FILENAME.saturating_sub(ext_len + suffix.len()));
    match ext {
        Some(e) => format!("{stem}{suffix}.{e}"),
        None => format!("{stem}{suffix}"),
    }
}

/// A file name extension for a media type, for parts without a name.
pub fn extension(media_type: &str) -> &'static str {
    match media_type {
        "message/rfc822" | "message/global" => "eml",
        "application/pdf" => "pdf",
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/tiff" => "tif",
        "text/plain" => "txt",
        "text/html" => "html",
        "text/calendar" => "ics",
        "text/csv" => "csv",
        "application/zip" => "zip",
        "application/msword" => "doc",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "application/vnd.oasis.opendocument.text" => "odt",
        "application/vnd.oasis.opendocument.spreadsheet" => "ods",
        _ => "bin",
    }
}

/// Percent-encodes everything except the unreserved characters of RFC 3986.
pub fn percent(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A link target usable inside `<…>` in Markdown: `<`, `>`, whitespace and control characters
/// are percent-encoded.
pub fn link_target(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '<' || c == '>' || c.is_whitespace() || c.is_control() {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Text usable as the label of a Markdown link or image: one line, without `[`, `]` and `\`.
pub fn label(s: &str) -> String {
    line(&s.replace(['[', ']', '\\'], ""))
}

/// Decodes `%XX` escapes (for `cid:` URLs, RFC 2392); invalid escapes stay as they are.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (
                bytes.get(i + 1).and_then(|b| hex(*b)),
                bytes.get(i + 2).and_then(|b| hex(*b)),
            )
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    char::from(b)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

/// A Content-ID or `cid:` reference in the form used for matching: brackets and the `cid:` prefix
/// removed, percent escapes decoded, trimmed, lower case.
pub fn content_id(s: &str) -> String {
    let s = s.trim();
    let s = if s.len() >= 4 && s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("cid:")) {
        s.get(4..).unwrap_or("")
    } else {
        s
    };
    let s = percent_decode(s);
    s.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_lowercase()
}
