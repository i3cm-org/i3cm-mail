//! The cursors of the stock runs (`prepareStock`, `freezeStock`, `upgradeStock`) as the caller
//! sees them. A run pages through the stock as the carrier, so its position may be an object the
//! caller cannot read. Such a cursor is handed out sealed: `s1.` and the cursor encrypted with a
//! key of the tenant only the module reads (`mail:CursorKey`, made by the lifecycle hook `setup`),
//! so the caller can give it back but not tell what it names. A cursor that names no object, or
//! one the caller reads, is handed out as it is. A cursor given back is taken when it is sealed
//! for this run and parameter, or when it is plain and names no object or one the caller reads;
//! any other (sealed for another run or parameter, changed, or a plain one naming an object the
//! caller cannot read or none at all) is `mail.bad_params`. So a made-up plain cursor cannot be
//! used to look between the objects the caller cannot read; a run begun before this version with
//! such a cursor starts again (the runs are idempotent).
//!
//! The seal is a deterministic authenticated encryption built from HMAC-SHA-256 alone (the
//! synthetic-IV construction): the IV is the MAC of the plain cursor, the keystream the MAC of the
//! IV and a block counter, and opening checks the IV against the cursor it decrypts to.

use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::import::part;
use crate::{Host, error};

/// The type holding the tenant's key of the sealed cursors, in the module room `mail`, written and
/// read by the module alone.
pub const CURSOR_KEY: &str = "mail:CursorKey";
/// What a sealed cursor begins with.
const SEALED: &str = "s1.";
/// Keys looked at when a cursor is opened (two calls may make one each at the very start).
const KEYS_READ: usize = 10;
/// The longest cursor taken.
const MAX_CURSOR: usize = 8192;

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    // HMAC takes a key of any length
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("any key length");
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().into()
}

fn keystream(key: &[u8], iv: &[u8], data: &mut [u8]) {
    for (i, chunk) in data.chunks_mut(32).enumerate() {
        let block = hmac(key, &[b"stream", iv, &(i as u32).to_be_bytes()]);
        for (d, k) in chunk.iter_mut().zip(block) {
            *d ^= k;
        }
    }
}

fn plain(op: &str, param: &str, raw: &str) -> Vec<u8> {
    format!("{op}\n{param}\n{raw}").into_bytes()
}

/// `raw` sealed for the parameter `param` of the run `op` with `key`.
fn seal_with(key: &[u8], op: &str, param: &str, raw: &str) -> String {
    use base64::Engine;
    let mut data = plain(op, param, raw);
    let iv = &hmac(key, &[b"iv", &data])[..16];
    keystream(key, iv, &mut data);
    let mut token = iv.to_vec();
    token.extend(data);
    format!(
        "{SEALED}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token)
    )
}

/// The cursor `token` sealed for the parameter `param` of the run `op` with `key`, or none.
fn open_with(key: &[u8], op: &str, param: &str, token: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(token.strip_prefix(SEALED)?)
        .ok()?;
    if bytes.len() < 16 {
        return None;
    }
    let (iv, ct) = bytes.split_at(16);
    let mut data = ct.to_vec();
    keystream(key, iv, &mut data);
    let check = &hmac(key, &[b"iv", &data])[..16];
    if check.iter().zip(iv).fold(0u8, |a, (x, y)| a | (x ^ y)) != 0 {
        return None;
    }
    let text = String::from_utf8(data).ok()?;
    let (o, rest) = text.split_once('\n')?;
    let (p, raw) = rest.split_once('\n')?;
    (o == op && p == param).then(|| raw.to_string())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len().is_multiple_of(2) && s.len() >= 32)
        .then(|| {
            (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
                .collect()
        })
        .flatten()
}

/// The tenant's keys, oldest id first. There is one; only two calls that find none at the very
/// same moment make one each, so the first `KEYS_READ` cover every key there can be.
pub(crate) fn keys(host: &dyn Host) -> Result<Vec<Vec<u8>>, String> {
    let page = host.query_as_system(CURSOR_KEY, &json!({ "limit": KEYS_READ }))?;
    let mut found: Vec<(String, Vec<u8>)> = vec![];
    for item in crate::import::items(&page).0 {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let key_of = |v: &Value| {
            part(v, CURSOR_KEY)
                .and_then(|a| a.get("key"))
                .and_then(Value::as_str)
                .and_then(unhex)
        };
        let key = match key_of(&item) {
            Some(k) => Some(k),
            None => host.get_as_system(id).ok().as_ref().and_then(key_of),
        };
        if let Some(k) = key {
            found.push((id.to_string(), k));
        }
    }
    found.sort();
    Ok(found.into_iter().map(|(_, k)| k).collect())
}

