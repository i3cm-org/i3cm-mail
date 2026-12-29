//! Letterheads. A letterhead is a template series of the module `tpl` (`tpl:Template`) of `kind`
//! `letterhead` (`tpl` 0.5.0-alpha.3 and later), or of `kind` `other` marked with the part type
//! `mail:LetterheadSeries` (series made before `tpl` had the kind). Each published edition
//! (`tpl:Edition`) holds the HTML frame as its content, with the slot `{{ content }}` where the
//! text of a mail goes; its assets (`tpl:Asset`) are the files the frame names by their `name`
//! (images, stylesheets, fonts), and the asset `letterhead.txt`, when there is one, is the frame of
//! the text part. A draft points to the series through `letterheadSeries`; `send` and
//! `depositPreview` build the message in the edition in force (`current`), and `send` records the
//! edition it used in `letterheadEdition`. The hook `checkLetterheadSeries` lets a draft point
//! only to such a series with an edition in force that the writer may read.
//!
//! `mail:Letterhead` and `mail:LetterheadFile` of earlier versions are kept for the stock:
//! `prepareStock` (phases `letterheads` and `letterheadDrafts`) makes a series with a published
//! first edition of each, in the room `letterheads` below the room `tpl`, records it at the
//! letterhead (`convertedTo`, written only by the module), and moves the drafts to it. The hook
//! `checkLetterhead` still checks them.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use i3cm_text::compose::{self, Assets, Body, ErrorKind, Format, Images, Letterhead};

use crate::freeze::refs;
use crate::import::{MAX_ORIGINAL, part};
use crate::send::{Frame, MAX_LETTERHEAD_FILES};
use crate::{
    Host, LETTERHEAD, LETTERHEAD_FILE, LETTERHEAD_SERIES, LINK_LETTERHEAD, LINK_LETTERHEAD_SERIES,
    LINK_PARENT, LINK_TPL_ASSET_EDITION, LINK_TPL_EDITION_TEMPLATE, MAIL, ROOM, TPL_ASSET,
    TPL_EDITION, TPL_RETIRED, TPL_TEMPLATE, error,
};

/// The name of the asset of an edition that is the frame of the text part.
pub const TEXT_FRAME: &str = "letterhead.txt";
/// The technique a letterhead edition is given: `tpl` requires one, and no drone renders a
/// letterhead (mail builds the message itself).
pub const EDITION_ENGINE: &str = "typst";
pub const EDITION_OUTPUT: &str = "pdf";
/// The room of the module `tpl`, and the room below it that the series made from letterheads of
/// earlier versions go to (made by `prepareStock` when it is missing). Whoever sends with a
/// letterhead reads the series there: `tpl:user` assigned at that room.
pub const TPL_ROOM: &str = "tpl";
pub const LETTERHEAD_ROOM: &str = "letterheads";
/// The kinds of a series that may carry the mark `mail:LetterheadSeries`: `letterhead` (since
/// `tpl` 0.5.0-alpha.3, where the mark is not needed) and `other` (series marked before).
pub const SERIES_KINDS: [&str; 2] = ["other", "letterhead"];
/// The kind of a template series that is a letterhead (`tpl` 0.5.0-alpha.3 and later).
pub const LETTERHEAD_KIND: &str = "letterhead";

/// Whether a series, as the carrier reads it, is a letterhead: a `tpl:Template` of kind
/// `letterhead`, or of kind `other` (also without a kind) carrying the mark `mail:LetterheadSeries`
/// (series marked before `tpl` had the kind). Any other kind is none, marked or not.
pub(crate) fn is_letterhead_series(sv: &Value) -> bool {
    let Some(t) = part(sv, TPL_TEMPLATE) else {
        return false;
    };
    match t.get("kind").and_then(Value::as_str).unwrap_or("other") {
        LETTERHEAD_KIND => true,
        "other" => carries(sv, LETTERHEAD_SERIES),
        _ => false,
    }
}
/// Most assets the view of an edition names (and `tpl:publish` reads): the text frame counts.
pub const MAX_ASSETS: usize = 100;
/// What a reader of a letterhead needs, for the hints.
const READ_HINT: &str = "the sender needs read on the letterhead series, its editions and assets: assign tpl:user at the room of the series (by default the room letterheads below tpl)";
/// Most letterheads of earlier versions one call of `prepareStock` brings over.
pub const CONVERT_MAX: usize = 5;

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
/// `mail.bad_letterhead`. Before a link of `mail:LetterheadFile.letterhead` (a part link) it
/// refuses an object the module keeps (`guard::kept_part`, `mail.module_only`) for anyone but the
/// module: deleting the letterhead would delete it without its own delete hooks.
pub fn check_letterhead(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("on").and_then(Value::as_str) == Some("link") {
        if params.get("phase").and_then(Value::as_str) == Some("before")
            && params.get("end").and_then(Value::as_str) == Some("letterhead")
            && crate::guard::new_end(params) != Some("id")
            && let Some(id) = params.get("id").and_then(Value::as_str)
            && !host.is_system()?
            && crate::guard::kept_part(host, id)
        {
            return Err(crate::guard::kept_part_error(id, "letterhead"));
        }
        return Ok(json!({}));
    }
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
    // the series a letterhead was brought over to is the module's record
    if written.contains_key("convertedTo") && !host.is_system()? {
        return Err(module_only(
            params.get("id").unwrap_or(&Value::Null),
            "the series a letterhead was brought over to is written only by the module",
            "prepareStock records it when it brings the letterhead over",
        ));
    }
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

/// Whether a view carries the part type `t` (also one without attributes).
pub(crate) fn carries(view: &Value, t: &str) -> bool {
    view.get("parts")
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter()
                .any(|p| p.get("type").and_then(Value::as_str) == Some(t))
        })
}

