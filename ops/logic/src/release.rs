//! References and deleting (kernel 0.13.0-beta.1): a delete keeps the object's links, and a live
//! reference from outside what an order deletes refuses the whole order at its end
//! (`object.referenced`). Frozen and deleted objects hold no reference that counts.
//!
//! * `releaseReferences` (hook, phase `after` of `delete`): the module's own objects that point
//!   at what was deleted let go of it in the same order, as the carrier, as earlier kernels ended
//!   such links themselves. What only describes the deleted object goes with it (the sources of a
//!   mail, its re-check, an archive task of earlier versions, an archive PDF or delivery event not
//!   frozen yet); a live object that keeps its own meaning unlinks (a mail that replaces the
//!   deleted one, a mail of a deleted campaign, a mail framed in a deleted letterhead of earlier
//!   versions, a TNEF part of a deleted TNEF attachment). Everything else stays and protects its
//!   target: a mailbox is not deleted while live mails point to it, a letterhead series not while
//!   a draft or a mail not frozen yet is built in it, and references of other modules (a task
//!   that concerns a mail, say) are released by their module or by whoever deletes.
//! * `blocked`: which of a list of objects the open order could not delete now, asked of the
//!   kernel beforehand (`blockers`), so that a run over many objects leaves those out instead of
//!   failing at the end.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::Host;

/// What the module does with one of its own references to an object that is deleted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Release {
    /// the referencing object only describes the deleted one: it is deleted as well
    Delete,
    /// the referencing object stays and lets go of the deleted one
    Unlink,
}

/// The module's references it releases when their target is deleted: `(declaring type, field,
/// what happens)`. The type and field are as the kernel names them in `blockers`.
pub const RELEASED: [(&str, &str, Release); 9] = [
    ("mail:Source", "mail", Release::Delete),
    ("mail:Recheck", "mail", Release::Delete),
    ("mail:Recheck", "replacement", Release::Unlink),
    ("mail:ArchiveTask", "source", Release::Delete),
    ("mail:ArchivePdf", "source", Release::Delete),
    ("mail:DeliveryEvent", "mail", Release::Delete),
    ("mail:Mail", "replaces", Release::Unlink),
    ("mail:Mail", "campaignRef", Release::Unlink),
    ("mail:Mail", "letterhead", Release::Unlink),
];

/// Further references released by unlinking at the live end, kept apart because the field is
/// declared on attachments.
pub const RELEASED_PARTS: [(&str, &str, Release); 1] =
    [("mail:MailAttachment", "fromTnef", Release::Unlink)];

/// References `{type, field}` of another module to an object that their own module clears when
/// the object is really deleted (in the open order of the delete), so that they protect nothing:
/// the records `dms` keeps of its documents. `blockers` tries the delete without hooks and names
/// them all the same. `dms` clears them only for a document with content; one without content
/// the kernel refuses to delete at the end of the order, so nothing is lost.
pub const RELEASED_BY_OWNER: &[(&str, &str)] = &[
    ("dms:RenderRecord", "document"),
    ("dms:UnpackRecord", "document"),
    ("dms:Image", "of"),
    ("dms:Document", "containerOf"),
];

/// Whether `kind` (`{type, field}` of `blockers`) is cleared by its own module
/// ([`RELEASED_BY_OWNER`]).
fn released_by_owner(kind: &Value) -> bool {
    let (t, f) = (
        kind["type"].as_str().unwrap_or_default(),
        kind["field"].as_str().unwrap_or_default(),
    );
    RELEASED_BY_OWNER.contains(&(t, f))
}

/// Whether a kind `{type, field}` of `blockers` holds a delete back: neither one the module
/// releases itself nor one its own module clears ([`RELEASED_BY_OWNER`]).
pub fn holds(kind: &Value) -> bool {
    release_of(
        kind["type"].as_str().unwrap_or_default(),
        kind["field"].as_str().unwrap_or_default(),
    )
    .is_none()
        && !released_by_owner(kind)
}

/// How a reference `(type, field)` is released, if the module releases it.
pub fn release_of(type_: &str, field: &str) -> Option<Release> {
    RELEASED
        .iter()
        .chain(RELEASED_PARTS.iter())
        .find(|(t, f, _)| *t == type_ && *f == field)
        .map(|(_, _, r)| *r)
}

