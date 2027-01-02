//! `createMailbox`: a room for one mailbox and the mailbox in it, in one order. Only callers who
//! may create a `mail:Mailbox` with its `dms:Channel` part in the parent room succeed (asked with
//! `may`); the mailbox, with its `dms:Channel` part (a mailbox is an inbound channel of `dms`, see `channel`), and the room are
//! created by the module's carrier `system` (callers usually may not create rooms, and only a
//! module carrier may create a channel of the kind `mailbox`), which then moves the mailbox into
//! the room and lets `dms` adopt the channel (`dms:adoptChannel`). A mailbox with the same server and account that the caller can read is
//! refused with `mail.mailbox_exists`. The mailbox points to its room (`room`), a room of the
//! room kind `mail:mailbox` (and a folder showing mails): whoever holds one of its seats
//! (`informed`, `handler`, `responsible`, `owner`) has that seat's rights there, and the mailbox's
//! `readers` are derived from the seats by the kernel. `linkMailboxRoom` sets that link for a
//! mailbox created before it existed.

use serde_json::{Map, Value, json};

use crate::channel::CHANNEL;
use crate::import::{MAX_PAGES, PAGE, items, part};
use crate::{FOLDER, Host, LINK_MAILBOX_ROOM, LINK_PARENT, MAILBOX, ROOM, ROOM_KIND, clean, error};

/// Most readers named when a mailbox is created.
pub const MAX_READERS: usize = 200;
/// The seats of a mailbox room (`roomKinds` in `module.ts`), named after roles; the rights behind
/// them are those of the profiles `seatReader`, `seatDrafter`, `seatSender` and `seatOwner`.
/// `createMailbox` seats its `readers` on `informed`; `owner` is the seat of the owner of an own
/// mailbox.
pub const SEAT_INFORMED: &str = "informed";
pub const SEAT_HANDLER: &str = "handler";
pub const SEAT_RESPONSIBLE: &str = "responsible";
pub const SEAT_OWNER: &str = "owner";
/// What a caller needs at a mailbox's room to seat someone on `informed`: grant memberships there
/// (the seat is a group of the kernel). `may` knows no art `grant`: asked as the create of a
/// membership at the room, the kernel answers with the grant right on `base:GroupMembership`.
pub(crate) const MAY_SEAT: &str = "create@base:GroupMembership";
/// What the caller needs of the new mailbox itself: read it, as the seat's profile (`seatReader`)
/// does. A read asked at the room would always be `false` (the room carries no mailbox type).
pub(crate) const MAY_READ_MAILBOX: &str = "read@mail:Mailbox";

/// The types a new mailbox room is created with: a room of the kind `mail:mailbox` (fixed from
/// then on), which is a folder as well (`base:Folder` in the same create).
pub(crate) fn room_types(name: &str) -> Value {
    json!({ ROOM: { "name": name, "kind": ROOM_KIND }, FOLDER: {} })
}

/// The kind of a room as the carrier reads it (`base:Room.kind`), if it has one.
pub(crate) fn kind_of(room_view: &Value) -> Option<String> {
    part(room_view, ROOM)
        .and_then(|a| a.get("kind"))
        .and_then(Value::as_str)
        .filter(|k| !k.is_empty())
        .map(String::from)
}
/// The `server` of a mailbox reached through a mailbox connection.
pub const SERVER_CONNECTION: &str = "postzugang";
/// What `may` is asked before a mailbox is made: one object carrying `mail:Mailbox` and its host
/// type `dms:Channel`. A mailbox requires a channel (`@requires`), so the kernel answers `false`
/// for `create@mail:Mailbox` alone on a room or on any object that is not a channel.
pub const MAY_CREATE_MAILBOX: &str = "create@mail:Mailbox+dms:Channel";

fn str_param(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|s| !s.is_empty())
}

fn required(params: &Value, key: &str, hint: &str) -> Result<String, String> {
    str_param(params, key).ok_or_else(|| {
        error(
            "mail.bad_params",
            &format!("{key} is required"),
            json!({ "param": key, "hint": hint }),
        )
    })
}

fn first_id(found: &Value) -> Option<String> {
    let first = match found {
        Value::Array(a) => a.first(),
        Value::Object(o) => o
            .get("items")
            .and_then(Value::as_array)
            .and_then(|a| a.first()),
        _ => None,
    };
    first
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .map(String::from)
}

/// `createMailbox {name, server, account, credentialRef?, description?, readers?, parent?, smtpServer?,
/// smtpSecurity?, smtpAccount?, smtpCredentialRef?, sendFrom?, appendSent?, depositWithPassword?,
/// fetch?, sendRate?, sendWindow?}` (`fetch: false` holds the fetching drone back from the
/// mailbox, filter `fetching`); without
/// `parent` the room goes below the module room `mail`. The room gets the name of the mailbox and
/// the room kind `mail:mailbox`; readers named twice count once. The caller must be allowed to
/// create a mailbox in `parent` (`rights.denied` otherwise; `room.protected` to a caller who reads
/// `parent` when it, or a room above it, is protected against writing); the mailbox is created by the carrier
/// with its channel part (`dms:Channel` with the same name, kind `mailbox`, `active`) and adopted
/// by `dms` once it lies in its room (`ingestRooms`: that room). Then each of `readers` is seated
/// on the seat `informed` of the room, in an order of the caller (the kernel checks the caller's
/// right to grant there): only when the caller may grant memberships at the room and read the new
/// mailbox, and only accounts and groups the caller reads as such (`seatable`); the others are not
/// stored anywhere and come back in `readers.notSeated`. The kernel still checks the limits of
/// granting on the seat's profile and may refuse the whole call (`grant.beyond_own`). Returns
/// `{mailbox, room, seated, readers}`.
pub fn create_mailbox(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let name = required(params, "name", "give a display name for the mailbox")?;
    let server = required(
        params,
        "server",
        "give the IMAP server, for example imap.example.org:993",
    )?;
    let account = required(params, "account", "give the account name at the server")?;
    let parent = match str_param(params, "parent") {
        Some(p) => p,
        None => host
            .rooms()?
            .get("mail")
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| {
                error(
                    "mail.bad_params",
                    "the module room mail is not known",
                    json!({ "param": "parent", "hint": "give parent (the id of the room)" }),
                )
            })?,
    };
    // the carrier makes the room and moves the mailbox: it has rights only below the module room
    let module_room = crate::work::room_id(host, crate::work::MODULE_ROOM).ok();
    if let Some(m) = &module_room
        && !crate::work::within(host, &parent, m)?
    {
        return Err(error(
            "mail.bad_parent",
            "parent is not the module room mail or a room below it",
            json!({ "param": "parent", "parent": parent, "hint": "leave parent out, or give a room below the module room mail" }),
        ));
    }
    let mut readers: Vec<String> = Vec::new();
    for r in params
        .get("readers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|r| !r.is_empty())
    {
        if !readers.iter().any(|x| x == r) {
            readers.push(r.to_string());
        }
    }
    if readers.len() > MAX_READERS {
        return Err(error(
            "mail.bad_params",
            "too many readers",
            json!({ "param": "readers", "limit": MAX_READERS, "hint": "name a group instead of many accounts" }),
        ));
    }

    // the carrier creates the mailbox below: the caller must be allowed to create one there. A
    // protected parent (or a room above it) makes `may` say no: to a caller who reads the room,
    // the kernel's `room.protected` with the protecting room, not a missing right
    if !host.may(&parent, MAY_CREATE_MAILBOX)? {
        let refused = error(
            "rights.denied",
            "you may not create a mailbox in this room",
            json!({ "parent": parent, "hint": "ask for the profile mail:mailboxAdmin, or give a parent room where you hold it" }),
        );
        return Err(crate::protect::or_refused(
            host,
            &parent,
            MAY_CREATE_MAILBOX,
            refused,
        ));
    }
    if let Some(existing) =
        first_id(&host.query(MAILBOX, &json!({ "server": server, "account": account }))?)
    {
        return Err(error(
            "mail.mailbox_exists",
            "a mailbox for this server and account exists",
            json!({ "existing": existing, "hint": "use the existing mailbox" }),
        ));
    }

    // As carrier `system`: the mailbox with its channel part in the parent room, with its readers;
    // then its room (`room_for`); then `dms` adopts the channel.
    let mut attrs = Map::new();
    attrs.insert("name".into(), json!(name));
    attrs.insert("server".into(), json!(server));
    attrs.insert("account".into(), json!(account));
    for key in [
        "credentialRef",
        "smtpServer",
        "smtpAccount",
        "smtpCredentialRef",
        "sendFrom",
    ] {
        if let Some(c) = str_param(params, key) {
            attrs.insert(key.into(), json!(c));
        }
    }
    if let Some(sec) = str_param(params, "smtpSecurity") {
        if !matches!(sec.as_str(), "tls" | "starttls") {
            return Err(error(
                "mail.bad_params",
                "smtpSecurity must be tls or starttls",
                json!({ "param": "smtpSecurity", "hint": "give tls (implicit TLS) or starttls" }),
            ));
        }
        attrs.insert("smtpSecurity".into(), json!(sec));
    }
    for key in ["appendSent", "depositWithPassword", "fetch"] {
        if let Some(b) = params.get(key) {
            let b = b.as_bool().ok_or_else(|| {
                error(
                    "mail.bad_params",
                    &format!("{key} must be true or false"),
                    json!({ "param": key, "hint": "give a boolean" }),
                )
            })?;
            attrs.insert(key.into(), json!(b));
        }
    }
    for (key, max, unit, code, default) in [
        (
            "sendRate",
            600,
            "mails per minute",
            "mail.bad_send_rate",
            30,
        ),
        ("sendWindow", 1000, "mails", "mail.bad_send_window", 10),
    ] {
        if let Some(v) = params.get(key).filter(|v| !v.is_null()) {
            let n = v
                .as_i64()
                .filter(|n| (1..=max).contains(n))
                .ok_or_else(|| {
                    error(
                        code,
                        &format!("{key} must be a whole number of {unit}, from 1 to {max}"),
                        json!({ "param": key, "value": v, "hint": format!("leave it out for the default of {default}") }),
                    )
                })?;
            attrs.insert(key.into(), json!(n));
        }
    }
    if let Some(d) = params
        .get("description")
        .and_then(Value::as_str)
        .map(clean::text)
        .filter(|s| !s.trim().is_empty())
    {
        attrs.insert("description".into(), json!(d));
    }
    let ops = vec![
        json!({ "op": "create", "ref": "mb", "room": parent, "types": { MAILBOX: attrs, CHANNEL: crate::channel::new_part(&name) } }),
    ];
    let mailbox = created_mailbox(&host.order_as_system(&Value::Array(ops))?)?;
    // created in `parent`, it moves out of it (it may lie in a work room as well)
    let room = room_for(host, &mailbox, &name, &parent, &parent)?;
    crate::channel::adopt(host, &mailbox, &name, &room, false)?;
    // the readers, seated in the caller's name: a refused order would abort the whole call, so
    // only what the caller may grant is asked of the kernel
    let mut seated: Vec<String> = vec![];
    let mut not_seated: Vec<String> = vec![];
    if !readers.is_empty() {
        let may_seat = host.may(&room, MAY_SEAT)? && host.may(&mailbox, MAY_READ_MAILBOX)?;
        for r in readers {
            if may_seat && seatable(host, &r) {
                seated.push(r);
            } else {
                not_seated.push(r);
            }
        }
        if !seated.is_empty() {
            let ops: Vec<Value> = seated
                .iter()
                .map(|r| json!({ "op": "seat", "room": room, "seat": SEAT_INFORMED, "holder": r }))
                .collect();
            host.order(&Value::Array(ops))?;
        }
    }
    Ok(
        json!({ "mailbox": mailbox, "room": room, "seated": seated, "readers": readers_hint(&room, &not_seated) }),
    )
}