/// 32 bytes from the system's random source (`wasi:random` in the kernel).
fn system_random(k: &mut [u8]) -> Result<(), String> {
    getrandom::fill(k).map_err(|e| e.to_string())
}

/// Makes the tenant's key when there is none, as the carrier, in the module room, in a
/// transaction of its own (`tx::alone`), so that a refusal aborts only that: for the first run
/// that seals a cursor when `setup` has not made it (`key_with`); `random` fills the key. The
/// lifecycle hook makes it in its own order instead (`ensure_key_in_order_with`).
pub(crate) fn ensure_key_with(
    host: &dyn Host,
    random: impl Fn(&mut [u8]) -> Result<(), String>,
) -> Result<(), String> {
    if !keys(host)?.is_empty() {
        return Ok(());
    }
    let mut k = vec![0u8; 32];
    random(&mut k).map_err(|reason| {
        error(
            "mail.no_random",
            "the system's random source failed",
            json!({ "reason": reason, "hint": "call again later" }),
        )
    })?;
    let room = crate::work::room_id(host, crate::work::MODULE_ROOM)?;
    let budget = crate::work::Budget::start(host);
    crate::tx::alone(
        host,
        &json!([{ "op": "create", "ref": "cursorKey", "room": room, "types": { CURSOR_KEY: { "key": hex(&k) } } }]),
        &budget,
    )?;
    Ok(())
}

/// `ensure_key_with` the system's random source (the runs make the key through `key_with`).
#[cfg(test)]
pub(crate) fn ensure_key(host: &dyn Host) -> Result<(), String> {
    ensure_key_with(host, system_random)
}

/// Makes the tenant's key when there is none, as the carrier, in the module room, in the open
/// order: for the lifecycle hook `setup`, whose order is the activation or upgrade itself. A
/// transaction beside that order cannot make it: the sync writes the module's rooms in that order
/// (and holds them), so a request naming the module room is refused (`tx.written_in_order`) or
/// waits for the lock (`order.retry`), and the key never came. An `order` that fails in module
/// code discards the whole order even when the error is caught, so the create is only sent after
/// asking first what it needs: the module room known (`mail.no_room`) and the carrier allowed to
/// create the key there (`may`, `mail.no_cursor_key` otherwise); a failed random source is
/// `mail.no_random`. Each of these writes nothing, and `setup` passes it over: the first stock run
/// that seals a cursor makes the key then (`key_with`).
pub(crate) fn ensure_key_in_order_with(
    host: &dyn Host,
    random: impl Fn(&mut [u8]) -> Result<(), String>,
) -> Result<(), String> {
    if !keys(host)?.is_empty() {
        return Ok(());
    }
    let mut k = vec![0u8; 32];
    random(&mut k).map_err(|reason| {
        error(
            "mail.no_random",
            "the system's random source failed",
            json!({ "reason": reason, "hint": "call again later" }),
        )
    })?;
    let room = crate::work::room_id(host, crate::work::MODULE_ROOM)?;
    if !host.may_as_system(&room, &format!("create@{CURSOR_KEY}"))? {
        return Err(error(
            "mail.no_cursor_key",
            "the module's carrier may not create the key of the sealed cursors in the module room",
            json!({ "hint": "the first stock run that seals a cursor makes it" }),
        ));
    }
    host.order_as_system(
        &json!([{ "op": "create", "ref": "cursorKey", "room": room, "types": { CURSOR_KEY: { "key": hex(&k) } } }]),
    )?;
    Ok(())
}

/// The attribute of the tenant's key that keeps where the schedule `freezeReady` goes on: the id
/// of the last candidate a run looked at (none: from the start). The key is the module's one
/// object of the tenant that only the module reads and writes, so the position lives there.
pub const FREEZE_AFTER: &str = "freezeAfter";