/// How many rounds of `releaseReferences` ask the kernel again (each answer names at most 100
/// references): beyond them what is left refuses the order, as any reference would.
pub const RELEASE_ROUNDS: usize = 20;

/// The blockers of an answer of `blockers`.
fn entries(answer: &Value) -> Vec<Value> {
    answer
        .get("blockers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Whether an answer of `blockers` names nothing in the way, and knows of nothing hidden.
fn clear(answer: &Value) -> bool {
    entries(answer).is_empty()
        && answer.get("more_hidden").and_then(Value::as_bool) != Some(true)
        && answer.get("total").and_then(Value::as_u64).unwrap_or(0) == 0
}

/// The operations that release the module's own references among `blockers`, each once.
pub fn release_ops(blockers: &[Value]) -> Vec<Value> {
    let mut ops = vec![];
    let mut deleted = BTreeSet::new();
    let mut unlinked = BTreeSet::new();
    for b in blockers {
        // a reference pending in another open transaction is that transaction's
        if b.get("transaction").is_some_and(|t| !t.is_null()) {
            continue;
        }
        let (Some(object), Some(type_), Some(field)) = (
            b.get("object").and_then(Value::as_str),
            b.get("type").and_then(Value::as_str),
            b.get("field").and_then(Value::as_str),
        ) else {
            continue;
        };
        match release_of(type_, field) {
            Some(Release::Delete) => {
                if deleted.insert(object.to_string()) {
                    ops.push(json!({ "op": "delete", "id": object }));
                }
            }
            Some(Release::Unlink) => {
                let Some(target) = b.get("target").and_then(Value::as_str) else {
                    continue;
                };
                if deleted.contains(object) {
                    continue;
                }
                if unlinked.insert((object.to_string(), field.to_string(), target.to_string())) {
                    ops.push(json!({ "op": "unlink", "id": object, "end": field,
                        "reference": format!("{type_}.{field}"), "target": target }));
                }
            }
            None => {}
        }
    }
    // an object deleted needs no unlink of its own
    ops.retain(|o| o["op"] == "delete" || !o["id"].as_str().is_some_and(|i| deleted.contains(i)));
    ops
}

/// `releaseReferences`: hook in phase `after` of `delete` (on mails, attachments, campaigns and
/// letterheads of earlier versions). Asks the kernel what still points at the deleted object
/// (`blockers`, as the carrier) and releases the module's own references among them
/// ([`RELEASED`]) in the same order, as the carrier, until none of them is left (at most
/// [`RELEASE_ROUNDS`] rounds). An object the carrier still reads alive was not deleted: nothing
/// is released; any other failure to read it, or of `blockers`, fails the hook with that error.
/// Detaching a type (`detach` runs the `delete` hooks of that type)
/// and every other event release nothing. Answers `{released}`, the operations written.
pub fn release_references(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let whole = params.get("on").and_then(Value::as_str) == Some("delete")
        && params.get("phase").and_then(Value::as_str) == Some("after")
        && params.pointer("/op/op").and_then(Value::as_str) == Some("delete");
    let Some(id) = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|i| whole && !i.is_empty())
    else {
        return Ok(json!({ "released": 0 }));
    };
    // only an object the order deleted: the carrier no longer finds it (`object.not_found`; from
    // kernel 0.13.0-beta.2 the kernel answers it marked deleted, which the component's host reads
    // as not found, see `gone`) or reads it deleted; one still alive was not deleted, and a read
    // that fails otherwise fails the hook (and the order) with that error
    match host.get_as_system(id) {
        Ok(v) if v.get("deleted").and_then(Value::as_bool) == Some(true) => {}
        Ok(_) => return Ok(json!({ "released": 0 })),
        Err(e) if crate::mailbox::error_id(&e).as_deref() == Some("object.not_found") => {}
        Err(e) => return Err(e),
    }
    let ids = [id.to_string()];
    let mut released = 0;
    for _ in 0..RELEASE_ROUNDS {
        // the kernel cannot tell: the hook fails with its error, so the order fails with the
        // cause rather than later with `object.referenced`
        let answer = host.blockers_as_system(&ids)?;
        let ops = release_ops(&entries(&answer));
        if ops.is_empty() {
            break;
        }
        released += ops.len();
        host.order_as_system(&Value::Array(ops))?;
    }
    Ok(json!({ "released": released }))
}

/// Which of `ids` the open order could not delete now: a live reference from outside points at
/// it (or the kernel refuses its trial delete for another reason), asked of the kernel as the
/// carrier (`blockers`) without changing the order. The ids are asked together first, and one by
/// one only when the answer does not tell which of them is in the way. Each blocked id comes with
/// what is in the way, as far as the carrier may name it: `{id, by: [{type, field}], hidden?}`
/// (`hidden: true`: the kernel holds back more it does not name to the carrier), without
/// the referencing objects (the caller may not read them). An id the kernel could not answer for
/// (its trial refused, `blockers.unavailable`, a lock held …) comes as `{id, by: [], reason,
/// error}` (`reason` the error id, `error` the whole error): that is no reference, and the caller
/// counts it as a failure ([`split`]).
pub fn blocked(host: &dyn Host, ids: &[String]) -> Result<Vec<Value>, String> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let one = |id: &String| -> Option<Value> {
        match host.blockers_as_system(std::slice::from_ref(id)) {
            Ok(a) if clear(&a) => None,
            Ok(a) => {
                let mut b = json!({ "id": id, "by": by(&entries(&a)) });
                // the kernel holds back more it does not name to the carrier
                if a.get("more_hidden").and_then(Value::as_bool) == Some(true) {
                    b["hidden"] = json!(true);
                }
                Some(b)
            }
            Err(e) => Some(json!({ "id": id, "by": [],
                "reason": crate::mailbox::error_id(&e).unwrap_or_else(|| "blockers.unavailable".into()),
                "error": e })),
        }
    };
    if ids.len() == 1 {
        return Ok(one(&ids[0]).into_iter().collect());
    }
    let answer = match host.blockers_as_system(ids) {
        Ok(a) => a,
        Err(_) => return Ok(ids.iter().filter_map(one).collect()),
    };
    if clear(&answer) {
        return Ok(vec![]);
    }
    let list = entries(&answer);
    let total = answer.get("total").and_then(Value::as_u64).unwrap_or(0) as usize;
    let all_named = answer.get("more_hidden").and_then(Value::as_bool) != Some(true)
        && total <= list.len()
        && list
            .iter()
            .all(|b| b.get("target").and_then(Value::as_str).is_some());
    if !all_named {
        return Ok(ids.iter().filter_map(one).collect());
    }
    Ok(ids
        .iter()
        .filter_map(|id| {
            let mine: Vec<Value> = list
                .iter()
                .filter(|b| b.get("target").and_then(Value::as_str) == Some(id))
                .cloned()
                .collect();
            (!mine.is_empty()).then(|| json!({ "id": id, "by": by(&mine) }))
        })
        .collect())
}