/// Whether `holder` may hold a seat of many, as the kernel checks it: a live account or a group,
/// but no seat group of the kernel (`base:Group.seat`) and no agent a person invited (an agent
/// account with a `delegation`). A refused seat would abort the whole call, so the module asks
/// first. The record of an invitation lies in the kernel's park room, which the caller may not
/// read, and a view names only the ends the caller reads: a missing `delegation` proves nothing.
/// So only a person's account (`base:PersonAccount`) or a drone's (`base:DroneAccount`; the
/// kernel makes an invited agent a plain `base:AgentAccount`) is seated; another agent account
/// comes back in `notSeated`, and whoever may grant at the room seats it there, where a refusal
/// stands alone. It asks in the caller's view, the identity the seat order runs in: the kernel
/// seats no holder the caller cannot read (`object.not_found`), and a view shows only the parts
/// its reader may read (the carrier reads no accounts). A holder whose account
/// or group part the caller does not read is not seated either: it comes back in `notSeated`,
/// and whoever reads it seats it.
fn seatable(host: &dyn Host, holder: &str) -> bool {
    holder_kind(host, holder).is_some()
}

/// What `holder` is as a holder of a seat, read in the caller's view as `seatable` reads it:
/// `Some(Holder::Group)` for a group that is no seat group, `Some(Holder::Account)` for a live
/// account no person invited as an agent, `None` for anything the kernel would not seat (or the
/// caller cannot read). A seat with `single` (the seat `owner`) takes an account only. A
/// deactivated account (`deactivated: true` on any of its parts) is `None`: the kernel refuses
/// to seat it (`seat.holder_invalid`, reason `deactivated`), which would abort the whole order.
/// Asked only for a holder that does not hold the seat yet (seating it again changes nothing).
pub(crate) fn holder_kind(host: &dyn Host, holder: &str) -> Option<Holder> {
    let Ok(view) = host.get(holder) else {
        return None;
    };
    // the parts the caller reads, and the types the view names (implied ones included)
    let types: Vec<&str> = ["parts", "types"]
        .iter()
        .filter_map(|k| view.get(*k).and_then(Value::as_array))
        .flatten()
        .filter_map(|p| p.get("type").and_then(Value::as_str))
        .collect();
    if types.contains(&"base:Group") {
        // a seat group (`seat` set) acts nowhere else
        let plain = part(&view, "base:Group")
            .and_then(|g| g.get("seat"))
            .is_none_or(|s| s.is_null() || s.as_str() == Some(""));
        return plain.then_some(Holder::Group);
    }
    let account = types
        .iter()
        .any(|t| *t == "base:PersonAccount" || *t == "base:DroneAccount");
    (account && !deactivated(&view) && link_ends(&view, "delegation").is_empty())
        .then_some(Holder::Account)
}

/// Whether an account's view says it is switched off: `deactivated: true` on any part the caller
/// reads (the attribute belongs to `base:Account`, which the view may name apart or within the
/// account's own part).
fn deactivated(view: &Value) -> bool {
    view.get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("attributes"))
        .any(|a| a.get("deactivated").and_then(Value::as_bool) == Some(true))
}

/// The two kinds of holders of a seat (`holder_kind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Holder {
    Account,
    Group,
}

/// How the readers of a mailbox get their rights: on the seat `informed` of its room. `notSeated`
/// names the readers `createMailbox` could not seat (the caller may not grant there, or the name
/// is no account or group the caller reads as one); whoever may grant at the room seats them.
fn readers_hint(room: &str, not_seated: &[String]) -> Value {
    json!({ "seat": SEAT_INFORMED, "kind": ROOM_KIND, "room": room, "notSeated": not_seated,
        "hint": "readers read the mailbox once they hold its seat informed: whoever may grant memberships at its room seats them (POST /v1/rooms/{room}/seats/informed/holders)" })
}

fn created_mailbox(result: &Value) -> Result<String, String> {
    result
        .get("mb")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.order_result",
                "the kernel did not report the mailbox",
                json!({ "hint": "report this to the operator of the instance" }),
            )
        })
}

/// The carrier places, removes and moves only objects that carry `mail:Mailbox`: its right to
/// place `dms:Channel` (needed beside the mailbox, a channel of `dms`, also at the root room for
/// the rooms below connections) never reaches a channel of `dms` alone (a scan source, a channel
/// made with `dms:createChannel`). Refused with `mail.not_a_mailbox` before any order. Asked for
/// every object the module did not create in the same operation; the other paths find their
/// mailboxes by a query of `mail:Mailbox` or check the part themselves (`linkMailboxRoom`, the
/// mailbox of a connection, which must fit the connection).
pub(crate) fn only_mailbox(host: &dyn Host, id: &str) -> Result<(), String> {
    if host
        .get_as_system(id)
        .is_ok_and(|v| part(&v, MAILBOX).is_some())
    {
        return Ok(());
    }
    Err(error(
        "mail.not_a_mailbox",
        "the object is no mailbox of the module",
        json!({ "id": id, "hint": "the module places and moves only its own mailboxes" }),
    ))
}

/// As carrier `system`, in one order: the room of a new mailbox below `parent`, and the move of the
/// mailbox into it out of `from`, the room it lies in apart from the work rooms (the parent it was
/// created in, or the module room). The move names `from`: a mailbox a drone reaches lies in a
/// work room as well, and the kernel refuses a move without `from` of an object lying in several
/// rooms of its own (`move.from_required`); the work room is left as it is. (A room created in one
/// order call is not yet known to a later order call of the same operation, so the room is not
/// created first.)
pub(crate) fn room_for(
    host: &dyn Host,
    mailbox: &str,
    name: &str,
    parent: &str,
    from: &str,
) -> Result<String, String> {
    // the kernel keeps local names for the whole open order: one per mailbox, so an operation
    // giving several mailboxes their rooms (`prepareStock`) names each room once
    let r = format!("room-{mailbox}");
    let room_ops = json!([
        { "op": "create", "ref": r, "room": parent, "types": room_types(name) },
        { "op": "link", "reference": LINK_PARENT, "from": r, "to": parent },
        { "op": "move", "id": mailbox, "room": r, "from": from },
        { "op": "link", "reference": LINK_MAILBOX_ROOM, "from": mailbox, "to": r },
    ]);
    host.order_as_system(&room_ops)?
        .get(&r)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.order_result",
                "the kernel did not report the room",
                json!({ "hint": "report this to the operator of the instance" }),
            )
        })
}

/// The `server` and `access` of a person's own mailbox (`createOwnMailbox`): its mails come from a
/// client on the person's computer, the module reaches no server for it.
pub const SERVER_CLIENT: &str = "client";
/// The marker type whose `create` right at the module room `mail` lets a person make an own
/// mailbox (profile `mailboxUser`); nobody creates objects of it.
pub const OWN_MAILBOX: &str = "mail:OwnMailbox";