/// The first of the tenant's keys by id (the one `key_with` seals with), as the carrier reads it:
/// its id and view.
fn first_key_object(host: &dyn Host) -> Result<Option<(String, Value)>, String> {
    let page = host.query_as_system(CURSOR_KEY, &json!({ "limit": KEYS_READ }))?;
    let mut found: Vec<(String, Value)> = crate::import::items(&page)
        .0
        .into_iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.to_string();
            Some((id, item))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found.into_iter().next())
}

/// Where the schedule `freezeReady` goes on (`FREEZE_AFTER` of the tenant's first key), none
/// without a key or a position.
pub(crate) fn freeze_position(host: &dyn Host) -> Result<Option<String>, String> {
    let Some((id, item)) = first_key_object(host)? else {
        return Ok(None);
    };
    let of = |v: &Value| {
        part(v, CURSOR_KEY)
            .and_then(|a| a.get(FREEZE_AFTER))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    // a page without the parts: the object read
    if part(&item, CURSOR_KEY).is_some() {
        return Ok(of(&item));
    }
    Ok(host.get_as_system(&id).ok().as_ref().and_then(of))
}

/// Keeps where the schedule `freezeReady` goes on (`position`, none: from the start) at the
/// tenant's first key, in a transaction of its own (`tx::alone`); without a key it is made first
/// (`ensure_key_with`).
pub(crate) fn store_freeze_position(
    host: &dyn Host,
    position: Option<&str>,
    budget: &crate::work::Budget,
) -> Result<(), String> {
    let id = match first_key_object(host)? {
        Some((id, _)) => id,
        None => {
            ensure_key_with(host, system_random)?;
            first_key_object(host)?.map(|(id, _)| id).ok_or_else(|| {
                error(
                    "mail.no_cursor_key",
                    "the key of the sealed cursors cannot be read",
                    json!({ "hint": "call again later" }),
                )
            })?
        }
    };
    crate::tx::alone(
        host,
        &json!([{ "op": "update", "id": id, "types": { CURSOR_KEY: { FREEZE_AFTER: position } } }]),
        budget,
    )?;
    Ok(())
}

/// `ensure_key_in_order_with` the system's random source.
pub(crate) fn ensure_key_in_order(host: &dyn Host) -> Result<(), String> {
    ensure_key_in_order_with(host, system_random)
}

/// The key to seal with: the tenant's first by id. Without one (a kernel that has not run `setup`
/// of this version yet, or a `setup` that could not make it) it is made here, once.
pub(crate) fn key_with(
    host: &dyn Host,
    random: impl Fn(&mut [u8]) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    if let Some(k) = keys(host)?.into_iter().next() {
        return Ok(k);
    }
    ensure_key_with(host, random)?;
    keys(host)?.into_iter().next().ok_or_else(|| {
        error(
            "mail.no_cursor_key",
            "the key of the sealed cursors cannot be read",
            json!({ "hint": "call again later" }),
        )
    })
}

fn key(host: &dyn Host) -> Result<Vec<u8>, String> {
    key_with(host, system_random)
}

/// The cursor `given` the caller handed back for the parameter `param` of the run `op`: a sealed
/// one opened, a plain one taken when the object it names (`object`) is none or one the caller
/// reads; none for none or an empty one.
pub(crate) fn open(
    host: &dyn Host,
    op: &str,
    param: &str,
    given: Option<&str>,
    object: impl Fn(&str) -> Option<&str>,
) -> Result<Option<String>, String> {
    let Some(g) = given.filter(|g| !g.is_empty()) else {
        return Ok(None);
    };
    let bad = || {
        error(
            "mail.bad_params",
            &format!("{param} is not a cursor of {op}"),
            json!({ "param": param, "hint": "give the cursor of the previous answer as it is, or leave it out to start" }),
        )
    };
    if g.len() > MAX_CURSOR {
        return Err(bad());
    }
    if !g.starts_with(SEALED) {
        return match object(g).filter(|o| !o.is_empty()) {
            Some(o) if host.get(o).is_err() => Err(bad()),
            _ => Ok(Some(g.to_string())),
        };
    }
    keys(host)?
        .iter()
        .find_map(|k| open_with(k, op, param, g))
        .map(Some)
        .ok_or_else(bad)
}

/// The cursor `raw` of the parameter `param` of the run `op` for the caller: as it is when the
/// object it names (`object(raw)`, none for a cursor naming none) is one the caller reads, else
/// sealed.
pub(crate) fn hand_out(
    host: &dyn Host,
    op: &str,
    param: &str,
    raw: Option<&str>,
    object: impl Fn(&str) -> Option<&str>,
) -> Result<Value, String> {
    let Some(r) = raw else {
        return Ok(Value::Null);
    };
    match object(r).filter(|o| !o.is_empty()) {
        Some(o) if host.get(o).is_err() => {
            Ok(json!(checked(seal_with(&key(host)?, op, param, r))?))
        }
        _ => Ok(json!(r)),
    }
}

/// `raw` sealed for the parameter `param` of the operation `op`, whatever it names: for a state the
/// caller hands back but can neither read nor make (the move of a mailbox's mails).
pub(crate) fn seal(host: &dyn Host, op: &str, param: &str, raw: &str) -> Result<String, String> {
    checked(seal_with(&key(host)?, op, param, raw))
}

/// A sealed cursor no longer than one `open` takes back; a longer one is refused when it is made,
/// not when it is handed back.
fn checked(sealed: String) -> Result<String, String> {
    if sealed.len() > MAX_CURSOR {
        return Err(error(
            "mail.cursor_too_long",
            "the state of the run does not fit into a cursor",
            json!({ "length": sealed.len(), "limit": MAX_CURSOR, "hint": "report this to the operator of the instance" }),
        ));
    }
    Ok(sealed)
}

/// A state sealed by `seal` for the parameter `param` of `op`; anything else is `mail.bad_params`.
pub(crate) fn open_sealed(
    host: &dyn Host,
    op: &str,
    param: &str,
    given: &str,
) -> Result<String, String> {
    let bad = || {
        error(
            "mail.bad_params",
            &format!("{param} is not a state of {op}"),
            json!({ "param": param, "hint": "give the next of the previous answer as it is, or leave it out to start" }),
        )
    };
    if given.len() > MAX_CURSOR || !given.starts_with(SEALED) {
        return Err(bad());
    }
    keys(host)?
        .iter()
        .find_map(|k| open_with(k, op, param, given))
        .ok_or_else(bad)
}

/// The object a cursor `<phase>:<id>` names.
pub(crate) fn after_phase(c: &str) -> Option<&str> {
    c.split_once(':').map(|(_, id)| id)
}

/// The object a cursor that is an id names.
pub(crate) fn whole(c: &str) -> Option<&str> {
    Some(c)
}

/// Ids of objects for the caller: those it reads, and how many others there are.
pub(crate) fn readable_ids(host: &dyn Host, ids: &[Value]) -> (Vec<Value>, usize) {
    let mut named = vec![];
    let mut others = 0;
    for v in ids {
        match v.as_str() {
            Some(id) if host.get(id).is_ok() => named.push(v.clone()),
            _ => others += 1,
        }
    }
    (named, others)
}

/// `alignLeft` of an answer for the caller: only documents it reads are named, the others are
/// counted in `alignLeftOthers`.
pub(crate) fn align_left_for_caller(host: &dyn Host, out: &mut Value) {
    let Some(list) = out.get("alignLeft").and_then(Value::as_array).cloned() else {
        return;
    };
    let (named, others) = readable_ids(host, &list);
    out["alignLeft"] = json!(named);
    if others > 0 {
        out["alignLeftOthers"] = json!(others);
    }
}

/// The objects a `firstFailure` of an answer names (`mail`, `mailbox`, `letterhead`, `id`, and
/// `params.id`), each only when the caller reads it (else null, `params.id` left out); also in
/// the answer's `inbox`.
pub(crate) fn failures_for_caller(host: &dyn Host, out: &mut Value) {
    for pointer in ["/firstFailure", "/inbox/firstFailure"] {
        let Some(f) = out.pointer_mut(pointer) else {
            continue;
        };
        for k in ["mail", "mailbox", "letterhead", "id"] {
            if f.get(k)
                .and_then(Value::as_str)
                .is_some_and(|o| host.get(o).is_err())
            {
                f[k] = Value::Null;
            }
        }
        if let Some(p) = f.get_mut("params").and_then(Value::as_object_mut)
            && p.get("id")
                .and_then(Value::as_str)
                .is_some_and(|o| host.get(o).is_err())
        {
            p.remove("id");
        }
    }
}

/// An error a stock run ends with, for the caller: every value of its parameters that names an
/// object the caller cannot read (one the carrier finds, or one that looks like an object id) is
/// left out, also inside lists and objects, as a key of an object, and as the id of a
/// `<phase>:<id>`; an object id in a longer text (the description, the hint, any parameter) is
/// replaced by `(hidden)`. When anything was, the description is a neutral one.
pub(crate) fn error_for_caller(host: &dyn Host, e: String) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(&e) else {
        return e;
    };
    if !v.is_object() || !hide(host, &mut v) {
        return e;
    }
    v["description"] = json!("the run stopped at an object you cannot read");
    v.to_string()
}