/// The ids of `blocked` a live reference points at, and the first one the kernel could not
/// answer for with its error. An id held only by kinds their own module releases on the delete
/// ([`RELEASED_BY_OWNER`]), with nothing hidden, is not held; anything hidden still counts as
/// held (the callers, `freezeStock` and the upgrade of the stock, then keep the object).
pub fn split(blocked: &[Value]) -> (Vec<String>, Option<(String, String)>) {
    let id = |b: &Value| {
        b.get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let referenced = blocked
        .iter()
        .filter(|b| b.get("reason").is_none())
        .filter(|b| {
            let by = b["by"].as_array().cloned().unwrap_or_default();
            b["hidden"] == true || by.is_empty() || by.iter().any(|k| !released_by_owner(k))
        })
        .map(id)
        .collect();
    let failed = blocked.iter().find(|b| b.get("reason").is_some()).map(|b| {
        let e = b.get("error").and_then(Value::as_str).map(String::from);
        (
            id(b),
            e.unwrap_or_else(|| b["reason"].as_str().unwrap_or_default().to_string()),
        )
    });
    (referenced, failed)
}

/// The kinds of references in `blockers`, `{type, field}` each once, without the objects.
fn by(blockers: &[Value]) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    blockers
        .iter()
        .filter_map(|b| {
            let t = b.get("type").and_then(Value::as_str)?.to_string();
            let f = b.get("field").and_then(Value::as_str)?.to_string();
            seen.insert((t.clone(), f.clone()))
                .then(|| json!({ "type": t, "field": f }))
        })
        .collect()
}
