//! Letterheads: `mail:Letterhead` holds an HTML frame (and optionally a text frame) with the slot
//! `{{ content }}` where the text of a mail goes; its files (`mail:LetterheadFile`: images,
//! stylesheets, fonts) are named in the frame by their `name`. A draft points to one through
//! `letterhead`; `send` and `depositPreview` build the message in it. The hook `checkLetterhead`
//! refuses a letterhead that could never frame a mail.

use serde_json::{Map, Value, json};

use i3cm_text::compose::{Body, Format, Letterhead};

use crate::import::part;
use crate::{Host, LETTERHEAD, error};

fn bad(id: Option<&Value>, description: &str) -> String {
    error("mail.bad_letterhead", description, json!({ "id": id, "hint": "write the frame as HTML with {{ content }} where the text goes; it takes no other values" }))
}

/// Whether `html` and `txt` make a usable frame: both use `{{ content }}` (`txt` when given), both
/// parse as templates, and they ask for no value but `content` (a mail has no data to fill them).
pub fn check_frame(html: &str, txt: Option<&str>) -> Result<(), String> {
    let lh = Letterhead::new(html, txt).map_err(|e| e.0)?;
    let mut body = Body::new(Format::Md, "");
    body.letterhead = Some(lh);
    let names = body.fields().map_err(|e| e.0)?;
    if !names.is_empty() {
        return Err(format!("the letterhead asks for values a mail does not give: {}", names.join(", ")));
    }
    Ok(())
}

/// `checkLetterhead`: hook before every create and update of a `mail:Letterhead`. The frame as it
/// will be after the operation (written values over the stored ones) must pass `check_frame`,
/// else `mail.bad_letterhead`.
pub fn check_letterhead(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let Some(written) = params.get("op").and_then(|o| o.get("types")).and_then(|t| t.get(LETTERHEAD)).and_then(Value::as_object) else {
        return Ok(json!({}));
    };
    let creating = params.get("op").and_then(|o| o.get("op")).and_then(Value::as_str) == Some("create");
    if !creating && !written.contains_key("html") && !written.contains_key("txt") {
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
    let html = value("html").ok_or_else(|| bad(id, "a letterhead needs html"))?;
    let txt = value("txt").filter(|t| !t.trim().is_empty());
    check_frame(&html, txt.as_deref()).map_err(|e| bad(id, &e))?;
    Ok(json!({}))
}
