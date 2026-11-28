//! Operations of the mail module, written against a small `Host` trait so that they can be tested
//! without the kernel. The component (`mail-ops`) implements `Host` on the kernel's connection.
//!
//! * `import` reads an RFC 822 message and stores, in one order, the mail (header data, original,
//!   texts), its attachments and nested mails; a mail already stored in the same room is refused,
//!   one stored in another room becomes the original the new mail points to.
//! * `createMailbox` creates a room for a mailbox and the mailbox in it.
//! * `reply` returns a reply draft for a mail; it reads only.

pub mod clean;
pub mod hash;
pub mod html;
pub mod import;
pub mod mailbox;
pub mod parse;
pub mod reply;

use serde_json::{Value, json};

pub use import::import;
pub use mailbox::create_mailbox;
pub use reply::{reply, reply_subject};

pub const MAIL: &str = "mail:Mail";
pub const ATTACHMENT: &str = "mail:MailAttachment";
pub const MAILBOX: &str = "mail:Mailbox";
pub const DOCUMENT: &str = "dms:Document";
pub const ROOM: &str = "base:Room";

pub const LINK_ATTACHMENT: &str = "mail:MailAttachment.mail";
pub const LINK_CARRIER: &str = "mail:Mail.carrier";
pub const LINK_MAILBOX: &str = "mail:Mail.mailbox";
pub const LINK_READERS: &str = "mail:Mailbox.readers";
pub const LINK_DUPLICATE: &str = "dms:Document.duplicateOf";
pub const LINK_PARENT: &str = "base:Room.parent";

pub const TEXT_TXT: &str = "dms:txt";
pub const TEXT_HTML: &str = "dms:html";
pub const TEXT_MD: &str = "dms:md";
pub const TEXT_MDPLAIN: &str = "dms:mdplain";

/// What the operations need from the kernel. `get`, `query` and `order` act in the caller's
/// identity, so the kernel checks every read and write against the caller's rights;
/// `order_as_system` acts as the module's carrier `system`.
pub trait Host {
    /// One object as the kernel's object view (`parts` with attributes per type, `references`).
    fn get(&self, id: &str) -> Result<Value, String>;
    /// Objects of a type; `filter` as in the kernel's `query`.
    fn query(&self, type_: &str, filter: &Value) -> Result<Value, String>;
    /// Apply operations in the open order; returns `{local name: id}`.
    fn order(&self, ops: &Value) -> Result<Value, String>;
    /// Apply operations in the open order as the carrier `system`.
    fn order_as_system(&self, ops: &Value) -> Result<Value, String>;
    /// Whether the kernel offers upload handles to module code (`upload`, `put_upload`).
    fn uploads(&self) -> bool {
        false
    }
    /// The bytes behind an upload handle of the caller.
    fn upload(&self, _handle: &str) -> Result<Vec<u8>, String> {
        Err(no_uploads())
    }
    /// Stores bytes as a new upload handle of the caller, to be used in this order (media type and
    /// file name go with the `content` operation that assigns it).
    fn put_upload(&self, _data: &[u8], _media_type: &str, _filename: &str) -> Result<String, String> {
        Err(no_uploads())
    }
    /// The rooms of this module as `{name: id}`.
    fn rooms(&self) -> Result<Value, String> {
        Err(error("mail.bad_params", "this kernel does not name the module rooms", json!({ "hint": "give parent (the id of the room)" })))
    }
}

fn no_uploads() -> String {
    error("mail.upload", "this kernel does not offer upload handles to module code", json!({ "hint": "send the original as base64" }))
}

/// A module error as the kernel expects it: JSON with `error_id`, `description`, `params` and
/// `hint` (the next step; also kept in `params.hint` for older kernels).
pub fn error(id: &str, description: &str, params: Value) -> String {
    let mut e = json!({ "error_id": id, "description": description, "params": params });
    if let Some(h) = e["params"].get("hint").cloned() {
        e["hint"] = h;
    }
    e.to_string()
}

#[cfg(test)]
mod tests;
