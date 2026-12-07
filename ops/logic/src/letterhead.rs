//! Letterheads: `mail:Letterhead` holds an HTML frame (and optionally a text frame) with the slot
//! `{{ content }}` where the text of a mail goes; its files (`mail:LetterheadFile`: images,
//! stylesheets, fonts) are named in the frame by their `name`. A draft points to one through
//! `letterhead`; `send` and `depositPreview` build the message in it. The hook `checkLetterhead`
//! refuses a letterhead that could never frame a mail.

use serde_json::{Map, Value, json};

use i3cm_text::compose::{self, Assets, Body, ErrorKind, Format, Images, Letterhead};

use crate::import::part;
use crate::{Host, LETTERHEAD, LETTERHEAD_FILE, error};

fn bad(id: Option<&Value>, description: &str) -> String {
    error(
        "mail.bad_letterhead",
        description,
        json!({ "id": id, "hint": "write the frame as HTML with {{ content }} where the text goes; it takes no other values" }),
    )
}

/// Whether `html` and `txt` make a usable frame: both use `{{ content }}` (`txt` when given), both
/// parse as templates, they ask for no value but `content` (a mail has no data to fill them), and
/// the frame renders with its images embedded: no remote image, stylesheet or CSS reference.
pub fn check_frame(html: &str, txt: Option<&str>) -> Result<(), String> {
    let lh = Letterhead::new(html, txt).map_err(|e| e.message)?;
    let mut body = Body::new(Format::Md, "");
    body.letterhead = Some(lh);
    let names = body.fields().map_err(|e| e.message)?;
    if !names.is_empty() {
        return Err(format!(
            "the letterhead asks for values a mail does not give: {}",
            names.join(", ")
        ));
    }
    if has_svg_data_url(html) {
        return Err(format!("an inline image (data: URL): {SVG_UNSUPPORTED}"));
    }
    probe(body)
}

/// Whether `html` holds an SVG image as a `data:` URL (in `src`, `srcset`, a style or CSS
/// `url()`), also written with character references, percent or CSS escapes, any case or with
/// blanks after `data:`. The builder would drop such an image without a word.
pub fn has_svg_data_url(html: &str) -> bool {
    // blanks and control characters inside a URL are dropped by browsers: so here too
    let plain: String = unescape(html)
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && !c.is_control())
        .collect();
    let mut rest = plain.as_str();
    while let Some(i) = rest.find("data:") {
        rest = &rest[i + 5..];
        if rest
            .trim_start_matches(['"', '\''])
            .starts_with("image/svg")
        {
            return true;
        }
    }
    false
}

/// `html` lower-cased with the escapes that may hide `data:image/svg+xml` resolved: HTML character
/// references (numeric and the named ones for `:`, `/`, `+`, tab and line break), percent escapes and CSS escapes
/// (`\3a `). Twice, for escapes of escapes.
fn unescape(html: &str) -> String {
    let mut s = html.to_ascii_lowercase();
    for _ in 0..2 {
        s = s
            .replace("&colon;", ":")
            .replace("&sol;", "/")
            .replace("&plus;", "+")
            .replace("&tab;", "\t")
            .replace("&newline;", "\n")
            .replace("&amp;", "&");
        s = decode_numeric(&s);
    }
    s
}

/// Resolves `&#NN;`, `&#xHH;`, `%HH` and CSS `\HH` escapes (the CSS one with an optional blank
/// after it); unknown ones stay as they are.
fn decode_numeric(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let (code, len) = if c == b'&' && b.get(i + 1) == Some(&b'#') {
            let hex = b.get(i + 2) == Some(&b'x');
            let start = i + 2 + usize::from(hex);
            let end = (start..b.len().min(start + 8))
                .find(|&j| {
                    !(if hex {
                        b[j].is_ascii_hexdigit()
                    } else {
                        b[j].is_ascii_digit()
                    })
                })
                .unwrap_or(b.len().min(start + 8));
            let n = if end > start {
                u32::from_str_radix(&s[start..end], if hex { 16 } else { 10 }).ok()
            } else {
                None
            };
            let semi = usize::from(b.get(end) == Some(&b';'));
            (n, end + semi - i)
        } else if c == b'%'
            && b.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
            && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
        {
            (u32::from_str_radix(&s[i + 1..i + 3], 16).ok(), 3)
        } else if c == b'\\' && b.get(i + 1).is_some_and(u8::is_ascii_hexdigit) {
            let end = (i + 1..b.len().min(i + 7))
                .find(|&j| !b[j].is_ascii_hexdigit())
                .unwrap_or(b.len().min(i + 7));
            let blank = usize::from(b.get(end) == Some(&b' '));
            (
                u32::from_str_radix(&s[i + 1..end], 16).ok(),
                end + blank - i,
            )
        } else {
            (None, 0)
        };
        match code.and_then(char::from_u32) {
            Some(ch) => {
                out.push(ch.to_ascii_lowercase());
                i += len;
            }
            None => {
                let ch = s[i..].chars().next().unwrap_or_default();
                out.push(ch);
                i += ch.len_utf8().max(1);
            }
        }
    }
    out
}

/// A tiny PNG standing in for images the frame names but the check does not have.
const PNG_1X1: [u8; 68] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5, 0x1c, 0x0c,
    0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0x00, 0x00,
    0x00, 0x06, 0x00, 0x02, 0x30, 0x81, 0xd0, 0x2f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

/// What the module says about SVG images: the builder is built without rasterizing them.
pub const SVG_UNSUPPORTED: &str = "SVG images are not supported; use PNG or JPEG";