fn bad_series(id: &str, description: &str) -> String {
    error(
        "mail.bad_letterhead",
        description,
        json!({ "letterhead": id, "hint": "link a template series of kind letterhead (or one of kind other marked mail:LetterheadSeries) with a published edition: HTML with {{ content }} as its file, the files it names as assets" }),
    )
}

/// A letterhead the caller cannot read, naming the right that is missing.
pub(crate) fn unreadable(id: Option<&str>) -> String {
    unreadable_what(id, "the letterhead of the draft cannot be read")
}

/// `unreadable` with its own description (an edition the mail was built in).
fn unreadable_what(id: Option<&str>, description: &str) -> String {
    error(
        "mail.bad_letterhead",
        description,
        json!({ "letterhead": id, "missing": "read@tpl:Template", "hint": READ_HINT }),
    )
}

/// The right a writer or sender needs on a letterhead series.
pub const READ_SERIES: &str = "read@tpl:Template";

/// Why a series cannot frame new drafts, as the carrier reads it: not a `tpl:Template` of a
/// letterhead (kind `letterhead`, or kind `other` with the mark), no edition in force, or retired.
pub(crate) fn series_refusal(sv: &Value) -> Option<&'static str> {
    if !is_letterhead_series(sv) {
        return Some("the template series is not a letterhead");
    }
    if refs(sv, "current").is_empty() {
        return Some("the letterhead has no published edition");
    }
    if carries(sv, TPL_RETIRED) {
        return Some("the letterhead is retired");
    }
    None
}

/// The text of `bytes`, or `mail.bad_letterhead` for the series `id`.
fn utf8(id: &str, bytes: Vec<u8>, what: &str) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| bad_series(id, &format!("{what} is not UTF-8 text")))
}

/// The series of a letterhead a draft points to, built into a frame. The caller must read the
/// series (`read@tpl:Template`, asked first; else `mail.bad_letterhead` naming that right, without
/// the id). Whether it is a series and which edition is in force is read as the carrier, since a
/// sender with `tpl:user` at the series' room need not see the mark. The series must still be a
/// letterhead (kind `letterhead`, or kind `other` with the mark); a retired one, or one without
/// an edition in force while the mail keeps the edition it was built in, still frames it. The edition, its content
/// and its assets are read in the caller's identity: the edition `keep` when it is an edition of
/// that series (the one the mail was built in before; one the caller cannot read is an error, not
/// a reason to take another), else the edition in force. Its content is the HTML frame, the asset
/// `letterhead.txt` the text frame, the other assets (`role` other than `attachment`) the files
/// the frame names. `mail.bad_letterhead` when it is no series, has no edition in force, or the
/// frame is not usable.
pub(crate) fn series_frame(
    host: &dyn Host,
    series: &str,
    keep: Option<&str>,
) -> Result<Frame, String> {
    if !host.is_system()? && !host.may(series, READ_SERIES)? {
        return Err(unreadable(None));
    }
    let sv = host.get_as_system(series).map_err(|_| unreadable(None))?;
    let Some(t) = part(&sv, TPL_TEMPLATE) else {
        return Err(bad_series(
            series,
            "the letterhead of the draft is not a template series",
        ));
    };
    // a series whose kind was changed meanwhile is no letterhead any more (one of kind other
    // keeps being one by its mark, which only the module takes off)
    if !is_letterhead_series(&sv) {
        return Err(bad_series(
            series,
            "the template series is not a letterhead",
        ));
    }
    let name = t
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let kept = match keep {
        Some(e) => {
            let ev = host.get(e).map_err(|_| {
                unreadable_what(None, "the edition the mail was built in cannot be read")
            })?;
            refs(&ev, "template")
                .iter()
                .any(|s| s == series)
                .then(|| (e.to_string(), ev))
        }
        None => None,
    };
    let (edition, ev) = match kept {
        Some(k) => k,
        None => {
            let Some(e) = refs(&sv, "current").into_iter().next() else {
                return Err(bad_series(
                    series,
                    "the letterhead has no published edition",
                ));
            };
            let ev = host.get(&e).map_err(|_| unreadable(None))?;
            (e, ev)
        }
    };
    if part(&ev, TPL_EDITION).is_none() || !ev.get("content").is_some_and(Value::is_object) {
        return Err(bad_series(
            series,
            "the edition of the letterhead has no HTML frame",
        ));
    }
    let html = utf8(
        series,
        host.content(&edition).map_err(crate::send::too_large)?,
        "the frame",
    )?;
    let assets_ids = refs(&ev, "assets");
    let truncated = ev
        .get("referencesTruncated")
        .and_then(Value::as_array)
        .is_some_and(|t| t.iter().any(|x| x.as_str() == Some("assets")));
    if truncated || assets_ids.len() > MAX_ASSETS {
        return Err(bad_series(
            series,
            "the letterhead has more files than one message takes",
        ));
    }
    let mut assets = Assets::default();
    let mut txt: Option<String> = None;
    let mut size = 0;
    for a in assets_ids {
        let av = host.get(&a).map_err(|_| unreadable(None))?;
        let Some(aa) = part(&av, TPL_ASSET) else {
            continue;
        };
        if aa.get("role").and_then(Value::as_str) == Some("attachment") {
            continue;
        }
        let c = av.get("content").filter(|c| c.is_object());
        let (Some(n), Some(c)) = (aa.get("name").and_then(Value::as_str), c) else {
            continue;
        };
        let media = c.get("mediaType").and_then(Value::as_str).map(String::from);
        if n == TEXT_FRAME {
            txt = Some(utf8(
                series,
                host.content(&a).map_err(crate::send::too_large)?,
                "the text frame",
            )?);
            continue;
        }
        if is_svg(n, media.as_deref()) {
            return Err(bad_series(series, &format!("file {n}: {SVG_UNSUPPORTED}")));
        }
        if assets.get(n).is_some() {
            return Err(bad_series(
                series,
                &format!(
                    "two files of the letterhead have the name {}",
                    compose::normalize_name(n)
                ),
            ));
        }
        let data = host.content(&a).map_err(crate::send::too_large)?;
        size += data.len();
        if size > MAX_ORIGINAL {
            return Err(error(
                "mail.too_large",
                "the files of the letterhead are larger than module code can write",
                json!({ "letterhead": series, "limit": MAX_ORIGINAL, "hint": "use smaller images" }),
            ));
        }
        assets.insert(n, data, media);
    }
    let txt = txt.filter(|t| !t.trim().is_empty());
    check_frame(&html, txt.as_deref()).map_err(|e| bad_series(series, &e))?;
    let letterhead =
        Letterhead::new(&html, txt.as_deref()).map_err(|e| bad_series(series, &e.message))?;
    Ok(Frame {
        name,
        letterhead,
        assets,
        edition: Some(edition),
    })
}

