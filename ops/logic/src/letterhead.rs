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
    error("mail.bad_letterhead", description, json!({ "id": id, "hint": "write the frame as HTML with {{ content }} where the text goes; it takes no other values" }))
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
        return Err(format!("the letterhead asks for values a mail does not give: {}", names.join(", ")));
    }
    probe(body)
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
    n.ends_with(".svg") || n.ends_with(".svgz") || media_type.is_some_and(|m| m.trim().to_ascii_lowercase().starts_with("image/svg"))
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
            return Err(format!("{}: {SVG_UNSUPPORTED}", m.split(": ").next().unwrap_or(m)));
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
        } else if let Some(name) = m.rfind("CSS url(").and_then(|i| m[i + 8..].strip_suffix("): is not among the assets")) {
            image(name, &mut assets)?;
        } else if let Some(name) = m.strip_prefix("image ").and_then(|r| r.strip_suffix(": is not among the assets")) {
            image(name, &mut assets)?;
        } else if let Some(name) = m.strip_prefix("stylesheet ").and_then(|r| r.strip_suffix(" is not among the assets")) {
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
    // a file of a letterhead: no SVG image (by name; the media type is checked when a mail is built)
    if let Some(f) = params.get("op").and_then(|o| o.get("types")).and_then(|t| t.get(LETTERHEAD_FILE)).and_then(Value::as_object) {
        if let Some(n) = f.get("name").and_then(Value::as_str).filter(|n| is_svg(n, None)) {
            return Err(bad(params.get("id"), &format!("file {n}: {SVG_UNSUPPORTED}")));
        }
        return Ok(json!({}));
    }
    let Some(written) = params.get("op").and_then(|o| o.get("types")).and_then(|t| t.get(LETTERHEAD)).and_then(Value::as_object) else {
        return Ok(json!({}));
    };
    let creating = params.get("op").and_then(|o| o.get("op")).and_then(Value::as_str) == Some("create");
    if !creating && !written.contains_key("html") && !written.contains_key("txt") && !written.contains_key("name") {
        return Ok(json!({}));
    }
    let id = params.get("id");
    let stored: Map<String, Value> = if creating {
        Map::new()
    } else {
        id.and_then(Value::as_str).and_then(|i| host.get(i).ok()).and_then(|v| part(&v, LETTERHEAD).cloned()).unwrap_or_default()
    };
    let value = |k: &str| match written.get(k) {
        Some(v) => v.as_str().map(String::from),
        None => stored.get(k).and_then(Value::as_str).map(String::from),
    };
    if (creating || written.contains_key("name")) && written.get("name").and_then(Value::as_str).is_none_or(|n| n.trim().is_empty()) {
        return Err(bad(id, "a letterhead needs a name"));
    }
    let html = value("html").ok_or_else(|| bad(id, "a letterhead needs html"))?;
    let txt = value("txt").filter(|t| !t.trim().is_empty());
    check_frame(&html, txt.as_deref()).map_err(|e| bad(id, &e))?;
    Ok(json!({}))
}
