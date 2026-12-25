//! Local names of an order, kept apart between the orders of one operation.
//!
//! Since kernel 0.13.0-alpha.2 the local names (`ref`) of `order()` belong to one frame of module
//! code (a run of an operation, a call, a hook): each frame starts with none, and the caller's
//! names come back when a call returns, so names no longer meet across modules, calls or hooks.
//! Within a frame they stay: a later `order()` of the same operation sees the names of the earlier
//! ones, and a name created twice is refused (`order.duplicate_ref`). The module's code names what
//! it creates freely (`m`, `m_a1`, `campaign`, `pdf:<id>` …) and never refers to a local name of
//! an earlier order, so every order it writes is scoped on the way to the kernel: each local name
//! gets a suffix of its own for that order (`scope`), and the answer is mapped back to the names
//! the code used (`unscope`). An operation that writes two orders creating the same name (a loop
//! over items) then never meets a name it used before.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value};

/// Fields of an operation that name objects, where a local name of the order may stand (as a
/// string, or a list of them): only these are scoped, every other field is left as it is.
const NAME_FIELDS: [&str; 8] = [
    "ref",
    "id",
    "from",
    "to",
    "target",
    "room",
    "sameWholeAs",
    "sameRoomsAs",
];

/// Fields of `sameRoomsAs` (when it is an object) that name objects.
const SAME_ROOMS_FIELDS: [&str; 2] = ["of", "fallback"];

/// A suffix no other order of the operation uses: a counter of this instance. Local names belong
/// to one frame of module code, which runs in one instance, so the counter keeps its orders apart.
pub fn fresh_tag() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{:x}", N.fetch_add(1, Ordering::Relaxed))
}

/// The scoped form of local name `name` in the order with suffix `tag`.
pub fn scoped(name: &str, tag: &str) -> String {
    if tag.is_empty() {
        return name.to_string();
    }
    format!("{name}~{tag}")
}

/// The order `ops` (a list of operations, or `{ops, …}`) with every local name it creates scoped
/// by `tag`, and the names it created.
pub fn scope(ops: &Value, tag: &str) -> (Value, Vec<String>) {
    let list = ops.get("ops").unwrap_or(ops);
    let names: Vec<String> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o.get("op").and_then(Value::as_str) == Some("create"))
        .filter_map(|o| o.get("ref").and_then(Value::as_str).map(String::from))
        .collect();
    if names.is_empty() || tag.is_empty() {
        return (ops.clone(), names);
    }
    let rename = |list: &Value| -> Value {
        Value::Array(
            list.as_array()
                .into_iter()
                .flatten()
                .map(|o| scope_op(o, &names, tag))
                .collect(),
        )
    };
    let out = match ops.get("ops") {
        Some(l) => {
            let mut o = ops.clone();
            o["ops"] = rename(l);
            o
        }
        None => rename(ops),
    };
    (out, names)
}

fn scope_op(op: &Value, names: &[String], tag: &str) -> Value {
    let Some(m) = op.as_object() else {
        return op.clone();
    };
    let mut out = Map::new();
    for (k, v) in m {
        let v = match (k.as_str(), v) {
            ("sameRoomsAs", Value::Object(o)) => Value::Object(
                o.iter()
                    .map(|(f, x)| {
                        let x = if SAME_ROOMS_FIELDS.contains(&f.as_str()) {
                            scope_name(x, names, tag)
                        } else {
                            x.clone()
                        };
                        (f.clone(), x)
                    })
                    .collect(),
            ),
            (k, v) if NAME_FIELDS.contains(&k) => scope_name(v, names, tag),
            _ => v.clone(),
        };
        out.insert(k.clone(), v);
    }
    Value::Object(out)
}

/// A name field: a string, or a list of strings, scoped where it is a local name of the order.
fn scope_name(v: &Value, names: &[String], tag: &str) -> Value {
    match v {
        Value::String(s) if names.iter().any(|n| n == s) => Value::String(scoped(s, tag)),
        Value::Array(a) => Value::Array(a.iter().map(|x| scope_name(x, names, tag)).collect()),
        other => other.clone(),
    }
}

/// The kernel's answer to an order scoped by `tag`, with the local names back as the code named
/// them (`names`, from `scope`).
pub fn unscope(answer: Value, names: &[String], tag: &str) -> Value {
    let Value::Object(mut m) = answer else {
        return answer;
    };
    if tag.is_empty() {
        return Value::Object(m);
    }
    for n in names {
        if let Some(id) = m.remove(&scoped(n, tag)) {
            m.insert(n.clone(), id);
        }
    }
    Value::Object(m)
}

/// Writes an order through `write` with its local names scoped by a fresh suffix.
pub fn write_scoped(
    ops: &Value,
    write: impl FnOnce(&Value) -> Result<Value, String>,
) -> Result<Value, String> {
    let tag = fresh_tag();
    let (scoped_ops, names) = scope(ops, &tag);
    match write(&scoped_ops) {
        Ok(answer) => Ok(unscope(answer, &names, &tag)),
        Err(e) => Err(unscope_error(&e, &names, &tag)),
    }
}

/// A refusal of the kernel to an order scoped by `tag`, with the local names in it (its params,
/// its message) back as the code named them, so that callers and logs see the names they gave.
/// Only the scoped forms of the order's own names (`<name>~<tag>`) are replaced, the longest
/// first, so that other text that happens to hold `~<tag>` stays as the kernel gave it.
pub fn unscope_error(error: &str, names: &[String], tag: &str) -> String {
    if tag.is_empty() || names.is_empty() {
        return error.to_string();
    }
    let mut sorted: Vec<&String> = names.iter().collect();
    sorted.sort_by_key(|n| std::cmp::Reverse(n.len()));
    sorted.dedup();
    let mut out = error.to_string();
    for n in sorted {
        out = out.replace(&scoped(n, tag), n);
    }
    out
}