fn module_only(id: &Value, what: &str, hint: &str) -> String {
    error("mail.module_only", what, json!({ "id": id, "hint": hint }))
}

/// `checkLetterheadSeries`: hook in phase `before`.
///
/// * Linking a mail to a series (`letterheadSeries`): the writer must read the series
///   (`read@tpl:Template`; the module's carrier, bringing drafts over, is not asked), else
///   `mail.bad_letterhead` "cannot be read", whatever the series is; then, as the carrier reads it,
///   the series must be a `tpl:Template` of kind `letterhead`, or of kind `other` carrying
///   `mail:LetterheadSeries`, with an edition in force (`current`), not retired
///   (`series_refusal`), else `mail.bad_letterhead`. That only a draft gets one, `checkMail`
///   checks at the end of the order.
/// * Linking `letterheadEdition` of a mail is the module's alone (`mail.module_only`); unlinking
///   it is free.
/// * Deleting at the mark (`delete` hooks of `mail:LetterheadSeries`): taking the mark off a
///   series (`detach`) is the module's alone (`mail.module_only`; a letterhead ends with
///   `tpl:retire`), and deleting a series that carries it needs `delete@tpl:Template` on it, so a
///   right on the mark alone never deletes a series.
pub fn check_letterhead_series(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = params.get("id").cloned().unwrap_or(Value::Null);
    match params.get("on").and_then(Value::as_str) {
        Some("delete") => return check_mark_delete(host, params, &id),
        Some("create") => return check_mark_kind(host, params, &id),
        Some("link") => {}
        _ => return Ok(json!({})),
    }
    match params.get("end").and_then(Value::as_str).unwrap_or("") {
        "letterheadEdition" if !host.is_system()? => Err(module_only(
            &id,
            "the edition a mail was built in is written only by the module",
            "send records it when it builds the message in the letterhead",
        )),
        "letterheadSeries" => {
            let Some(series) = params.get("other").and_then(Value::as_str) else {
                return Ok(json!({}));
            };
            // the writer's right first: nothing about a series it cannot read
            if !host.is_system()? && !host.may(series, READ_SERIES)? {
                return Err(unreadable(None));
            }
            let sv = host.get_as_system(series).map_err(|_| unreadable(None))?;
            if let Some(why) = series_refusal(&sv) {
                return Err(bad_series(series, why));
            }
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}

/// The `create` hooks of the mark (attaching it, or a series made with it): the series must be of
/// a letterhead kind (`SERIES_KINDS`), as the order writes it or, attached to an existing series,
/// as the carrier reads it; else `mail.bad_letterhead`.
fn check_mark_kind(host: &dyn Host, params: &Value, id: &Value) -> Result<Value, String> {
    let written = params
        .pointer(&format!("/op/types/{}", TPL_TEMPLATE.replace('/', "~1")))
        .and_then(|t| t.get("kind"))
        .and_then(Value::as_str)
        .map(String::from);
    // a series made with the mark in one operation without a kind has `tpl`'s default; the kernel
    // lets the mark only onto a series (`@requires`), so one that is none is not this hook's
    let stored = || {
        id.as_str().map_or(Some("other".to_string()), |i| {
            host.get_as_system(i).ok().and_then(|v| {
                part(&v, TPL_TEMPLATE).map(|t| {
                    t.get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("other")
                        .to_string()
                })
            })
        })
    };
    let kind = written.or_else(stored);
    match kind {
        Some(k) if !SERIES_KINDS.contains(&k.as_str()) => Err(error(
            "mail.bad_letterhead",
            "only a template series of kind other or letterhead can be a letterhead",
            json!({ "letterhead": id, "kind": k, "hint": "make the series of kind letterhead (it needs no mark), or mark a series of kind other; the letterhead editor needs tpl:user (or tpl:author) at the room of the series to see it" }),
        )),
        _ => Ok(json!({})),
    }
}

/// The `delete` hooks of the mark: see `check_letterhead_series`.
fn check_mark_delete(host: &dyn Host, params: &Value, id: &Value) -> Result<Value, String> {
    if host.is_system()? {
        return Ok(json!({}));
    }
    let detach = params.pointer("/op/op").and_then(Value::as_str) == Some("detach");
    if detach {
        return Err(module_only(
            id,
            "the mark of a letterhead is taken off only by the module",
            "retire the series with tpl:retire to end its use as a letterhead",
        ));
    }
    let may = match id.as_str() {
        Some(i) => host.may(i, "delete@tpl:Template")?,
        None => false,
    };
    if !may {
        return Err(error(
            "rights.denied",
            "deleting a letterhead series needs the right to delete the template series",
            json!({ "id": id, "art": "delete@tpl:Template", "hint": "an author of the series (tpl:author) deletes it" }),
        ));
    }
    Ok(json!({}))
}

/// The room `letterheads` below the room `tpl` (which lies directly below the root room, beside
/// the module rooms), as the carrier sees it: `Ok(Some(id))`; of several (two runs made one each)
/// the one with the smallest id, so every run takes the same. When it is missing it is made in an
/// order of the carrier (a room cannot be written in a transaction) and `Ok(None)` comes back: the
/// series go into it from the next call on, once that order is committed (a transaction may not
/// use what the open order wrote).
fn letterhead_room(host: &dyn Host) -> Result<Option<String>, String> {
    let missing = || {
        error(
            "mail.no_room",
            "the room of the module tpl is not known",
            json!({ "room": TPL_ROOM, "hint": "activate the module tpl in the tenant: its rooms are made then" }),
        )
    };
    let below = |name: &str, parent: Option<&str>| -> Result<Option<String>, String> {
        let found = host.query_as_system(
            ROOM,
            &json!({ "where": format!("name = '{name}'"), "limit": 20, "references": true }),
        )?;
        let (page, _) = crate::import::items(&found);
        Ok(page
            .iter()
            .filter(|r| parent.is_none_or(|p| refs(r, "parent").iter().any(|x| x == p)))
            .filter_map(|r| r.get("id").and_then(Value::as_str).map(String::from))
            .min())
    };
    let mail_room = crate::work::room_id(host, crate::work::MODULE_ROOM)?;
    let root = refs(&host.get_as_system(&mail_room)?, "parent")
        .into_iter()
        .next();
    let tpl = below(TPL_ROOM, root.as_deref())?.ok_or_else(missing)?;
    if let Some(r) = below(LETTERHEAD_ROOM, Some(&tpl))? {
        return Ok(Some(r));
    }
    let r = crate::local_name("lhroom", &tpl);
    host.order_as_system(&json!([
        { "op": "create", "ref": r, "room": tpl, "types": { ROOM: { "name": LETTERHEAD_ROOM } } },
        { "op": "link", "reference": LINK_PARENT, "from": r, "to": tpl },
    ]))?;
    Ok(None)
}

/// What keeps a letterhead of an earlier version from becoming a series whose first edition `tpl`
/// publishes, checked before anything is written, since a refused call of `tpl:publish` aborts the
/// whole call. The checks are those of `tpl` for an edition (asset names set, unique and not
/// `template`, every asset readable, at most 100 assets with the text frame) and those of the
/// module for a frame (`check_frame`, no SVG, names unique as the builder compares them, none
/// called `letterhead.txt`). Answers the name, the frames and the files as `(id, name, view)`, the
/// names trimmed.
#[allow(clippy::type_complexity)]
fn convertible(
    host: &dyn Host,
    view: &Value,
) -> Result<(String, String, Option<String>, Vec<(String, String, Value)>), String> {
    let a = part(view, LETTERHEAD).ok_or("not a letterhead")?;
    let name = a
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("the letterhead has no name")?
        .to_string();
    let html = a
        .get("html")
        .and_then(Value::as_str)
        .filter(|h| !h.trim().is_empty())
        .ok_or("the letterhead has no html")?
        .to_string();
    let txt = a
        .get("txt")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
        .map(String::from);
    check_frame(&html, txt.as_deref())?;
    let ids = refs(view, "files");
    let truncated = view
        .get("referencesTruncated")
        .and_then(Value::as_array)
        .is_some_and(|t| t.iter().any(|x| x.as_str() == Some("files")));
    let room = MAX_ASSETS.min(MAX_LETTERHEAD_FILES + 1) - usize::from(txt.is_some());
    if truncated || ids.len() > room {
        return Err(format!(
            "the letterhead has more files than an edition takes ({room})"
        ));
    }
    let mut files: Vec<(String, String, Value)> = vec![];
    for f in ids {
        let fv = host
            .get_as_system(&f)
            .map_err(|_| format!("file {f} cannot be read"))?;
        let Some(fa) = part(&fv, LETTERHEAD_FILE) else {
            continue;
        };
        let Some(c) = fv.get("content").filter(|c| c.is_object()) else {
            continue;
        };
        let n = fa
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| c.get("filename").and_then(Value::as_str))
            .unwrap_or_default()
            .trim()
            .to_string();
        if n.is_empty() {
            return Err(format!("file {f} has no name"));
        }
        let media = c.get("mediaType").and_then(Value::as_str);
        if is_svg(&n, media) {
            return Err(format!("file {n}: {SVG_UNSUPPORTED}"));
        }
        let norm = compose::normalize_name(&n);
        if n == "template" || norm == "template" || n == TEXT_FRAME || norm == TEXT_FRAME {
            return Err(format!("file {n}: the name is reserved in an edition"));
        }
        if files
            .iter()
            .any(|(_, m, _)| *m == n || compose::normalize_name(m) == norm)
        {
            return Err(format!("two files of the letterhead have the name {norm}"));
        }
        files.push((f, n, fv));
    }
    Ok((name, html, txt, files))
}

/// The content operation for bytes an order of a transaction writes, inline (`base64`): a pickup
/// ticket module code makes (`put-upload`, `content-ticket`) lies in the open order and is not
/// valid in a transaction of its own (`ticket.invalid`).
fn inline_op(id: &str, data: &[u8], media: Option<&str>, filename: Option<&str>) -> Value {
    let mut op = json!({ "op": "content", "id": id, "base64": B64.encode(data) });
    if let Some(m) = media {
        op["mediaType"] = json!(m);
    }
    if let Some(f) = filename {
        op["filename"] = json!(f);
    }
    op
}

/// Why a letterhead of an earlier version was not brought over: refused before anything was
/// written (`Refused`, with the reason), or its transaction failed (`Failed`, the error).
enum NotOver {
    Refused(String),
    Failed(String),
}

/// Makes a series of `tpl` of one letterhead of an earlier version, as the carrier, in a
/// transaction of its own: it holds the letterhead and expects the version read (a parallel run
/// that brought it over first makes this one fail), makes the series (`kind` `letterhead`, the
/// letterhead's name and description; no mark: the kind makes it a letterhead, and `convertedTo`
/// keeps the run from bringing it over twice) in `room`, a draft edition
/// with the HTML frame as its content, the text frame as the asset `letterhead.txt` and every file
/// as an asset by its name (all contents inline: see `inline_op`), and records the series at the
/// letterhead (`convertedTo`). Then
/// `tpl:publish` makes the edition 1, in force (a call cannot run in a transaction of module
/// code). Answers the series, or why the letterhead was not brought over (nothing written then).
/// A refusal of `tpl:publish` aborts the whole call (the kernel's rule for calls); the series
/// stays with its draft edition, which the next call publishes (`waiting_draft`).
fn convert_one(
    host: &dyn Host,
    id: &str,
    view: &Value,
    room: &str,
    budget: &crate::work::Budget,
) -> Result<Result<String, NotOver>, String> {
    let (name, html, txt, files) = match convertible(host, view) {
        Ok(x) => x,
        Err(reason) => return Ok(Err(NotOver::Refused(reason))),
    };
    if !host.transactions() {
        return Err(crate::tx::not_offered());
    }
    let s = crate::local_name("lhs", id);
    let e = crate::local_name("lhe", id);
    let mut ops = vec![
        json!({ "op": "hold", "id": id }),
        json!({ "op": "create", "ref": s, "room": room,
            "types": { TPL_TEMPLATE: { "name": name, "kind": LETTERHEAD_KIND } } }),
        json!({ "op": "create", "ref": e, "room": room,
            "types": { TPL_EDITION: { "engine": EDITION_ENGINE, "output": EDITION_OUTPUT } } }),
        json!({ "op": "link", "reference": LINK_TPL_EDITION_TEMPLATE, "from": e, "to": s }),
        inline_op(
            &e,
            html.as_bytes(),
            Some("text/html"),
            Some("letterhead.html"),
        ),
    ];
    if let Some(d) = part(view, LETTERHEAD)
        .and_then(|a| a.get("description"))
        .and_then(Value::as_str)
        .filter(|d| !d.trim().is_empty())
    {
        ops.push(json!({ "op": "text", "id": s, "textType": "tpl:description", "content": d }));
    }
    let asset = |ops: &mut Vec<Value>, i: usize, name: &str| -> String {
        let r = crate::local_name(&format!("lha{i}"), id);
        ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { TPL_ASSET: { "name": name } } }));
        ops.push(json!({ "op": "link", "reference": LINK_TPL_ASSET_EDITION, "from": r, "to": e }));
        r
    };
    if let Some(t) = &txt {
        let r = asset(&mut ops, 0, TEXT_FRAME);
        ops.push(inline_op(
            &r,
            t.as_bytes(),
            Some("text/plain"),
            Some(TEXT_FRAME),
        ));
    }
    // the files' bytes, read as the carrier, inline (no ticket is valid in the transaction); at
    // most what a message takes of them
    let mut size = 0;
    for (i, (f, n, fv)) in files.iter().enumerate() {
        let data = host.content_as_system(f)?;
        size += data.len();
        if size > MAX_ORIGINAL {
            return Ok(Err(NotOver::Refused(format!(
                "the files of the letterhead are larger than one message takes ({MAX_ORIGINAL} bytes)"
            ))));
        }
        let r = asset(&mut ops, i + 1, n);
        let meta = |k: &str| fv.pointer(&format!("/content/{k}")).and_then(Value::as_str);
        ops.push(inline_op(&r, &data, meta("mediaType"), meta("filename")));
    }
    let mut first = json!({ "ops": ops });
    if let Some(v) = view.get("_version").and_then(Value::as_i64) {
        first["expectVersions"] = json!({ id: v });
    }
    let tx = host.begin_transaction_as_system(&json!({ "ttl": crate::tx::TTL_SECS }))?;
    let Some(tx) = tx.get("id").and_then(Value::as_str).map(String::from) else {
        return Err(error(
            "mail.order_result",
            "the kernel did not name the transaction it opened",
            json!({ "hint": "report this to the operator of the instance" }),
        ));
    };
    let written = (|| {
        let made = host.order_in_transaction_as_system(&tx, &first)?;
        let created = |r: &str| {
            made.get(r)
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| {
                    error(
                        "mail.order_result",
                        "the kernel named no id for an object the order created",
                        json!({ "ref": r, "hint": "run prepareStock again" }),
                    )
                })
        };
        let (series, edition) = (created(&s)?, created(&e)?);
        // the letterhead's lasting record that it is brought over (only the module writes it)
        host.order_in_transaction_as_system(
            &tx,
            &json!({ "ops": [ { "op": "update", "id": id, "types": { LETTERHEAD: { "convertedTo": series } } } ] }),
        )?;
        let mut retries = 0;
        loop {
            match host.end_transaction_as_system(&tx, &json!({})) {
                Err(e)
                    if retries < 1
                        && crate::mailbox::error_id(&e).as_deref() == Some("order.retry")
                        && !budget.spent(host) =>
                {
                    retries += 1;
                }
                Err(e) => return Err(e),
                Ok(_) => return Ok((series, edition)),
            }
        }
    })();
    let (series, edition) = match written {
        Ok(x) => x,
        Err(err) => {
            let _ = host.rollback_transaction_as_system(&tx);
            if crate::tx::busy(&err) {
                return Err(err);
            }
            return Ok(Err(NotOver::Failed(err)));
        }
    };
    publish_first(host, id, &series, &edition)?;
    Ok(Ok(series))
}

