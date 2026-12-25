//! The cursors of the stock runs (`prepareStock`, `freezeStock`, `upgradeStock`) as the caller
//! sees them. A run pages through the stock as the carrier, so its position may be an object the
//! caller cannot read. Such a cursor is handed out sealed: `s1.` and the cursor encrypted with a
//! key of the tenant only the module reads (`mail:CursorKey`, made with the first sealed cursor),
//! so the caller can give it back but not tell what it names. A cursor that names no object, or
//! one the caller reads, is handed out as it is. Every cursor the module ever handed out is taken
//! back: a sealed one is opened (one sealed by another run, or changed, is `mail.bad_params`), any
//! other is taken as it is, as from earlier versions.
//!
//! The seal is a deterministic authenticated encryption built from HMAC-SHA-256 alone (the
//! synthetic-IV construction): the IV is the MAC of the plain cursor, the keystream the MAC of the
//! IV and a block counter, and opening checks the IV against the cursor it decrypts to.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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
const MAX_CURSOR: usize = 2048;

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    for p in parts {
        inner.update(p);
    }
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn keystream(key: &[u8], iv: &[u8], data: &mut [u8]) {
    for (i, chunk) in data.chunks_mut(32).enumerate() {
        let block = hmac(key, &[b"stream", iv, &(i as u32).to_be_bytes()]);
        for (d, k) in chunk.iter_mut().zip(block) {
            *d ^= k;
        }
    }
}

fn plain(op: &str, raw: &str) -> Vec<u8> {
    format!("{op}\n{raw}").into_bytes()
}

/// `raw` sealed for the run `op` with `key`.
fn seal_with(key: &[u8], op: &str, raw: &str) -> String {
    use base64::Engine;
    let mut data = plain(op, raw);
    let iv = &hmac(key, &[b"iv", &data])[..16];
    keystream(key, iv, &mut data);
    let mut token = iv.to_vec();
    token.extend(data);
    format!(
        "{SEALED}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token)
    )
}

/// The cursor `token` sealed for the run `op` with `key`, or none.
fn open_with(key: &[u8], op: &str, token: &str) -> Option<String> {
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
    let (o, raw) = text.split_once('\n')?;
    (o == op).then(|| raw.to_string())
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

/// The tenant's keys, oldest id first.
fn keys(host: &dyn Host) -> Result<Vec<Vec<u8>>, String> {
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

/// 32 bytes no caller can tell: the random keys of the standard library's hash maps (the
/// system's random source), mixed with the time.
fn fresh_key(host: &dyn Host) -> Vec<u8> {
    use std::hash::{BuildHasher, Hasher};
    let mut seed = Sha256::new();
    for i in 0..4u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        seed.update(h.finish().to_le_bytes());
    }
    seed.update(host.now().to_rfc3339().as_bytes());
    seed.finalize().to_vec()
}

/// The key to seal with: the tenant's first, made (as the carrier, in the module room) when
/// there is none.
fn key(host: &dyn Host) -> Result<Vec<u8>, String> {
    if let Some(k) = keys(host)?.into_iter().next() {
        return Ok(k);
    }
    let k = fresh_key(host);
    let room = crate::work::room_id(host, crate::work::MODULE_ROOM)?;
    host.order_as_system(&json!([
        { "op": "create", "ref": "cursorKey", "room": room, "types": { CURSOR_KEY: { "key": hex(&k) } } }
    ]))?;
    // two calls at the very start may each make one: the first by id seals from then on, and a
    // cursor sealed with the other still opens
    Ok(keys(host)?.into_iter().next().unwrap_or(k))
}

/// The cursor `given` the caller handed back for the run `op` (its parameter `param`): a sealed
/// one opened, any other as it is; none for none or an empty one.
pub(crate) fn open(
    host: &dyn Host,
    op: &str,
    param: &str,
    given: Option<&str>,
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
        return Ok(Some(g.to_string()));
    }
    keys(host)?
        .iter()
        .find_map(|k| open_with(k, op, g))
        .map(Some)
        .ok_or_else(bad)
}

/// The cursor `raw` of the run `op` for the caller: as it is when the object it names
/// (`object(raw)`, none for a cursor naming none) is one the caller reads, else sealed.
pub(crate) fn hand_out(
    host: &dyn Host,
    op: &str,
    raw: Option<&str>,
    object: impl Fn(&str) -> Option<&str>,
) -> Result<Value, String> {
    let Some(r) = raw else {
        return Ok(Value::Null);
    };
    match object(r).filter(|o| !o.is_empty()) {
        Some(o) if host.get(o).is_err() => Ok(json!(seal_with(&key(host)?, op, r))),
        _ => Ok(json!(r)),
    }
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

/// An error a stock run ends with, for the caller: a parameter naming an object the caller cannot
/// read (one the carrier finds, or one not found at all) is left out.
pub(crate) fn error_for_caller(host: &dyn Host, e: String) -> String {
    let Ok(mut v) = serde_json::from_str::<Value>(&e) else {
        return e;
    };
    let Some(p) = v.get_mut("params").and_then(Value::as_object_mut) else {
        return e;
    };
    let before = p.len();
    p.retain(|_, x| match x.as_str() {
        Some(s) if !s.is_empty() && s.len() <= 64 && !s.contains(' ') => {
            host.get(s).is_ok() || host.get_as_system(s).is_err() && !object_like(s)
        }
        _ => true,
    });
    if p.len() == before {
        return e;
    }
    v.to_string()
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
        let t = seal_with(&k, "prepareStock", "rooms:0b7e-secret");
        assert!(t.starts_with(SEALED));
        assert!(!t.contains("secret"));
        assert_eq!(
            open_with(&k, "prepareStock", &t).as_deref(),
            Some("rooms:0b7e-secret")
        );
        assert_eq!(open_with(&k, "freezeStock", &t), None);
        assert_eq!(open_with(&[8u8; 32], "prepareStock", &t), None);
        // one changed character fails
        let mut b = t.into_bytes();
        let last = b.len() - 1;
        b[last] = if b[last] == b'A' { b'B' } else { b'A' };
        assert_eq!(
            open_with(&k, "prepareStock", &String::from_utf8(b).unwrap()),
            None
        );
        // a long cursor over several blocks
        let long = "x".repeat(200);
        assert_eq!(
            open_with(&k, "op", &seal_with(&k, "op", &long)).as_deref(),
            Some(long.as_str())
        );
    }
}