/// `createOwnMailbox {account, name?, description?}`: a mailbox of the calling person, without a
/// connection or stored credentials (`server` and `access` `client`), whose mails a client on the
/// person's computer brings in with `import`. The caller must hold `create@mail:OwnMailbox` at the
/// module room `mail` (profile `mailboxUser`), else `rights.denied`. An own mailbox is the one at
/// whose room the caller itself (not through a group) holds the seat `owner` (`seats-of`, read as
/// the carrier): one of the same `account` is returned with `created: false` and nothing is
/// changed. Holding `seatOwner` directly, or another seat of someone's own mailbox, makes no
/// mailbox the caller's. An own mailbox of an earlier version with the same `account` that the
/// caller reads and whose seat `owner` nobody holds yet refuses the call
/// (`mail.own_mailbox_unseated`): the operator seats its owner first, a second mailbox for the
/// address is not made. Else, as carrier `system`: the mailbox (`name` defaults to `account`)
/// and its room of the kind `mail:mailbox` below `mail-private`, the mailbox in that room only;
/// then as carrier `owner` the caller is seated on `owner` there. The room lies below
/// `mail-private`, which no profile of a person names, so a drafter of `mail` does not read it; the
/// seat's `seatOwner` at the room is enough to import into it (`import` asks at the mailbox's
/// room), while drones and workers, which hold their rights at `mail-private`, reach it. Returns
/// `{mailbox, room, created, seated}` (`seated`: the seats this call gave the caller). The mailbox
/// is created with its channel part and adopted by `dms` (`ingestRooms`: its room); an existing
/// one is adopted only if it is not a channel with those lists yet.
pub fn create_own_mailbox(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let account = required(
        params,
        "account",
        "give the address of the mailbox, such as jane@example.org",
    )?
    .to_lowercase();
    if !crate::reply::address_ok(&account) {
        return Err(error(
            "mail.bad_params",
            "account must be an e-mail address",
            json!({ "param": "account", "account": account, "hint": "give the address of the mailbox, such as jane@example.org" }),
        ));
    }
    let module_room = crate::work::room_id(host, crate::work::MODULE_ROOM)?;
    let private_room = crate::work::room_id(host, crate::work::PRIVATE_ROOM)?;
    if !host.may(&module_room, &format!("create@{OWN_MAILBOX}"))? {
        return Err(error(
            "rights.denied",
            "only a person with the profile mailboxUser makes an own mailbox",
            json!({ "hint": "ask the tenant administrator for the profile mail:mailboxUser" }),
        ));
    }
    let me = host.me()?;
    if let Some((mailbox, room)) = own_mailbox_of(host, &me, &account)? {
        crate::channel::ensure(host, &mailbox, &room)?;
        return Ok(json!({ "mailbox": mailbox, "room": room, "created": false, "seated": [] }));
    }
    // an own mailbox of an earlier version, which nobody owns by a seat yet: a new one would be a
    // second mailbox for the same address
    if let Some((mailbox, room)) = unseated_own_mailbox(host, &account, &private_room)? {
        return Err(error(
            "mail.own_mailbox_unseated",
            "an own mailbox for this address exists, but nobody holds its seat owner yet",
            json!({ "mailbox": mailbox, "room": room, "account": account,
                "hint": "ask the operator to seat the mailbox's owner on the seat owner of its room (upgrade to module 0.22)" }),
        ));
    }
    let name = str_param(params, "name").unwrap_or_else(|| account.clone());
    let mut attrs = Map::new();
    attrs.insert("name".into(), json!(name));
    attrs.insert("server".into(), json!(SERVER_CLIENT));
    attrs.insert("account".into(), json!(account));
    attrs.insert("access".into(), json!(SERVER_CLIENT));
    if let Some(d) = params
        .get("description")
        .and_then(Value::as_str)
        .map(clean::text)
        .filter(|s| !s.trim().is_empty())
    {
        attrs.insert("description".into(), json!(d));
    }
    let ops = json!([
        { "op": "create", "ref": "mb", "room": private_room, "types": { MAILBOX: attrs, CHANNEL: crate::channel::new_part(&name) } },
    ]);
    let mailbox = created_mailbox(&host.order_as_system(&ops)?)?;
    // `room_for` moves it: afterwards it lies in its room only
    let room = room_for(host, &mailbox, &name, &private_room, &private_room)?;
    crate::channel::adopt(host, &mailbox, &name, &room, false)?;
    // the seat makes the mailbox the caller's: the kernel derives `readers` from it
    host.order_as_owner(&json!([
        { "op": "seat", "room": room, "seat": SEAT_OWNER, "holder": me }
    ]))?;
    Ok(json!({ "mailbox": mailbox, "room": room, "created": true, "seated": [SEAT_OWNER] }))
}

/// A mailbox of a client (`server` `client`) with the address `account` that the caller reads,
/// whose room lies below `private` (`mail-private`, where own mailboxes lie; a shared mailbox
/// below `mail` with the same address does not count) and at whose room nobody holds the seat
/// `owner` (read as the carrier; a room without seats, made before the room kind, counts as well):
/// an own mailbox of an earlier version the operator has not given its owner yet. Returns
/// `(mailbox, room)`.
fn unseated_own_mailbox(
    host: &dyn Host,
    account: &str,
    private: &str,
) -> Result<Option<(String, String)>, String> {
    // equality over attributes takes no paging keys (the kernel refuses the mix); it finds at most
    // 200, far more than the mailboxes of one address
    let found = host.query_as_system(
        MAILBOX,
        &json!({ "equals": { "server": SERVER_CLIENT, "account": account } }),
    )?;
    let (page, _) = items(&found);
    for item in page {
        let Some(mb) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        if !host.may(mb, "read@mail:Mailbox")? {
            continue;
        }
        let Ok(view) = host.get_as_system(mb) else {
            continue;
        };
        let Some(room) = link_ends(&view, "room").into_iter().next() else {
            continue;
        };
        if !crate::work::within(host, &room, private)? {
            continue;
        }
        let held = host
            .seat_holders_as_system(&room, Some(SEAT_OWNER))
            .ok()
            .and_then(|s| s.get("seats").and_then(Value::as_array).cloned())
            .into_iter()
            .flatten()
            .filter(|s| s.get("name").and_then(Value::as_str) == Some(SEAT_OWNER))
            .any(|s| {
                s.get("holders")
                    .and_then(Value::as_array)
                    .is_some_and(|h| !h.is_empty())
            });
        if !held {
            return Ok(Some((mb.to_string(), room)));
        }
    }
    Ok(None)
}

/// The own mailbox of `me` with the address `account`: a mailbox of a client (`server` `client`)
/// whose room is of the kind `mail:mailbox` and at which `me` itself holds the seat `owner` (not
/// through a group: `via` unset). Read as the carrier, so a mailbox the caller can no longer read
/// still counts. Returns `(mailbox, room)`.
fn own_mailbox_of(
    host: &dyn Host,
    me: &str,
    account: &str,
) -> Result<Option<(String, String)>, String> {
    let seats = host.seats_of_as_system(me)?;
    let rooms: Vec<String> = seats
        .get("seats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|s| {
            s.get("seat").and_then(Value::as_str) == Some(SEAT_OWNER)
                && s.get("kind").and_then(Value::as_str) == Some(ROOM_KIND)
                && s.get("via").is_none_or(Value::is_null)
        })
        .filter_map(|s| s.get("room").and_then(Value::as_str).map(String::from))
        .collect();
    for room in rooms {
        let Ok(rv) = host.get_as_system(&room) else {
            continue;
        };
        for mb in link_ends(&rv, "roomMailbox") {
            let Ok(view) = host.get_as_system(&mb) else {
                continue;
            };
            let Some(a) = part(&view, MAILBOX) else {
                continue;
            };
            let ours = a.get("server").and_then(Value::as_str) == Some(SERVER_CLIENT)
                && a.get("account")
                    .and_then(Value::as_str)
                    .is_some_and(|x| x.to_lowercase() == account)
                && link_ends(&view, "room").contains(&room);
            if ours {
                return Ok(Some((mb, room)));
            }
        }
    }
    Ok(None)
}

/// `createConnectionMailbox {connection}`: the mailbox of a mailbox connection (`postzugang:Connection`,
/// read in the caller's identity: readable, `verbunden`, with an address). The caller must read the
/// connection and be allowed to create a mailbox in the connection's room (`may(<connection>,
/// "create@mail:Mailbox+dms:Channel")`, rights the connection's module gives its caller), else
/// `rights.denied`. As carrier `system`, in one order: the mailbox (`access` `davmail`, `server`
/// `postzugang`, `account` and `name` the connection's address, `connection` its id) in
/// `mail-private` (which no profile of a person names), and its room below the room of the
/// connection, with the mailbox placed there too. Nobody is made a reader: who reads the mailbox
/// comes from the rights at the connection's room. At most one mailbox per connection: an existing
/// one is returned with `created: false` (and gets its room if it has none). A mailbox of the same
/// address whose connection the caller no longer reads (removed) is taken over (`connection` set,
/// a new room below the new connection's room, `adopted`); its mails stay in the earlier room
/// until `prepareStock` moves them (`stockPending`, with a `hint`). The mailbox is created with its
/// channel part and adopted by `dms` (`ingestRooms`: only `mail-private`, where its mails are
/// created and where the fetcher holds its rights; the carrier places them in the mailbox's room
/// as well); an existing one is adopted again only if its lists differ, a taken-over one always
/// (its room changed). Returns `{mailbox, room, created, adopted?, stockPending?, hint?}`.
pub fn create_connection_mailbox(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let conn = required(
        params,
        "connection",
        "give the id of the mailbox connection",
    )?;
    // the mailbox of a connection lies in `mail-private` as well, which no profile of a person names
    let private_room = crate::work::room_id(host, crate::work::PRIVATE_ROOM)?;
    let denied = || {
        error(
            "rights.denied",
            "only an account that may create a mailbox in the connection's room makes its mailbox",
            json!({ "connection": conn, "hint": "call it as an account that may create a mailbox in the connection's room" }),
        )
    };
    let gone = || {
        error(
            "mail.connection_unavailable",
            "the mailbox connection cannot be read",
            json!({ "connection": conn, "hint": "give the id of a connection you can read" }),
        )
    };
    let view = host.get(&conn).map_err(|_| gone())?;
    let a = part(&view, crate::deposit::CONNECTION).ok_or_else(gone)?;
    // asked at the connection: a room object is not readable for a caller assigned without a room
    if !host.may(&conn, "read")? || !host.may(&conn, MAY_CREATE_MAILBOX)? {
        return Err(denied());
    }
    let status = a.get("status").and_then(Value::as_str);
    if status != Some("verbunden") {
        return Err(error(
            "mail.connection_not_ready",
            "the mailbox connection is not connected",
            json!({ "connection": conn, "status": status, "hint": "call it after the first sign-in" }),
        ));
    }
    let address = a
        .get("address")
        .and_then(Value::as_str)
        .map(clean::line)
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            error(
                "mail.connection_not_ready",
                "the mailbox connection has no address yet",
                json!({ "connection": conn, "hint": "call it after the first sign-in" }),
            )
        })?;
    // the mailbox's room lies below the connection's room: the room of its own placement, not one
    // it lies in otherwise (a person's task folder, say, by a placement rule). An explicit `place`
    // is a placement of its own as well, and the kernel names them in no fixed order: only a
    // connection with exactly one room of its own is taken. Where the connection lies is read as
    // the carrier (the caller's view lists only rooms whose room object it reads)
    let placed = host.get_as_system(&conn).unwrap_or_else(|_| view.clone());
    let conn_room = match crate::relocate::own_rooms(&placed).as_deref() {
        Some([one]) => one.clone(),
        _ => {
            return Err(error(
                "mail.connection_unplaced",
                "the mailbox connection does not lie in exactly one room of its own",
                json!({ "connection": conn, "hint": "the connection must lie in exactly one room of its own" }),
            ));
        }
    };
    // as the carrier: a mailbox of the connection the caller cannot see still counts
    if let Some(existing) =
        first_id(&host.query_as_system(MAILBOX, &json!({ "connection": conn }))?)
    {
        // only the carrier sets `connection` (hook), but the mailbox must still fit the connection
        let ev = host.get_as_system(&existing)?;
        let ea = part(&ev, MAILBOX).cloned().unwrap_or_default();
        let fits = ea.get("server").and_then(Value::as_str) == Some(SERVER_CONNECTION)
            && ea.get("access").and_then(Value::as_str) == Some("davmail")
            && ea
                .get("account")
                .and_then(Value::as_str)
                .map(str::to_lowercase)
                .as_deref()
                == Some(address.as_str());
        if !fits {
            return Err(error(
                "mail.connection_mismatch",
                "the mailbox of the connection does not fit it",
                json!({ "connection": conn, "mailbox": existing, "hint": "let an administrator check the mailbox's server, access and account" }),
            ));
        }
        // a mailbox without its room (made by an earlier version, or stopped half-way) gets it now;
        // the order expects the version read here, so of two calls at the same moment one fails
        // with `version.changed` and, called again, finds the room the other made
        let room = match link_ends(&ev, "room").into_iter().next() {
            Some(r) => r,
            None => {
                let version = version_of(&ev)?;
                let ops = connection_room_ops(&existing, &address, &conn_room, None);
                room_of(&host.order_as_system(
                    &json!({ "ops": ops, "expectVersions": { &existing: version } }),
                )?)?
            }
        };
        crate::channel::ensure(host, &existing, &room)?;
        return Ok(json!({ "mailbox": existing, "room": room, "created": false }));
    }
    // the mailbox of an earlier connection to the same address, removed since (the caller no longer
    // reads it): it is taken over, so the mails stay in one place, and gets a room below the new
    // connection's room (the old one lay below the removed connection's room)
    let (found, _) = items(&host.query_as_system(
        MAILBOX,
        &json!({ "server": SERVER_CONNECTION, "account": address }),
    )?);
    for m in found {
        let Some(id) = m.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mv = host.get_as_system(id)?;
        let Some(ma) = part(&mv, MAILBOX) else {
            continue;
        };
        let Some(old) = ma.get("connection").and_then(Value::as_str) else {
            continue;
        };
        if ma.get("access").and_then(Value::as_str) != Some("davmail")
            || host
                .get(old)
                .is_ok_and(|v| part(&v, crate::deposit::CONNECTION).is_some())
        {
            continue;
        }
        let version = version_of(&mv)?;
        let old_room = link_ends(&mv, "room").into_iter().next();
        let mut ops =
            vec![json!({ "op": "update", "id": id, "types": { MAILBOX: { "connection": conn } } })];
        ops.extend(connection_room_ops(
            id,
            &address,
            &conn_room,
            old_room.as_deref(),
        ));
        let room = room_of(
            &host.order_as_system(&json!({ "ops": ops, "expectVersions": { id: version } }))?,
        )?;
        // the rooms its import creates in changed with the room
        let name = ma
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(address.as_str())
            .to_string();
        crate::channel::adopt(host, id, &name, &room, true)?;
        // the mails stay in the old room until `prepareStock` moves them: bounded orders only
        return Ok(json!({
            "mailbox": id, "room": room, "created": false, "adopted": true, "stockPending": true,
            "hint": "the mails of the mailbox still lie in its earlier room: let someone who may write the mailbox (the tenant administrator) call prepareStock with after \"rooms:\" until its phase is past rooms",
        }));
    }
    // mailbox and room in one order: the mailbox in `mail-private`, placed in its room as well
    let mut ops = vec![
        json!({ "op": "create", "ref": "mb", "room": private_room, "types": { MAILBOX: {
        "name": address, "server": SERVER_CONNECTION, "account": address, "access": "davmail", "connection": conn,
    }, CHANNEL: crate::channel::new_part(&address) } }),
    ];
    ops.extend(connection_room_ops("mb", &address, &conn_room, None));
    let created = host.order_as_system(&Value::Array(ops))?;
    let mailbox = created_mailbox(&created)?;
    let room = room_of(&created)?;
    crate::channel::adopt(host, &mailbox, &address, &room, true)?;
    Ok(json!({ "mailbox": mailbox, "room": room, "created": true }))
}