/// `tpl:publish` of the first edition of a series brought over, in the open order of the call. At
/// most one per call: once the open order wrote a publication, a later one meets objects a
/// transaction committed after the order began and the kernel answers `order.retry`, which aborts
/// the whole call. A refusal cannot be caught; it names the letterhead and the way past it.
fn publish_first(host: &dyn Host, id: &str, series: &str, edition: &str) -> Result<(), String> {
    host.call_as_system(
        "tpl:publish",
        &json!({ "template": series, "draft": edition }),
    )
    .map(|_| ())
    .map_err(|cause| {
        let c: Value = serde_json::from_str(&cause).unwrap_or(json!({ "description": cause }));
        error(
            "mail.letterhead_not_published",
            "tpl:publish refused the first edition of a letterhead; its series stays with the draft edition",
            json!({ "letterhead": id, "series": series, "error": c.get("error_id"),
                "hint": format!("call again: the next call publishes it; should tpl:publish refuse it again, mend the draft edition and publish it with tpl:publish, or pass it over with after: \"letterheads:{id}\"") }),
        )
    })
}

/// The draft edition a series brought over by `prepareStock` still waits with: the series has no
/// edition in force and exactly one edition, neither numbered nor frozen (as the carrier reads
/// them).
fn waiting_draft(host: &dyn Host, sv: &Value) -> Option<String> {
    if !refs(sv, "current").is_empty() {
        return None;
    }
    let editions = refs(sv, "editions");
    let [e] = editions.as_slice() else {
        return None;
    };
    let ev = host.get_as_system(e).ok()?;
    let draft = part(&ev, TPL_EDITION).is_some_and(|a| a.get("number").is_none_or(Value::is_null))
        && ev.get("frozen").and_then(Value::as_bool) != Some(true);
    draft.then(|| e.clone())
}

