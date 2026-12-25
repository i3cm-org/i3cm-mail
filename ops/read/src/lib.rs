//! Reading RFC 822 messages exactly as the mail module does: header data, texts, attachments,
//! nested mails, cleaning and the key of a mail. The module reads with [`parse::parse`] and its own
//! limits; a reader outside the module (such as a drone cutting large mails) uses
//! [`parse::parse_limited`] with limits of its own, and gets the same paths, names, media types and
//! key. For messages too large to hold every part twice, [`parse::read_streaming`] reads the same
//! way but hands the bytes of each part to a callback, one after the other, and returns
//! descriptors (path, name, media type, size, SHA-256) and the same key. [`stored::Stored`] gives
//! what the module keeps of a mail in the form a re-check compares it; [`dsn::read`] reads a
//! delivery status notification. Free of host bindings.

pub mod clean;
pub mod dsn;
pub mod hash;
pub mod html;
pub mod parse;
pub mod stored;

pub use parse::Limits;

/// An error as the mail module answers it: JSON with `error_id`, `description`, `params`, `hint`
/// (the next step, also kept in `params.hint`) and `status` (400: every error of reading is a
/// request the module cannot take as it is).
pub fn error(id: &str, description: &str, params: serde_json::Value) -> String {
    let mut e = serde_json::json!({ "error_id": id, "description": description, "params": params, "status": 400 });
    if let Some(h) = e["params"].get("hint").cloned() {
        e["hint"] = h;
    }
    e.to_string()
}