/// The version of an object as the kernel reported it (`_version`).
fn version_of(view: &Value) -> Result<i64, String> {
    view.get("_version").and_then(Value::as_i64).ok_or_else(|| {
        error(
            "mail.kernel_too_old",
            "the kernel did not report the version of an object",
            json!({ "hint": "run the module on a kernel that reports _version" }),
        )
    })
}

/// The operations that give a connection's mailbox (`mailbox`, an id or a local name) a room of
/// its own below the connection's room: the room, the mailbox placed in it and pointing to it; with
/// `old`, the mailbox leaves its earlier room. It stays in `mail-private`.
fn connection_room_ops(
    mailbox: &str,
    name: &str,
    conn_room: &str,
    old: Option<&str>,
) -> Vec<Value> {
    let mut ops = vec![
        json!({ "op": "create", "ref": "r", "room": conn_room, "types": room_types(name) }),
        json!({ "op": "link", "reference": LINK_PARENT, "from": "r", "to": conn_room }),
        json!({ "op": "place", "id": mailbox, "room": "r" }),
    ];
    if let Some(o) = old {
        ops.push(
            json!({ "op": "unlink", "id": mailbox, "end": "room", "reference": LINK_MAILBOX_ROOM }),
        );
        ops.push(json!({ "op": "remove", "id": mailbox, "room": o }));
    }
    ops.push(json!({ "op": "link", "reference": LINK_MAILBOX_ROOM, "from": mailbox, "to": "r" }));
    ops
}

/// The room an order created as `r`.
fn room_of(created: &Value) -> Result<String, String> {
    created
        .get("r")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.order_result",
                "the kernel did not report the room",
                json!({ "hint": "report this to the operator of the instance" }),
            )
        })
}