/// A kernel that does not let module code call `tpl:publish`.
fn no_call() -> String {
    error(
        "mail.no_call",
        "this kernel does not let the module call tpl:publish",
        json!({ "op": "tpl:publish", "hint": "activate the module tpl and run the module on a kernel that offers calls" }),
    )
}

/// Phase `letterheads` of `prepareStock`: one page (at most `CONVERT_MAX`) of the letterheads of
/// earlier versions (`@stockLetterhead`). One without `convertedTo` becomes a series of `tpl` with
/// a published first edition in the room `letterheads` below `tpl` (`convert_one`); one brought
/// over counts in `passed`; one whose series still waits with its only, draft edition (the call
/// that made it was aborted before or by its publication) has that edition published now; any
/// other series of it without an edition in force counts in `failed`. At most one publication
/// per call (`publish_first`): the page ends after it, so a call brings over one letterhead.
/// Only for a caller who
/// manages mailboxes (else every letterhead counts in `skipped`). One that cannot be brought over
/// (refused before writing, or its transaction failed) counts in `failed`, the first in
/// `firstFailure` (naming the letterhead only when the caller reads it), and the run goes on.
/// `next` goes on in the phase, then to `letterheadDrafts`.
pub(crate) fn convert_page(
    host: &dyn Host,
    after: &str,
    limit: usize,
    next_phase: Option<&str>,
) -> Result<Value, String> {
    let budget = crate::work::Budget::start(host);
    let mut q = json!({ "where": "@stockLetterhead", "limit": limit.min(CONVERT_MAX) });
    if !after.is_empty() {
        q["after"] = json!(after);
    }
    let (page, next) = crate::import::items(&host.query_as_system(LETTERHEAD, &q)?);
    let admin = page.is_empty() || crate::freeze::manages_mailboxes(host)?;
    let (mut done, mut skipped, mut passed, mut failed) = (0, 0, 0, 0);
    let mut first_failure: Option<Value> = None;
    let mut last: Option<String> = None;
    let mut stopped = false;
    let mut room: Option<String> = None;
    let mut made_room = false;
    let readable = |id: &str| host.get(id).is_ok();
    let refused = |id: &str, reason: &str| {
        if readable(id) {
            json!({ "letterhead": id, "error": "mail.bad_letterhead", "reason": reason })
        } else {
            json!({ "letterhead": null, "error": "mail.bad_letterhead" })
        }
    };
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if !admin {
            skipped += 1;
            last = Some(id.to_string());
            continue;
        }
        if last.is_some() && budget.spent(host) {
            stopped = true;
            break;
        }
        let view = match host.get_as_system(id) {
            Ok(v) => v,
            Err(e) => {
                last = Some(id.to_string());
                failed += 1;
                first_failure.get_or_insert_with(|| {
                    crate::mailbox::failure_entry(host, "letterhead", id, &e)
                });
                continue;
            }
        };
        if let Some(series) = part(&view, LETTERHEAD)
            .and_then(|a| a.get("convertedTo"))
            .and_then(Value::as_str)
        {
            last = Some(id.to_string());
            let sv = host.get_as_system(series).ok();
            let published = sv.as_ref().is_some_and(|v| !refs(v, "current").is_empty());
            let waiting = sv
                .as_ref()
                .filter(|v| is_letterhead_series(v))
                .and_then(|v| waiting_draft(host, v));
            if published {
                passed += 1;
            } else if let Some(edition) = waiting {
                // brought over, but its publication was lost (an aborted call): published now,
                // as the one publication of this call
                if !host.offers("tpl:publish") {
                    return Err(no_call());
                }
                publish_first(host, id, series, &edition)?;
                done += 1;
                stopped = true;
                break;
            } else {
                failed += 1;
                first_failure.get_or_insert_with(|| {
                    refused(
                        id,
                        "its series has no published edition: publish its draft edition with tpl:publish",
                    )
                });
            }
            continue;
        }
        if !host.offers("tpl:publish") {
            return Err(no_call());
        }
        let r = match &room {
            Some(r) => r.clone(),
            None => match letterhead_room(host)? {
                Some(r) => {
                    room = Some(r.clone());
                    r
                }
                // the room was made now: the page goes on with this letterhead in the next call
                None => {
                    made_room = true;
                    break;
                }
            },
        };
        match convert_one(host, id, &view, &r, &budget) {
            // one publication per call: the page ends after it
            Ok(Ok(_)) => {
                done += 1;
                last = Some(id.to_string());
                stopped = true;
                break;
            }
            Ok(Err(NotOver::Refused(reason))) => {
                failed += 1;
                first_failure.get_or_insert_with(|| refused(id, &reason));
            }
            Ok(Err(NotOver::Failed(e))) => {
                failed += 1;
                first_failure.get_or_insert_with(|| {
                    crate::mailbox::failure_entry(host, "letterhead", id, &e)
                });
            }
            // no room for a transaction now: the page ends before this letterhead
            Err(e) if crate::tx::busy(&e) => {
                stopped = true;
                break;
            }
            Err(e) => return Err(e),
        }
        last = Some(id.to_string());
    }
    let stopped = stopped || made_room;
    let next = match (stopped, last, next) {
        (true, Some(id), _) | (false, _, Some(id)) => Some(format!("letterheads:{id}")),
        (true, None, _) => Some(format!("letterheads:{after}")),
        _ => next_phase.map(|p| format!("{p}:")),
    };
    let mut out = json!({ "phase": "letterheads", "done": done, "skipped": skipped, "passed": passed,
        "failed": failed, "next": next });
    if made_room {
        out["madeRoom"] = json!(LETTERHEAD_ROOM);
    }
    if let Some(f) = first_failure {
        out["firstFailure"] = f;
    }
    Ok(out)
}