/// Whether a string names an object the caller cannot read (or one that looks like an object id
/// and is not found).
fn hidden(host: &dyn Host, s: &str) -> bool {
    let id = s.rsplit_once(':').map_or(s, |(_, id)| id);
    if id.is_empty() || id.len() > 64 || id.contains(' ') {
        return false;
    }
    host.get(id).is_err() && (host.get_as_system(id).is_ok() || object_like(id))
}

/// `s` with each object id in it the caller cannot read replaced by `(hidden)`, if any was.
fn scrub_text(host: &dyn Host, s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = String::new();
    let (mut i, mut from, mut any) = (0, 0, false);
    while i + 36 <= b.len() {
        let candidate = s.get(i..i + 36).filter(|c| object_like(c));
        let edge = |j: usize| j >= b.len() || !b[j].is_ascii_hexdigit() && b[j] != b'-';
        match candidate {
            Some(c) if (i == 0 || edge(i - 1)) && edge(i + 36) && host.get(c).is_err() => {
                out.push_str(&s[from..i]);
                out.push_str("(hidden)");
                i += 36;
                from = i;
                any = true;
            }
            _ => i += 1,
        }
    }
    any.then(|| {
        out.push_str(&s[from..]);
        out
    })
}

/// Leaves out of `v` what names an object the caller cannot read; whether anything was.
fn hide(host: &dyn Host, v: &mut Value) -> bool {
    match v {
        Value::Object(o) => {
            let before = o.len();
            o.retain(|k, x| !hidden(host, k) && !x.as_str().is_some_and(|s| hidden(host, s)));
            let mut any = o.len() != before;
            for x in o.values_mut() {
                any |= hide(host, x);
            }
            any
        }
        Value::Array(a) => {
            let before = a.len();
            a.retain(|x| !x.as_str().is_some_and(|s| hidden(host, s)));
            let mut any = a.len() != before;
            for x in a.iter_mut() {
                any |= hide(host, x);
            }
            any
        }
        Value::String(s) => match scrub_text(host, s) {
            Some(t) => {
                *s = t;
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// Whether a value looks like an object id (a UUID), which an error may name though no such
/// object is found.
fn object_like(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mac_is_hmac_sha256() {
        // RFC 4231, test case 2
        assert_eq!(
            hex(&hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"])),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_sealed_cursor_opens_only_with_its_key_and_run() {
        let k = [7u8; 32];
        let t = seal_with(&k, "prepareStock", "after", "rooms:0b7e-secret");
        assert!(t.starts_with(SEALED));
        assert!(!t.contains("secret"));
        assert_eq!(
            open_with(&k, "prepareStock", "after", &t).as_deref(),
            Some("rooms:0b7e-secret")
        );
        assert_eq!(open_with(&k, "freezeStock", "after", &t), None);
        assert_eq!(open_with(&k, "prepareStock", "inboxAfter", &t), None);
        assert_eq!(open_with(&[8u8; 32], "prepareStock", "after", &t), None);
        // one changed character fails
        let mut b = t.into_bytes();
        let last = b.len() - 1;
        b[last] = if b[last] == b'A' { b'B' } else { b'A' };
        assert_eq!(
            open_with(&k, "prepareStock", "after", &String::from_utf8(b).unwrap()),
            None
        );
        // a long cursor over several blocks
        let long = "x".repeat(200);
        assert_eq!(
            open_with(&k, "op", "p", &seal_with(&k, "op", "p", &long)).as_deref(),
            Some(long.as_str())
        );
    }
}
