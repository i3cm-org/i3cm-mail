//! `createMailbox`: a room for one mailbox and the mailbox in it, in one order. The room is created
//! by the module's carrier `system` (callers usually may not create rooms); the mailbox in the
//! caller's identity, so only callers with `create` on `mail:Mailbox` succeed.

use serde_json::{Map, Value, json};

use crate::{Host, LINK_PARENT, LINK_READERS, MAILBOX, ROOM, clean, error};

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

/// `createMailbox {name, server, account, credentialRef?, description?, readers?, parent}`.
pub fn create_mailbox(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let name = required(params, "name", "give a display name for the mailbox")?;
    let server = required(params, "server", "give the IMAP server, for example imap.example.org:993")?;
    let account = required(params, "account", "give the account name at the server")?;
    let parent = required(params, "parent", "give the id of the room the mailbox room goes under (the module room until the kernel resolves it by name)")?;
    let readers: Vec<String> = params.get("readers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();

    if let Some(existing) = first_id(&host.query(MAILBOX, &json!({ "server": server, "account": account }))?) {
        return Err(error(
            "mail.mailbox_exists",
            "a mailbox for this server and account exists",
            json!({ "existing": existing, "hint": "use the existing mailbox" }),
        ));
    }

    let room_ops = json!([
        { "op": "create", "ref": "r", "room": parent, "types": { ROOM: { "name": name } } },
        { "op": "link", "reference": LINK_PARENT, "from": "r", "to": parent },
    ]);
    let room = host.order_as_system(&room_ops)?.get("r").and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report the room", json!({})))?;

    let mut attrs = Map::new();
    attrs.insert("name".into(), json!(name));
    attrs.insert("server".into(), json!(server));
    attrs.insert("account".into(), json!(account));
    if let Some(c) = str_param(params, "credentialRef") {
        attrs.insert("credentialRef".into(), json!(c));
    }
    if let Some(d) = params.get("description").and_then(Value::as_str).map(clean::text).filter(|s| !s.trim().is_empty()) {
        attrs.insert("description".into(), json!(d));
    }
    let mut ops = vec![json!({ "op": "create", "ref": "mb", "room": room, "types": { MAILBOX: attrs } })];
    for r in &readers {
        ops.push(json!({ "op": "link", "reference": LINK_READERS, "from": "mb", "to": r }));
    }
    let mailbox = host.order(&Value::Array(ops))?.get("mb").and_then(Value::as_str).map(String::from).ok_or_else(|| error("mail.order_result", "the kernel did not report the mailbox", json!({})))?;
    Ok(json!({ "mailbox": mailbox, "room": room }))
}