/// Phase `letterheadDrafts` of `prepareStock`: one page of the mails that still point to a
/// letterhead of an earlier version (`@onOldLetterhead`). A draft (not placed for sending, not
/// sent) whose letterhead was brought over (`convertedTo`) points to that series instead, as the
/// carrier; it needs a caller who may write the draft's mailbox (else `skipped`). Any other mail
/// keeps its link (`passed`): a mail built before is built again in the same frame. A draft whose
/// letterhead was not brought over yet counts in `skipped` too. A draft whose series can no longer
/// frame new drafts (its mark taken off, no edition in force, retired, gone: as
/// `checkLetterheadSeries` would refuse it) keeps its letterhead and counts in `failed`, the
/// first in `firstFailure` (`{mail, letterhead, reason}`); the others go on.
pub(crate) fn move_drafts(
    host: &dyn Host,
    after: &str,
    limit: usize,
    next_phase: Option<&str>,
) -> Result<Value, String> {
    let mut q = json!({ "where": "@onOldLetterhead", "limit": limit, "references": true });
    if !after.is_empty() {
        q["after"] = json!(after);
    }
    let (page, next) = crate::import::items(&host.query_as_system(MAIL, &q)?);
    let (mut done, mut skipped, mut passed, mut failed) = (0, 0, 0, 0);
    let mut first_failure: Option<Value> = None;
    let mut writable: Map<String, Value> = Map::new();
    let mut refusals: Map<String, Value> = Map::new();
    let mut ops: Vec<Value> = vec![];
    for item in &page {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let view = host.get_as_system(id)?;
        let Some(lh) = refs(&view, "letterhead").into_iter().next() else {
            passed += 1;
            continue;
        };
        let status = part(&view, MAIL)
            .and_then(|a| a.get("sendStatus"))
            .and_then(Value::as_str);
        if status != Some("draft")
            || crate::order::has_order(&view)
            || crate::order::is_sent(&view)
            || crate::freeze::is_frozen(&view)
        {
            passed += 1;
            continue;
        }
        let may = match crate::freeze::one_ref(&view, "mailbox") {
            Ok(Some(mb)) => match writable.get(&mb) {
                Some(v) => v.as_bool() == Some(true),
                None => {
                    let m = host.may(&mb, "write@mail:Mailbox")?;
                    writable.insert(mb, json!(m));
                    m
                }
            },
            Ok(None) => host.may(id, "write@mail:Mail")?,
            // a draft that points to two mailboxes (in the middle of an order): skipped, counted
            Err(_) => false,
        };
        let series = host.get_as_system(&lh).ok().and_then(|l| {
            part(&l, LETTERHEAD)
                .and_then(|a| a.get("convertedTo"))
                .and_then(Value::as_str)
                .map(String::from)
        });
        let (true, Some(series)) = (may, series) else {
            skipped += 1;
            continue;
        };
        // a series the hook would refuse would abort the whole order: asked before
        let refusal = refusals
            .entry(series.clone())
            .or_insert_with(|| match host.get_as_system(&series) {
                Ok(sv) => series_refusal(&sv).map_or(Value::Null, |r| json!(r)),
                Err(_) => json!("the letterhead series is gone"),
            })
            .clone();
        if let Some(reason) = refusal.as_str() {
            failed += 1;
            first_failure.get_or_insert_with(|| {
                // only what the caller reads is named
                let name = |o: &str| host.get(o).ok().map(|_| o.to_string());
                json!({ "mail": name(id), "letterhead": name(&lh), "reason": reason })
            });
            continue;
        }
        ops.push(
            json!({ "op": "unlink", "id": id, "end": "letterhead", "reference": LINK_LETTERHEAD }),
        );
        if refs(&view, "letterheadSeries").is_empty() {
            ops.push(json!({ "op": "link", "reference": LINK_LETTERHEAD_SERIES, "from": id, "to": series }));
        }
        done += 1;
    }
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    }
    let next = match next {
        Some(id) => Some(format!("letterheadDrafts:{id}")),
        None => next_phase.map(|p| format!("{p}:")),
    };
    let mut out = json!({ "phase": "letterheadDrafts", "done": done, "skipped": skipped,
        "passed": passed, "failed": failed, "next": next });
    if let Some(f) = first_failure {
        out["firstFailure"] = f;
    }
    Ok(out)
}