/// The ids an object points to at `end`.
fn link_ends(view: &Value, end: &str) -> Vec<String> {
    view.get("references")
        .and_then(|r| r.get(end))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Longest time between a mailbox and its room when `createMailbox` made both. Both come from one
/// operation, one transaction, so their times are equal; the margin only allows for clocks. The
/// check is safe because `mailboxAdmin` cannot move mailboxes (no `place`/`remove`): a mailbox
/// created later in an existing room is always younger than the room (`created_at` is the start of
/// the creating transaction, and room ids come from the kernel, so no one can link a room made
/// later on purpose). A profile that may move mailboxes would undo this, and so would attaching
/// `mail:Mailbox` to an older object (refused by `checkMailboxRoom` in phase `before`; a type of
/// another module that brings `mail:Mailbox` along runs no hook of mail and is not caught). The second
/// leg is `checkMailboxRoom`: a mailbox must lie in the room it points to. A room the carrier
/// `system` made after the mailbox passes too: only module code creates as the carrier, and it does
/// so only to give an existing mailbox its room; a mailbox made later than such a room still fails.
pub const ROOM_WINDOW_SECS: i64 = 10;

fn created_at(view: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    view.get("created_at")
        .and_then(Value::as_str)
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// Whether the carrier `system` created the object. Only module code acts as the carrier, so no
/// one else can make a room pass as one the module made. Hooks in phase `commit` run in the
/// identity of whoever started the order, so the creator, not the identity, tells the module's own
/// rooms apart.
pub(crate) fn made_by_module(host: &dyn Host, view: &Value) -> Result<bool, String> {
    let Some(by) = view.get("created_by").and_then(Value::as_str) else {
        return Ok(false);
    };
    Ok(by == host.system_account()?)
}

pub(crate) fn error_id(e: &str) -> Option<String> {
    serde_json::from_str::<Value>(e)
        .ok()?
        .get("error_id")?
        .as_str()
        .map(String::from)
}

/// The parameters of a kernel error a `firstFailure` may show: none of them names an account or
/// another object (`holder`, `part`, `objects` and the like never show).
const FAILURE_PARAMS: [&str; 8] = [
    "art", "current", "expected", "expires", "field", "limit", "mode", "op_index",
];

/// An item a run passed over for error `e`, for a `firstFailure`: `{<key>: id, error, params?}`,
/// `error` the error id and `params` the parameters of the error that name nothing the caller may
/// not see (left out when none is left). Only an item the caller can read is named: for any other
/// the answer is `{<key>: null, error}`, without `params`. Of the parameters only those in
/// `FAILURE_PARAMS` are kept, and `id` when it names an object the caller can read, and only with
/// a scalar value (string, number, bool); the account that holds a lock (`holder`) never shows.
pub(crate) fn failure_entry(host: &dyn Host, key: &str, id: &str, e: &str) -> Value {
    let readable = |o: &str| host.get(o).is_ok();
    if !readable(id) {
        return json!({ key: null, "error": error_id(e) });
    }
    let mut out = json!({ key: id, "error": error_id(e) });
    let parsed = serde_json::from_str::<Value>(e).ok();
    if let Some(p) = parsed
        .as_ref()
        .and_then(|v| v.get("params"))
        .and_then(Value::as_object)
    {
        let kept: Map<String, Value> = p
            .iter()
            .filter(|(k, v)| {
                // only scalar values: an object or a list could carry what the caller may not see
                (v.is_string() || v.is_number() || v.is_boolean())
                    && (FAILURE_PARAMS.contains(&k.as_str())
                        || (k.as_str() == "id"
                            && v.as_str().is_some_and(|o| o == id || readable(o))))
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !kept.is_empty() {
            out["params"] = Value::Object(kept);
        }
    }
    out
}

/// The checks of a mailbox's own room, read as carrier `system` so they do not depend on what the
/// caller can read: not the module room, of the room kind `mail:mailbox` (`mail.room_kind`), made with the mailbox (at most `ROOM_WINDOW_SECS` after
/// it) or made by the carrier `system` after it (the module gives an existing mailbox its room),
/// linked to no other mailbox (`mail.no_room_of_its_own`), and no other mailbox lies in it
/// (`mail.room_shared`). Returns the mailboxes linked to the room. `system` reads every mailbox and
/// room in the room tree, also those the caller cannot read.
pub(crate) fn check_own_room(
    host: &dyn Host,
    id: &str,
    view: &Value,
    room: &str,
    hint: &str,
) -> Result<Vec<String>, String> {
    let not_its_own = |why: &str| {
        error(
            "mail.no_room_of_its_own",
            why,
            json!({ "id": id, "room": room, "hint": hint }),
        )
    };
    // fail closed: without the module room the check below could not hold
    let module_room = host
        .rooms()?
        .get("mail")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "mail.bad_params",
                "the module room mail is not known",
                json!({ "hint": "run the operation in a kernel that names the module rooms" }),
            )
        })?;
    if module_room.as_str() == room {
        return Err(not_its_own("the mailbox lies in the module room"));
    }
    let room_view = host.get_as_system(room)?;
    // the room of a mailbox is of the room kind `mail:mailbox`: its seats give the rights there
    if kind_of(&room_view).as_deref() != Some(ROOM_KIND) {
        return Err(error(
            "mail.room_kind",
            "the room is not of the room kind mail:mailbox",
            json!({ "id": id, "room": room, "kind": kind_of(&room_view), "hint": "rooms of mailboxes are made by the module with their kind; let prepareStock give a mailbox without one a new room" }),
        ));
    }
    let made_with = match (created_at(view), created_at(&room_view)) {
        (Some(m), Some(r)) if r >= m => {
            // made with the mailbox, or made for it later by the module itself (a room the
            // carrier created after the mailbox: `createConnectionMailbox`, `prepareStock`)
            (r - m).num_seconds() <= ROOM_WINDOW_SECS || made_by_module(host, &room_view)?
        }
        _ => false,
    };
    if !made_with {
        return Err(not_its_own("the room was not made with the mailbox"));
    }
    let linked: Vec<String> = room_view
        .get("references")
        .and_then(|r| r.get("roomMailbox"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    if linked.iter().any(|m| m != id) {
        return Err(not_its_own("the room belongs to another mailbox"));
    }
    let mut after: Option<String> = None;
    let mut done = false;
    for _ in 0..MAX_PAGES {
        // no `where`: every mailbox in the room tree (the carrier reads them all)
        let mut filter = json!({ "limit": PAGE });
        if let Some(a) = &after {
            filter["after"] = json!(a);
        }
        let (page, next) = items(&host.query_as_system(MAILBOX, &filter)?);
        if let Some(other) = page.iter().find(|m| {
            crate::work::lies_in(m, room) && m.get("id").and_then(Value::as_str) != Some(id)
        }) {
            return Err(error(
                "mail.room_shared",
                "another mailbox lies in the same room",
                json!({ "id": id, "room": room, "other": other.get("id"), "hint": "give each mailbox a room of its own: create a new mailbox with createMailbox and move the mails there" }),
            ));
        }
        match next {
            Some(n) => after = Some(n),
            None => {
                done = true;
                break;
            }
        }
    }
    if !done {
        return Err(error(
            "mail.too_many_mailboxes",
            "too many mailboxes to check the room",
            json!({ "id": id, "limit": MAX_PAGES * PAGE, "hint": "report this to the operator of the instance" }),
        ));
    }
    Ok(linked)
}

/// `linkMailboxRoom {id}`: points a mailbox made by `createMailbox` before 0.7 to the room made with
/// it (`room`), as carrier `system` after checking that the caller may write the mailbox; any
/// earlier link is ended in the same order. The checks of the room read as `system`, so they do
/// not depend on what the caller can read: the room must have been made with the mailbox (at most
/// `ROOM_WINDOW_SECS` after it) and point to no other mailbox (`mail.no_room_of_its_own`), and no
/// other mailbox may lie in it (`mail.room_shared`). Then `dms` adopts the mailbox's channel for
/// that room, unless it is a channel with the right lists already and no move of it is under way.
/// A channel moved to another room has its documents taken out of the old room by `dms`, a page
/// per call: the call is repeated with the `next` `dms` answers (unchanged) and the documents it
/// names in `align` are aligned (`dms:alignRooms`). The channel's documents are only those `dms`
/// linked to it: mails and attachments never are, so once the channel's move is through the mails
/// of the mailbox follow it (`relocate`): each mail that still lies in a room the mailbox lay in
/// before is placed in the mailbox's room and removed from the old one, with its followers, and
/// `dms:alignRooms {id, from, room}` takes the parts and images of `dms` along, within a time
/// budget. Returns `{mailbox, room, rehomed, mails?, more?, next?}`: `rehomed` tells whether
/// `dms:adoptChannel` moved the channel's own room (`channelRoom`) to the mailbox's room in this
/// call; `mails` what the moves came to (`moved`, and what was left: `left`, `skipped`,
/// `skippedCount`); `more: true` that the move needs further calls: call `linkMailboxRoom` again,
/// with `next` (sealed) when the answer has one, so that it goes on where this call stopped.
pub fn link_mailbox_room(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let given = str_param(params, "id").ok_or_else(|| {
        error(
            "mail.bad_params",
            "id is required",
            json!({ "param": "id", "hint": "give the id of the mailbox" }),
        )
    })?;
    let unreadable = || {
        error(
            "mail.not_a_mailbox",
            "the mailbox cannot be read",
            json!({ "id": given, "hint": "give the id of a mailbox you can read" }),
        )
    };
    let view = host
        .get(&given)
        .map_err(|e| match error_id(&e).as_deref() {
            Some("rights.denied" | "object.not_found" | "object.bad_id") => unreadable(),
            _ => e,
        })?;
    if part(&view, MAILBOX).is_none() {
        return Err(error(
            "mail.not_a_mailbox",
            "the object is not a mailbox",
            json!({ "id": given, "hint": "give the id of a mail:Mailbox" }),
        ));
    }
    // the kernel's form of the id, for comparisons and the order
    let id = view
        .get("id")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or(given.clone());
    if !host.may(&id, "write@mail:Mailbox")? {
        // write-protected (kernel 0.13.0-beta.7: `may` says no then): the protection, not a
        // missing right, to a caller who reads the mailbox. Also when it is not write-protected
        // but its room is (it lies in a work room as well): a right counts under a protection
        // only along a path outside protected rooms, so the caller's may lie only inside it
        if let Some(by) = crate::protect::protected_by(&view) {
            return Err(crate::protect::protected_error(by, "write", &id));
        }
        if let Some(e) = crate::protect::mailbox_refusal(host, &id, &view, "write@mail:Mailbox") {
            return Err(e);
        }
        return Err(error(
            "mail.not_mailbox_admin",
            "you may not change this mailbox",
            json!({ "id": id, "hint": "give the id of a mailbox you administer (profile mailboxAdmin)" }),
        ));
    }
    // the kernel leaves out rooms the caller may not read, in references and placements alike
    let room = crate::work::home_room(host, &view).ok_or_else(|| {
        error(
            "mail.room_unreadable",
            "you cannot read the room the mailbox lies in",
            json!({ "id": id, "hint": "the profile mailboxAdmin reads the rooms below mail; ask the tenant administrator to assign it where the mailbox lies" }),
        )
    })?;
    let linked = check_own_room(
        host,
        &id,
        &view,
        &room,
        "create a new mailbox with createMailbox and move its mails there",
    )?;
    // the rooms the mailbox lay in before, as its channel still names them (`channelRoom`, and
    // `formerRooms` of a move under way): kept in `movedFrom` until its mails are through
    let sys_view = host.get_as_system(&id)?;
    let mut marked = crate::relocate::moved_from(&sys_view);
    let mut earlier: Vec<String> = crate::freeze::refs(&sys_view, crate::channel::END_CHANNEL_ROOM);
    earlier.extend(
        part(&sys_view, CHANNEL)
            .and_then(|c| c.get("formerRooms"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(String::from),
    );
    let mut ops: Vec<Value> = vec![];
    // the room the mailbox lies in now is never one it leaves (a mailbox linked back)
    let mut mark = marked.contains(&room);
    marked.retain(|r| *r != room);
    for r in earlier {
        if r != room && !marked.contains(&r) {
            marked.push(r);
            mark = true;
        }
    }
    if mark {
        let value = if marked.is_empty() {
            Value::Null
        } else {
            json!(marked)
        };
        ops.push(json!({ "op": "update", "id": id, "types": { MAILBOX: { "movedFrom": value } } }));
    }
    if linked != [id.clone()] {
        ops.push(
            json!({ "op": "unlink", "id": id, "end": "room", "reference": LINK_MAILBOX_ROOM }),
        );
        ops.push(json!({ "op": "link", "reference": LINK_MAILBOX_ROOM, "from": id, "to": room }));
    }
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    }
    // the rooms its import creates in follow the room. A large mail that waited in the previous
    // call for one without other work (`alone` in its state) goes first, without the channel's
    // move before it: a channel `dms` keeps adopting would otherwise hold it back for good
    let budget = crate::work::Budget::start(host);
    let alone = match params.get("next").and_then(Value::as_str) {
        Some(n) => {
            let st = open_state(host, &id, n)?;
            st.get("alone").and_then(Value::as_bool) == Some(true)
                && st.get("room").and_then(Value::as_str) == Some(room.as_str())
        }
        None => false,
    };
    let adopted = if alone {
        None
    } else {
        crate::channel::ensure_moving(host, &id, &room, &budget)?
    };
    let rehomed = crate::channel::rehomed(adopted.as_ref());
    let mut out = json!({ "mailbox": id, "room": room, "rehomed": rehomed });
    // a move of the channel's documents out of the old room that needs further calls: the next
    // `linkMailboxRoom` goes on with it, and the mails follow once it is through; a `next` given
    // is handed back unchanged, so nothing of the mails' move is lost
    if let Some(a) = &adopted
        && a.get("more").and_then(Value::as_bool) == Some(true)
    {
        out["more"] = json!(true);
        if let Some(l) = a.get("alignLeft") {
            out["alignLeft"] = l.clone();
            crate::cursor::align_left_for_caller(host, &mut out);
        }
        out["next"] = match params.get("next").filter(|n| n.is_string()) {
            Some(n) => {
                // only a state of this mailbox goes back
                open_state(host, &id, n.as_str().unwrap_or_default())?;
                n.clone()
            }
            None => json!(crate::cursor::seal(
                host,
                LINK_OP,
                "next",
                &json!({ "mailbox": id }).to_string()
            )?),
        };
        return Ok(out);
    }
    // a call that had `dms` move the channel takes no large mail along
    move_mails(
        host,
        &id,
        &room,
        &marked,
        params,
        adopted.is_some(),
        &budget,
        &mut out,
    )?;
    Ok(out)
}

/// The operation whose `next` carries the move of a mailbox's mails.
const LINK_OP: &str = "linkMailboxRoom";

/// The state `given` (a `next` of `linkMailboxRoom`) for mailbox `id`; anything else is
/// `mail.bad_params`.
fn open_state(host: &dyn Host, id: &str, given: &str) -> Result<Value, String> {
    let bad = || {
        error(
            "mail.bad_params",
            "next is not a state of linkMailboxRoom for this mailbox",
            json!({ "param": "next", "hint": "give the next of the previous answer for the same mailbox, or leave it out to start" }),
        )
    };
    let raw = crate::cursor::open_sealed(host, LINK_OP, "next", given)?;
    let state: Value = serde_json::from_str(&raw).map_err(|_| bad())?;
    if state.get("mailbox").and_then(Value::as_str) != Some(id) {
        return Err(bad());
    }
    Ok(state)
}

/// `linkMailboxRoom` after the channel's move: the pass over the mailbox's mails (`pass_mails`),
/// from where the `next` of the previous call (`params.next`) left off. Adds what the moves came
/// to (`mails`) and, with mails left, `more: true` with `next` (sealed).
#[allow(clippy::too_many_arguments)]
fn move_mails(
    host: &dyn Host,
    id: &str,
    room: &str,
    marked: &[String],
    params: &Value,
    adopted: bool,
    budget: &crate::work::Budget,
    out: &mut Value,
) -> Result<(), String> {
    let state = match params.get("next") {
        None | Some(Value::Null) => None,
        Some(Value::String(g)) => Some(open_state(host, id, g)?),
        Some(_) => {
            return Err(error(
                "mail.bad_params",
                "next is not a state of linkMailboxRoom for this mailbox",
                json!({ "param": "next", "hint": "give the next of the previous answer for the same mailbox, or leave it out to start" }),
            ));
        }
    };
    let mut tally = crate::relocate::Tally::default();
    let left = pass_mails(
        host,
        id,
        room,
        marked,
        state.as_ref(),
        adopted,
        budget,
        &mut tally,
    )?;
    if !tally.is_empty() {
        out["mails"] = tally.answer(host);
    }
    if let Some(state) = left.state {
        out["more"] = json!(true);
        out["next"] = json!(crate::cursor::seal(
            host,
            LINK_OP,
            "next",
            &state.to_string()
        )?);
    }
    Ok(())
}

/// Positions read per call of `ends` at the end `mails` of a mailbox.
const MAILS_PAGE: u32 = 200;
/// How far a pass reads back to find the last mail it handled when it goes on (mails unlinked
/// meanwhile shift the positions of the end, and the kernel leaves out ids the carrier cannot read
/// after it took the page).
const MAILS_SLACK: u32 = 50;

/// What `pass_mails` came to: the state to go on from (none: through), and whether it moved or
/// aligned a mail (then no large mail may follow in the same call).
pub(crate) struct Pass {
    pub state: Option<Value>,
    pub worked: bool,
}

/// The mails of mailbox `id` follow it into `room` (`relocate`), out of the rooms it lay in before
/// (`marked`, its `movedFrom`; for a mailbox without the mark the rule for the stock). The mails are
/// read page by page at the mailbox's end `mails` (`ends`, `MAILS_PAGE` positions per page; the
/// kernel leaves out ids the carrier cannot read after it took the page, so only an empty page ends
/// the pass), from where `state` (`{mailbox, room, at, last?, pending?, left?, alone?}`; a state for another room is not taken up) left off: `last` the
/// last mail handled, looked for again around `at`, the position after it as far as known; when it
/// is not found there (mails unlinked meanwhile), the pass begins again at the start, which changes
/// nothing for a mail in place but its alignment. While the mark is set, a mail already in place is
/// aligned again too, so a pass begun anew finds what a lost state left. As many as `budget`
/// allows: a further mail only while half of it is left; a large mail only as the first work of a
/// call (not after `busy`: other work of the call, such as a call of `dms:adoptChannel`), and the
/// call ends after its order; after a chain taken up that was large, or with the budget spent, no
/// further mail. A pass through to the end empties the mark, unless a mail was left in any of its
/// calls (`left` of the state).
#[allow(clippy::too_many_arguments)]
pub(crate) fn pass_mails(
    host: &dyn Host,
    id: &str,
    room: &str,
    marked: &[String],
    state: Option<&Value>,
    busy: bool,
    budget: &crate::work::Budget,
    tally: &mut crate::relocate::Tally,
) -> Result<Pass, String> {
    // a state of a pass into another room (the mailbox was linked again meanwhile) is not taken
    // up: the pass begins anew
    let state = state.filter(|s| s.get("room").and_then(Value::as_str) == Some(room));
    let mut at = state
        .and_then(|s| s.get("at"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let mut last = state
        .and_then(|s| s.get("last"))
        .and_then(Value::as_str)
        .map(String::from);
    let mut half_done = state
        .and_then(|s| s.get("pending"))
        .filter(|p| p.is_object())
        .cloned();
    // a mail left behind in an earlier call of this pass keeps the mark
    let left_earlier = state.and_then(|s| s.get("left")).and_then(Value::as_bool) == Some(true);
    let left_before = tally.left_count();
    let mut busy = busy;
    let mut worked = false;
    let mut stop = false;
    if let Some(p) = half_done.take() {
        let (left, heavy) = crate::relocate::resume(host, &p, budget, tally)?;
        half_done = left;
        busy = true;
        worked = true;
        stop = half_done.is_some() || heavy || budget.spent(host);
    }
    let mailbox_view = host.get_as_system(id)?;
    let private = crate::channel::of_connection(&mailbox_view);
    let mut rooms = crate::relocate::Rooms::new(host)?;
    let mut moves = 0;
    let mut read = 0;
    let mut through = false;
    let mut alone = false;
    // where the pass goes on: right after the last mail handled, found again near `at`
    let (mut offset, mut limit) = (at, MAILS_PAGE);
    let mut find = None;
    if let Some(l) = &last {
        offset = at.saturating_sub(MAILS_SLACK);
        limit = MAILS_PAGE + 2 * MAILS_SLACK;
        find = Some(l.clone());
    }
    'pages: loop {
        if stop {
            break;
        }
        let page = host.ends_as_system(id, "mails", offset, limit)?;
        let mut start = 0;
        if let Some(l) = find.take() {
            match page.iter().position(|m| *m == l) {
                Some(i) => start = i + 1,
                None => {
                    // not found near where it was: the pass begins again at the start
                    (offset, limit) = (0, MAILS_PAGE);
                    continue;
                }
            }
        }
        if page.is_empty() {
            through = true;
            break;
        }
        for (i, mail) in page.iter().enumerate().skip(start) {
            if read > 0 && budget.spent(host) {
                break 'pages;
            }
            read += 1;
            let handled = |last: &mut Option<String>, at: &mut u32| {
                *last = Some(mail.clone());
                *at = offset + i as u32 + 1;
            };
            let Ok(view) = host.get_as_system(mail) else {
                handled(&mut last, &mut at);
                continue;
            };
            // without the mark, a mail in place needs nothing
            if marked.is_empty() && rooms.in_place(&view, room, private) {
                handled(&mut last, &mut at);
                continue;
            }
            let Some(plan) = crate::relocate::plan(
                host, mail, &view, room, private, marked, true, &mut rooms, tally,
            )?
            else {
                handled(&mut last, &mut at);
                continue;
            };
            if (plan.heavy && (busy || moves > 0)) || (moves > 0 && budget.half_spent(host)) {
                // a large mail waits for a call in which it is the first work
                alone = plan.heavy;
                break 'pages;
            }
            moves += 1;
            busy = true;
            worked = true;
            handled(&mut last, &mut at);
            let heavy = plan.heavy;
            half_done = crate::relocate::carry_out(host, plan, budget, tally)?.state;
            if half_done.is_some() || heavy {
                break 'pages;
            }
        }
        offset += limit;
        limit = MAILS_PAGE;
    }
    let left = left_earlier || tally.left_count() > left_before;
    if through && half_done.is_none() {
        // every mail is through: the mark goes, unless a mail stayed behind in this pass
        // a write-protected mailbox keeps it (kernel 0.13.0-beta.7): a later pass empties it
        if !marked.is_empty() && !left && crate::protect::protected_by(&mailbox_view).is_none() {
            host.order_as_system(
                &json!([{ "op": "update", "id": id, "types": { MAILBOX: { "movedFrom": null } } }]),
            )?;
        }
        return Ok(Pass {
            state: None,
            worked,
        });
    }
    let mut state = json!({ "mailbox": id, "room": room, "at": at });
    if alone {
        state["alone"] = json!(true);
    }
    if let Some(l) = last {
        state["last"] = json!(l);
    }
    if let Some(p) = half_done {
        state["pending"] = p;
    }
    if left {
        state["left"] = json!(true);
    }
    Ok(Pass {
        state: Some(state),
        worked,
    })
}

/// The events of a hook call in phase `commit`: `triggers`, or the parameters themselves for one
/// event. Called as an operation (no phase `commit`), there are none.
fn events(params: &Value) -> Vec<&Value> {
    if params.get("phase").and_then(Value::as_str) != Some("commit") {
        return vec![];
    }
    match params.get("triggers").and_then(Value::as_array) {
        Some(t) if !t.is_empty() => t.iter().collect(),
        _ => vec![params],
    }
}

/// Whether an event is a link or unlink of the mailbox at `room` of `mail:Mailbox.room` (another
/// type on the object may use the end name `room` too).
fn of_mailbox_room(e: &Value, on: &str) -> bool {
    e.get("on").and_then(Value::as_str) == Some(on)
        && e.get("end").and_then(Value::as_str) == Some("room")
        && e.get("reference").and_then(Value::as_str) == Some(LINK_MAILBOX_ROOM)
}

/// Every room the order linked the mailbox to at `room`, from its link events. Unlinks do not
/// count: the kernel lists identical events once, so a link made again after an unlink would not
/// show twice. These do not depend on what the kernel lists in a view, which holds only ends its
/// reader can read, at most 100 per end, by end name. A link event without `other` cannot be
/// checked and is refused.
fn rooms_linked_here(params: &Value) -> Result<Vec<String>, String> {
    let mut rooms: Vec<String> = vec![];
    for e in events(params)
        .into_iter()
        .filter(|e| of_mailbox_room(e, "link"))
    {
        let other = e
            .get("other")
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| {
                error(
                    "mail.bad_params",
                    "a link event names no room",
                    json!({ "hint": "report this to the operator of the instance" }),
                )
            })?;
        if !rooms.contains(&other) {
            rooms.push(other);
        }
    }
    Ok(rooms)
}

/// `system` reads every mailbox in the room tree. One it cannot read is gone, or lies in a room
/// outside the tree (a room without `parent`, or below one), where rights from the root do not
/// reach: its room cannot be checked, and it would open that room once the room is hung into the
/// tree again (a `parent` link runs no hook of mail). The two cannot be told apart, so if the
/// order linked the mailbox at `room`, it is refused (also a mailbox linked and deleted in one
/// order, or one `createMailbox` makes below a room outside the tree); otherwise (created only,
/// unlinked or updated, or called as an operation) it passes.
fn unseen(params: &Value, id: &str) -> Result<Value, String> {
    let linked_here = events(params).iter().any(|e| of_mailbox_room(e, "link"));
    if !linked_here {
        return Ok(json!({}));
    }
    Err(error(
        "mail.no_room_of_its_own",
        "the mailbox is gone or lies outside the room tree, where its room cannot be checked",
        json!({ "id": id, "hint": "create mailboxes with createMailbox below a room of the room tree, and link a mailbox only while its room lies in the tree" }),
    ))
}

/// `checkMailboxRoom` (hook, phase `commit` on creating a mailbox and on a link or unlink at its
/// end `room`, phase `before` on creating one):
/// what lies in a mailbox's room is read by the readers of the mailbox, so a mailbox may only point
/// to its own room, however the link was made (the kernel lets whoever writes the mailbox link it
/// to any room they can read). On the end state of the order, as carrier `system`: the mailbox lies
/// in the room it points to, and that room passes the checks of `linkMailboxRoom`. Otherwise the
/// whole order is refused (`mail.no_room_of_its_own`, `mail.room_shared`). Every room the order
/// linked at `room` must be one `system` reads; the kernel hides links to rooms it cannot read. A
/// mailbox that points to no room passes, and so does one `system` cannot read (gone, or outside
/// the room tree) unless the order linked it at `room`. Called as an operation, the events of an
/// order do not count. The identity that started the order need not read the mailbox: the checks
/// hold for everyone, and one who cannot read it gets the same error ids without the rooms or
/// mailboxes involved in `params`; one who reads it gets errors that may name them.
///
/// In phase `before` of `link` at `room` it refuses a second room beside the one the mailbox points
/// to (`mail.no_room_of_its_own`), for anyone but the module's carrier `system`.
/// In phase `before` of `create` it refuses attaching `mail:Mailbox` to an existing object
/// (`mail.no_attach`): that object keeps its own creation time and could pass as made with a room.
/// In phase `before` of `create` and `update` it refuses setting `connection` by anyone but the
/// carrier `system` (`mail.connection_fixed`): only `createConnectionMailbox` binds a mailbox to a
/// mailbox connection.
pub fn check_mailbox_room(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("phase").and_then(Value::as_str) == Some("before") {
        // a mailbox points to one room: a second one is not linked beside it, not even in the
        // middle of an order (where the kernel would let the end hold two rooms until the order
        // ends); the module itself moves a mailbox by unlinking first
        if params.get("on").and_then(Value::as_str) == Some("link")
            && params.get("end").and_then(Value::as_str) == Some("room")
            && !host.is_system()?
        {
            let id = str_param(params, "id").unwrap_or_default();
            let other = params.get("other").and_then(Value::as_str);
            let has = host
                .get_as_system(&id)
                .map(|v| crate::freeze::refs(&v, "room"))
                .unwrap_or_default();
            if has.iter().any(|r| Some(r.as_str()) != other) {
                return Err(error(
                    "mail.no_room_of_its_own",
                    "the mailbox already points to a room",
                    json!({ "id": id, "end": "room", "hint": "rooms of mailboxes are linked by createMailbox and linkMailboxRoom; do not link other rooms" }),
                ));
            }
            return Ok(json!({}));
        }
        if params
            .get("op")
            .and_then(|o| o.get("op"))
            .and_then(Value::as_str)
            == Some("attach")
        {
            return Err(error(
                "mail.no_attach",
                "a mailbox cannot be attached to an existing object",
                json!({ "hint": "create a new mailbox with createMailbox" }),
            ));
        }
        // a mailbox hung on someone else's connection would take its imports and drafts
        let sets_connection = params
            .get("op")
            .and_then(|o| o.get("types"))
            .and_then(|t| t.get(MAILBOX))
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key("connection"));
        let sets_seq = params
            .get("op")
            .and_then(|o| o.get("types"))
            .and_then(|t| t.get(MAILBOX))
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key("queueSeq"));
        if sets_seq && !host.is_system()? {
            return Err(error(
                "mail.module_only",
                "queueSeq of a mailbox is written only by the module",
                json!({ "id": params.get("id"), "attribute": "queueSeq", "hint": "leave queueSeq out" }),
            ));
        }
        // the rooms a moved mailbox lay in decide which rooms its mails leave
        let sets_moved = params
            .get("op")
            .and_then(|o| o.get("types"))
            .and_then(|t| t.get(MAILBOX))
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key("movedFrom"));
        if sets_moved && !host.is_system()? {
            return Err(error(
                "mail.module_only",
                "movedFrom of a mailbox is written only by the module",
                json!({ "id": params.get("id"), "attribute": "movedFrom", "hint": "leave movedFrom out; linkMailboxRoom sets it" }),
            ));
        }
        if sets_connection && !host.is_system()? {
            return Err(error(
                "mail.connection_fixed",
                "the connection of a mailbox is set only by the module",
                json!({ "id": params.get("id"), "hint": "let the depositing drone call createConnectionMailbox" }),
            ));
        }
        // mails per minute: a whole number from 1 to 600 (null removes it, the default applies)
        let rate = params
            .get("op")
            .and_then(|o| o.get("types"))
            .and_then(|t| t.get(MAILBOX))
            .and_then(|m| m.get("sendRate"))
            .filter(|v| !v.is_null());
        if let Some(r) = rate
            && r.as_i64().is_none_or(|n| !(1..=600).contains(&n))
        {
            return Err(error(
                "mail.bad_send_rate",
                "sendRate must be a whole number of mails per minute, from 1 to 600",
                json!({ "id": params.get("id"), "sendRate": r, "hint": "for example 30; leave it out for the default of 30" }),
            ));
        }
        // days a sent mail waits for bounces: a whole number from 1 to 365 (null: 30)
        let wait = params
            .get("op")
            .and_then(|o| o.get("types"))
            .and_then(|t| t.get(MAILBOX))
            .and_then(|m| m.get("bounceWait"))
            .filter(|v| !v.is_null());
        if let Some(w) = wait
            && w.as_i64()
                .is_none_or(|n| !(1..=crate::inbox::BOUNCE_WAIT_MAX).contains(&n))
        {
            return Err(error(
                "mail.bad_bounce_wait",
                "bounceWait must be a whole number of days, from 1 to 365",
                json!({ "id": params.get("id"), "bounceWait": w, "hint": "for example 30; leave it out for the default of 30" }),
            ));
        }
        // the sender address: an address (null removes it, smtpAccount or account apply)
        let from = params
            .get("op")
            .and_then(|o| o.get("types"))
            .and_then(|t| t.get(MAILBOX))
            .and_then(|m| m.get("sendFrom"))
            .filter(|v| !v.is_null());
        if let Some(f) = from
            && f.as_str().is_none_or(|a| !crate::reply::address_ok(a))
        {
            return Err(error(
                "mail.bad_params",
                "sendFrom must be an e-mail address",
                json!({ "id": params.get("id"), "param": "sendFrom", "sendFrom": f, "hint": "give the address mails are sent from, such as office@example.org" }),
            ));
        }
        let window = params
            .get("op")
            .and_then(|o| o.get("types"))
            .and_then(|t| t.get(MAILBOX))
            .and_then(|m| m.get("sendWindow"))
            .filter(|v| !v.is_null());
        if let Some(w) = window
            && w.as_i64().is_none_or(|n| !(1..=1000).contains(&n))
        {
            return Err(error(
                "mail.bad_send_window",
                "sendWindow must be a whole number of mails, from 1 to 1000",
                json!({ "id": params.get("id"), "sendWindow": w, "hint": "for example 10; leave it out for the default of 10" }),
            ));
        }
        return Ok(json!({}));
    }
    let id = str_param(params, "id").ok_or_else(|| error("mail.bad_params", "id is required", json!({ "param": "id", "hint": "the kernel calls this hook with the id of the mailbox" })))?;
    let view = match host.get_as_system(&id) {
        Ok(v) => v,
        Err(e) if error_id(&e).as_deref() == Some("object.not_found") => {
            return unseen(params, &id);
        }
        Err(e) => return Err(e),
    };
    if part(&view, MAILBOX).is_none() {
        return Ok(json!({}));
    }
    let id = view
        .get("id")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or(id);
    // the checks hold for everyone who starts the order; one who cannot read the mailbox (yet) -
    // a person whose own mailbox, or the owner of a connection whose mailbox, the module's carrier
    // makes in the operation before handing on the rights - learns only which check failed, not
    // the rooms involved
    let readable = host.may(&id, "read@mail:Mailbox")?;
    check_rooms_of(host, params, &id, &view).map_err(|e| {
        if readable {
            return e;
        }
        let kernel: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
        match kernel.get("error_id").and_then(Value::as_str) {
            Some(eid) if eid.starts_with("mail.") => error(
                eid,
                "the mailbox's room does not fit",
                json!({ "id": id, "hint": "rooms of mailboxes are linked by createMailbox and linkMailboxRoom; do not link other rooms" }),
            ),
            _ => e,
        }
    })?;
    Ok(json!({}))
}

/// The room checks of `checkMailboxRoom` for a mailbox `id` with its view as the carrier.
fn check_rooms_of(host: &dyn Host, params: &Value, id: &str, view: &Value) -> Result<(), String> {
    let id = id.to_string();
    let mut linked: Vec<String> = view
        .get("references")
        .and_then(|r| r.get("room"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let truncated = view
        .get("referencesTruncated")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|e| e.as_str() == Some("room")));
    if truncated {
        return Err(error(
            "mail.no_room_of_its_own",
            "the kernel did not list all objects the mailbox points to at room",
            json!({ "id": id, "hint": "remove other types with an end room from the mailbox" }),
        ));
    }
    // Every room the order linked at `room` counts, also one the view does not show: a room
    // `system` cannot read (its room object lies outside the room tree) is refused here, any other
    // must be the mailbox's own room like every listed one.
    for other in rooms_linked_here(params)? {
        if linked.contains(&other) {
            continue;
        }
        match host.get_as_system(&other) {
            Ok(_) => linked.push(other),
            Err(e) if error_id(&e).as_deref() == Some("object.not_found") => {
                return Err(error(
                    "mail.no_room_of_its_own",
                    "the mailbox points to a room whose room object lies outside the room tree, where it cannot be checked",
                    json!({ "id": id, "room": other, "hint": "rooms of mailboxes are linked by createMailbox and linkMailboxRoom; do not link other rooms" }),
                ));
            }
            Err(e) => return Err(e),
        }
    }
    if linked.is_empty() {
        return Ok(());
    }
    // the mailbox lies in the room it points to (besides, perhaps, a work room), and points to one
    let rooms = crate::work::rooms_of(view);
    if rooms.is_empty() {
        return Err(error(
            "mail.order_result",
            "the kernel did not say where the mailbox lies",
            json!({ "id": id, "hint": "try again; if it persists, the kernel's object view lacks rooms" }),
        ));
    }
    if let Some(other) = linked.iter().find(|r| !rooms.contains(r)) {
        return Err(error(
            "mail.no_room_of_its_own",
            "the mailbox points to a room it does not lie in",
            json!({ "id": id, "room": other, "hint": "rooms of mailboxes are linked by createMailbox and linkMailboxRoom; do not link other rooms" }),
        ));
    }
    linked.sort();
    linked.dedup();
    if linked.len() > 1 {
        return Err(error(
            "mail.no_room_of_its_own",
            "the mailbox points to more than one room",
            json!({ "id": id, "room": linked[1], "hint": "rooms of mailboxes are linked by createMailbox and linkMailboxRoom; do not link other rooms" }),
        ));
    }
    let location = linked[0].clone();
    check_own_room(
        host,
        &id,
        view,
        &location,
        "rooms of mailboxes are linked by createMailbox and linkMailboxRoom; do not link other rooms",
    )
    .map(|_| ())
}

/// The groups, assignments and memberships placed in `room`, as the carrier reads them (`query`
/// with the filter key `room`, kernel feature `query-room`), that the kernel would not end as its
/// own when the room is deleted: deleting the room ends its seat groups, their memberships and
/// assignments as the kernel (the right to delete the room is enough), but any other group,
/// assignment or membership lying there (a direct assignment of `mail:reader` from before the
/// seats, a membership in a group of another room, say) ends only with `grant` on it, which the
/// module's carriers do not hold there. `blockers` cannot tell: its trial deletes as the guardian
/// role, and the rights count only at the real delete, whose refusal would abort the delete of
/// the mailbox. `Ok(None)`: only seats; `Ok(Some(reason))`: the room stays, `grants` for such an
/// object, `grants_unknown` when the carrier cannot read groups, assignments and memberships at
/// the room (it could not see them) or there are more than it reads. The carrier reads them in
/// `mail` and `mail-private` and in the rooms below them (profile `keeper`), so the room must lie
/// there; `may(room, "read@base:Group")` cannot ask this, since it asks for a part `base:Group` of
/// the room itself and is always `false`.
fn ordinary_grants(host: &dyn Host, room: &str) -> Result<Option<&'static str>, String> {
    let mut inside = false;
    for name in [crate::work::MODULE_ROOM, crate::work::PRIVATE_ROOM] {
        if let Ok(r) = crate::work::room_id(host, name)
            && crate::work::within(host, room, &r)?
        {
            inside = true;
            break;
        }
    }
    if !inside {
        return Ok(Some("grants_unknown"));
    }
    // the objects of type `t` placed in the room, `None` when there are more than `pages` pages
    let placed = |t: &str, pages: u32| -> Result<Option<Vec<Value>>, String> {
        let mut out: Vec<Value> = vec![];
        let mut after: Option<String> = None;
        for _ in 0..pages {
            let mut filter = json!({ "room": room, "references": true, "limit": GRANTS_PAGE });
            if let Some(a) = &after {
                filter["after"] = json!(a);
            }
            let found = host.query_as_system(t, &filter)?;
            out.extend(
                found
                    .get("items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
            match found.get("next").and_then(Value::as_str) {
                Some(n) if after.as_deref() != Some(n) => after = Some(n.to_string()),
                Some(_) => return Ok(None),
                None => return Ok(Some(out)),
            }
        }
        Ok(None)
    };
    // a seat group of this room: marked by the kernel (`base:Group.seat`) and named after the room
    let seat_group = |g: &Value| {
        crate::import::part(g, GROUP).is_some_and(|a| {
            a.get("seat")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
                && a.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.starts_with(&format!("seat:{room}:")))
        })
    };
    let Some(groups) = placed(GROUP, 1)? else {
        return Ok(Some("grants_unknown"));
    };
    if !groups.iter().all(seat_group) {
        return Ok(Some("grants"));
    }
    // a group named by a reference of an assignment or membership is a seat group of this room
    let of_seat = |o: &Value, end: &str| {
        crate::freeze::refs(o, end)
            .into_iter()
            .next()
            .is_some_and(|g| {
                groups
                    .iter()
                    .any(|x| x.get("id").and_then(Value::as_str) == Some(g.as_str()))
                    || host.get_as_system(&g).is_ok_and(|x| seat_group(&x))
            })
    };
    let Some(assignments) = placed(ASSIGNMENT, 1)? else {
        return Ok(Some("grants_unknown"));
    };
    if !assignments.iter().all(|a| of_seat(a, "holder")) {
        return Ok(Some("grants"));
    }
    // one membership per holder of a seat: read in pages
    let Some(memberships) = placed(MEMBERSHIP, MEMBERSHIP_PAGES)? else {
        return Ok(Some("grants_unknown"));
    };
    if !memberships.iter().all(|m| of_seat(m, "group")) {
        return Ok(Some("grants"));
    }
    Ok(None)
}

/// How many groups, assignments or memberships of a room `ordinary_grants` reads in one page; a
/// room with more groups or assignments stays (a mailbox room holds a seat group per seat and an
/// assignment per seat profile), and one with more memberships than `MEMBERSHIP_PAGES` pages.
const GRANTS_PAGE: u32 = 200;
const MEMBERSHIP_PAGES: u32 = 10;
const GROUP: &str = "base:Group";
const ASSIGNMENT: &str = "base:Assignment";
const MEMBERSHIP: &str = "base:GroupMembership";

/// Why the room of a deleted mailbox has to stay, `None` when nothing stands in the way of
/// deleting it as the carrier: `unreadable`, `kind`, `in_use` (another live mailbox than `mailbox`
/// points to it), `rights`, `grants`, `grants_unknown`, `not_empty`, `referenced`, or the error id
/// a check or the kernel's trial answered. `dropMailboxRoom` asks it before it deletes, and the
/// phase `leftRooms` of `prepareStock` asks it again for each room it lists (`mailbox` empty).
pub(crate) fn room_stays(host: &dyn Host, room: &str, mailbox: &str) -> Option<String> {
    let Ok(rv) = host.get_as_system(room) else {
        return Some("unreadable".into());
    };
    if kind_of(&rv).as_deref() != Some(ROOM_KIND) {
        return Some("kind".into());
    }
    // another live mailbox linked to the room (made before rooms were checked) keeps it
    if link_ends(&rv, "roomMailbox")
        .into_iter()
        .any(|m| m != mailbox && host.get_as_system(&m).is_ok())
    {
        return Some("in_use".into());
    }
    let refused = |e: &str| Some(error_id(e).unwrap_or_else(|| "refused".into()));
    // the right to delete the room itself (blocks included), which the trial does not ask
    match host.may_as_system(room, "delete") {
        Ok(true) => {}
        Ok(false) => return Some("rights".into()),
        Err(e) => return refused(&e),
    }
    match ordinary_grants(host, room) {
        Ok(None) => {}
        Ok(Some(reason)) => return Some(reason.into()),
        Err(e) => return refused(&e),
    }
    match host.blockers_as_system(&[room.to_string()]) {
        Ok(a) => {
            let blocked = a
                .get("blockers")
                .and_then(Value::as_array)
                .is_some_and(|b| !b.is_empty())
                || a.get("more_hidden").and_then(Value::as_bool) == Some(true)
                || a.get("total").and_then(Value::as_u64).unwrap_or(0) > 0;
            blocked.then(|| "referenced".into())
        }
        Err(e) => Some(match error_id(&e).as_deref() {
            Some("room.not_empty") => "not_empty".into(),
            Some(other) => other.into(),
            None => "refused".into(),
        }),
    }
}

/// `dropMailboxRoom` (hook, phase `after` of `delete` on `mail:Mailbox`, kernel 0.13.0-beta.5):
/// the room of a deleted mailbox goes with it, as the carrier; the kernel ends the room's seat
/// groups, their memberships and assignments with it. The room is read from the deleted
/// mailbox's link `room` (the kernel keeps the links of a deleted object). The delete is written
/// in the order that deletes the mailbox, and a refused order aborts that whole order (the kernel
/// has no savepoints, and the room cannot go in a transaction of its own: the delete ends
/// memberships, which no transaction writes, and a transaction beside the open order would still
/// see the mailbox alive). So the delete is written only after every check that can refuse it:
/// a room of the kind `mail:mailbox` linked to no other live mailbox, which the carrier may
/// delete (`may`), in which no group, assignment or membership lies but the room's own seats
/// (`ordinary_grants`, the rights the trial does not ask), and for which the kernel's trial
/// (`blockers`) finds nothing in the way (live references, objects left in the room, locks,
/// frozen objects, an order of an invited agent, which ends no seat). Otherwise the room stays
/// as it is, the answer names the reason, and `prepareStock` lists it (phase `leftRooms`).
/// Answers `{room, deleted, reason?}`; `reason` one of `unreadable`, `kind`, `in_use`, `rights`,
/// `grants`, `grants_unknown`, `not_empty`, `referenced`, or the error id the trial or a check
/// answered.
pub fn drop_mailbox_room(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let Some(id) = str_param(params, "id") else {
        return Ok(json!({ "room": null, "deleted": false }));
    };
    // a hook after a delete only (also a mailbox deleted with a whole of another module); detaching
    // the mailbox type runs the same hook with another op and leaves the room
    if params.get("phase").and_then(Value::as_str) != Some("after")
        || params
            .get("op")
            .and_then(|o| o.get("op"))
            .and_then(Value::as_str)
            .is_some_and(|o| o != "delete")
    {
        return Ok(json!({ "room": null, "deleted": false }));
    }
    let Some(room) = host
        .ends_as_system(&id, "room", 0, 1)
        .unwrap_or_default()
        .into_iter()
        .next()
    else {
        return Ok(json!({ "room": null, "deleted": false }));
    };
    if let Some(reason) = room_stays(host, &room, &id) {
        return Ok(json!({ "room": room, "deleted": false, "reason": reason }));
    }
    // every refusal the kernel would answer was asked above; a refusal here would abort the
    // delete of the mailbox as well, whatever this hook answered
    host.order_as_system(&json!([{ "op": "delete", "id": room }]))?;
    Ok(json!({ "room": room, "deleted": true }))
}
