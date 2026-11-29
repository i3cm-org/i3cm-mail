//! `createMailbox`: a room for one mailbox and the mailbox in it, in one order. The mailbox is
//! created in the caller's identity, so only callers with `create` on `mail:Mailbox` succeed; the
//! room by the module's carrier `system` (callers usually may not create rooms), which then moves
//! the mailbox into it. A mailbox with the same server and account that the caller can read is
//! refused with `mail.mailbox_exists`.

use serde_json::{Map, Value, json};

use crate::{Host, LINK_PARENT, LINK_READERS, MAILBOX, ROOM, clean, error};

/// Most readers named when a mailbox is created.
pub const MAX_READERS: usize = 200;

fn str_param(params: &Value, key: &str) -> Option<String> {
    params.get(key).and_then(Value::as_str).map(clean::line).filter(|s| !s.is_empty())
}

fn required(params: &Value, key: &str, hint: &str) -> Result<String, String> {
    str_param(params, key).ok_or_else(|| error("mail.bad_params", &format!("{key} is required"), json!({ "param": key, "hint": hint })))
}

fn first_id(found: &Value) -> Option<String> {
    let first = match found {
        Value::Array(a) => a.first(),
        Value::Object(o) => o.get("items").and_then(Value::as_array).and_then(|a| a.first()),
        _ => None,
    };
    first.and_then(|v| v.get("id")).and_then(Value::as_str).map(String::from)
}

/// `createMailbox {name, server, account, credentialRef?, description?, readers?, parent?, smtpServer?,
/// smtpSecurity?, smtpAccount?, smtpCredentialRef?, appendSent?}`; without
/// `parent` the room goes below the module room `mail`. The room gets the name of the mailbox;
/// readers named twice count once. Returns `{mailbox, room}`.
pub fn create_mailbox(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let name = required(params, "name", "give a display name for the mailbox")?;
    let server = required(params, "server", "give the IMAP server, for example imap.example.org:993")?;
    let account = required(params, "account", "give the account name at the server")?;
    let parent = match str_param(params, "parent") {
        Some(p) => p,
        None => host
            .rooms()?
            .get("mail")
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| error("mail.bad_params", "the module room mail is not known", json!({ "param": "parent", "hint": "give parent (the id of the room)" })))?,
    };
    let mut readers: Vec<String> = Vec::new();
    for r in params.get("readers").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|r| !r.is_empty()) {
        if !readers.iter().any(|x| x == r) {
            readers.push(r.to_string());
        }
    }
    if readers.len() > MAX_READERS {
        return Err(error("mail.bad_params", "too many readers", json!({ "param": "readers", "limit": MAX_READERS, "hint": "name a group instead of many accounts" })));
    }

    if let Some(existing) = first_id(&host.query(MAILBOX, &json!({ "server": server, "account": account }))?) {
        return Err(error(
            "mail.mailbox_exists",
            "a mailbox for this server and account exists",
            json!({ "existing": existing, "hint": "use the existing mailbox" }),
        ));
    }

    // In the caller's identity first: the mailbox in the parent room (needs `create` on
    // `mail:Mailbox`) with its readers. Then as carrier `system`, in one order: the room, its parent,
    // and the move of the mailbox into it. (A room created in one order call is not yet known to a
    // later order call of the same operation, so the room is not created first.)
    let mut attrs = Map::new();
    attrs.insert("name".into(), json!(name));
    attrs.insert("server".into(), json!(server));
    attrs.insert("account".into(), json!(account));
    for key in ["credentialRef", "smtpServer", "smtpAccount", "smtpCredentialRef"] {
        if let Some(c) = str_param(params, key) {
            attrs.insert(key.into(), json!(c));
        }
    }
    if let Some(sec) = str_param(params, "smtpSecurity") {
        if !matches!(sec.as_str(), "tls" | "starttls") {
            return Err(error("mail.bad_params", "smtpSecurity must be tls or starttls", json!({ "param": "smtpSecurity", "hint": "give tls (implicit TLS) or starttls" })));
        }
        attrs.insert("smtpSecurity".into(), json!(sec));
    }
    if let Some(b) = params.get("appendSent") {
        let b = b.as_bool().ok_or_else(|| error("mail.bad_params", "appendSent must be true or false", json!({ "param": "appendSent", "hint": "give a boolean" })))?;
        attrs.insert("appendSent".into(), json!(b));
    }
    if let Some(d) = params.get("description").and_then(Value::as_str).map(clean::text).filter(|s| !s.trim().is_empty()) {
        attrs.insert("description".into(), json!(d));
    }
    let mut ops = vec![json!({ "op": "create", "ref": "mb", "room": parent, "types": { MAILBOX: attrs } })];
    for r in &readers {
        ops.push(json!({ "op": "link", "reference": LINK_READERS, "from": "mb", "to": r }));
    }
    let mailbox = host.order(&Value::Array(ops))?.get("mb").and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report the mailbox", json!({ "hint": "report this to the operator of the instance" })))?;

    let room_ops = json!([
        { "op": "create", "ref": "r", "room": parent, "types": { ROOM: { "name": name } } },
        { "op": "link", "reference": LINK_PARENT, "from": "r", "to": parent },
        { "op": "move", "id": mailbox, "room": "r" },
    ]);
    let room = host.order_as_system(&room_ops)?.get("r").and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report the room", json!({ "hint": "report this to the operator of the instance" })))?;
    Ok(json!({ "mailbox": mailbox, "room": room }))
}