/// Whether a file name or media type is that of an SVG image.
pub fn is_svg(name: &str, media_type: Option<&str>) -> bool {
    let n = name.trim().to_ascii_lowercase();
    n.ends_with(".svg")
        || n.ends_with(".svgz")
        || media_type.is_some_and(|m| m.trim().to_ascii_lowercase().starts_with("image/svg"))
}

/// Renders the frame with empty content and embedded images, standing in for every file it names
/// that is missing (the files are checked when a mail is built): a remote reference, or any other
/// refusal of the builder, makes the frame unusable.
fn probe(mut body: Body) -> Result<(), String> {
    body.images = Images::Embed;
    let mut assets = Assets::default();
    // every round adds one missing file; a frame names at most 100 images and some stylesheets
    for _ in 0..256 {
        let e = match compose::render(&body, &Value::Null, &assets) {
            Ok(_) => return Ok(()),
            Err(e) => e,
        };
        // only a missing file is stood in for; a remote reference, or anything else, refuses
        let missing = e.kind == ErrorKind::Asset && e.message.ends_with("is not among the assets");
        let m = e.message.as_str();
        if e.kind == ErrorKind::Asset && m.contains("is an SVG image") {
            return Err(format!(
                "{}: {SVG_UNSUPPORTED}",
                m.split(": ").next().unwrap_or(m)
            ));
        }
        let image = |name: &str, assets: &mut Assets| -> Result<(), String> {
            if is_svg(name, None) {
                return Err(format!("image {name}: {SVG_UNSUPPORTED}"));
            }
            assets.insert(name, PNG_1X1.to_vec(), Some("image/png".into()));
            Ok(())
        };
        if !missing {
            return Err(e.message);
        } else if let Some(name) = m
            .rfind("CSS url(")
            .and_then(|i| m[i + 8..].strip_suffix("): is not among the assets"))
        {
            image(name, &mut assets)?;
        } else if let Some(name) = m
            .strip_prefix("image ")
            .and_then(|r| r.strip_suffix(": is not among the assets"))
        {
            image(name, &mut assets)?;
        } else if let Some(name) = m
            .strip_prefix("stylesheet ")
            .and_then(|r| r.strip_suffix(" is not among the assets"))
        {
            assets.insert(name, Vec::new(), Some("text/css".into()));
        } else {
            return Err(e.message);
        }
    }
    Err("the letterhead names too many files".into())
}

/// `checkLetterhead`: hook before every create and update of a `mail:Letterhead`. It needs a
/// non-empty `name`, and the frame as it will be after the operation (written values over the
/// stored ones) must pass `check_frame` (no remote references among them), else
/// `mail.bad_letterhead`.
pub fn check_letterhead(host: &dyn Host, params: &Value) -> Result<Value, String> {
    // a file of a letterhead: no SVG image, by its name (written, else stored) or by the media type
    // of its content (hook on content; the stored one is checked again when a mail is built)
    let op = params.get("op");
    if params.get("on").and_then(Value::as_str) == Some("content") {
        let media = op.and_then(|o| o.get("mediaType")).and_then(Value::as_str);
        let name = op
            .and_then(|o| o.get("filename"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if is_svg(name, media) {
            return Err(bad(
                params.get("id"),
                &format!(
                    "file {}: {SVG_UNSUPPORTED}",
                    if name.is_empty() {
                        media.unwrap_or_default()
                    } else {
                        name
                    }
                ),
            ));
        }
        return Ok(json!({}));
    }
    if let Some(f) = op
        .and_then(|o| o.get("types"))
        .and_then(|t| t.get(LETTERHEAD_FILE))
        .and_then(Value::as_object)
    {
        let stored = || {
            params
                .get("id")
                .and_then(Value::as_str)
                .and_then(|i| host.get_as_system(i).ok())
                .and_then(|v| {
                    part(&v, LETTERHEAD_FILE)
                        .and_then(|a| a.get("name"))
                        .and_then(Value::as_str)
                        .map(String::from)
                })
        };
        let name = match f.get("name") {
            Some(n) => n.as_str().map(String::from),
            None if op.and_then(|o| o.get("op")).and_then(Value::as_str) == Some("update") => {
                stored()
            }
            None => None,
        };
        if let Some(n) = name.filter(|n| is_svg(n, None)) {
            return Err(bad(
                params.get("id"),
                &format!("file {n}: {SVG_UNSUPPORTED}"),
            ));
        }
        return Ok(json!({}));
    }
    let Some(written) = params
        .get("op")
        .and_then(|o| o.get("types"))
        .and_then(|t| t.get(LETTERHEAD))
        .and_then(Value::as_object)
    else {
        return Ok(json!({}));
    };
    let creating = params
        .get("op")
        .and_then(|o| o.get("op"))
        .and_then(Value::as_str)
        == Some("create");
    if !creating
        && !written.contains_key("html")
        && !written.contains_key("txt")
        && !written.contains_key("name")
    {
        return Ok(json!({}));
    }
    let id = params.get("id");
    let stored: Map<String, Value> = if creating {
        Map::new()
    } else {
        id.and_then(Value::as_str)
            .and_then(|i| host.get(i).ok())
            .and_then(|v| part(&v, LETTERHEAD).cloned())
            .unwrap_or_default()
    };
    let value = |k: &str| match written.get(k) {
        Some(v) => v.as_str().map(String::from),
        None => stored.get(k).and_then(Value::as_str).map(String::from),
    };
    if (creating || written.contains_key("name"))
        && written
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|n| n.trim().is_empty())
    {
        return Err(bad(id, "a letterhead needs a name"));
    }
    let html = value("html").ok_or_else(|| bad(id, "a letterhead needs html"))?;
    let txt = value("txt").filter(|t| !t.trim().is_empty());
    check_frame(&html, txt.as_deref()).map_err(|e| bad(id, &e))?;
    Ok(json!({}))
}
