//! Writes of one item in an explicit transaction of its own (kernel 0.13.0-alpha.2, WIT
//! `i3cm:module@0.13.0`).
//!
//! A refused `order` of module code aborts the whole request, also when the code catches the error
//! and goes on. A run over many items (the schedules `freezeReady` and `convertStock`,
//! `freezeStock`, the upgrade of the stock) therefore wrote each item in an order of its own and
//! asked the kernel's rights first, passing over an item it would refuse; a lock another holds
//! could not be asked for and still aborted the run. In a transaction of its own an item's
//! operations run beside the open order: a refusal (rights, a hook, a lock, a changed version)
//! comes back as an error the module catches, aborts only that transaction, and the run goes on
//! with the next item. What an ended transaction wrote stays committed when the run fails later.
//!
//! Rules the callers keep: an object the open order wrote never goes into a transaction (the
//! kernel refuses it with `tx.written_in_order`), so a run writes either every item in a
//! transaction of its own or in the open order; and every transaction is ended or rolled back
//! before the next one is opened, so a run holds at most one open transaction of the carrier.

use serde_json::{Value, json};

use crate::work::Budget;
use crate::{Host, error};

/// The deadline of an item's transaction, in seconds: far beyond the 10 s of module code, so that
/// an end never runs out of time, and short, so that a transaction a failed run left open (a trap,
/// the deadline of module code) is rolled back soon and counts against the carrier's open
/// transactions only briefly.
pub const TTL_SECS: u64 = 60;

/// How often an end answered with `order.retry` (a lock the end ran into after waiting for it; the
/// transaction stays open) is tried again before the item is rolled back and left for a later run:
/// once, and only while the run's time budget lasts. The end is the kernel's own work, which the
/// deadline of module code does not cut off: it waits for a lock before it answers `order.retry`,
/// so every further end can cost that wait of the 10 s of module code. (The writes of an order in
/// the transaction wait for a lock only until that deadline since kernel 0.13.0-beta.6, then
/// `module.timeout`; see `TIMED_OUT`.)
const END_RETRIES: usize = 1;

/// The longest lock wait of an end, in milliseconds: an end is tried again only while more than
/// this is left of the deadline of module code (`Budget::deadline_left_ms`), so that the wait of
/// the retry cannot run into the deadline.
pub const LOCK_WAIT_MS: i64 = 5_000;

/// Errors that say the kernel has no room for another transaction now (too many open ones of the
/// carrier, no slot for side requests): a run stops there and goes on later, instead of passing
/// over every item that follows.
const BUSY: [&str; 2] = ["tx.too_many", "server.busy"];

/// The refusal of a request in a transaction of module code that ran into the deadline of the
/// code (kernel 0.13.0-beta.6: a write waiting for a row lock is cancelled then, instead of after
/// a lock wait of 5 s as before). The code has no time left for a further item: a run stops there
/// as for `BUSY` and answers with its `next`, while it still can, instead of passing over the
/// item and running into the deadline with the next one.
const TIMED_OUT: &str = "module.timeout";

/// Refusals the kernel answers when what an operation would act on changed while the hooks ran
/// (kernel 0.13.0-beta.5): a part linked to a whole being deleted, or the links a `link` with
/// `replace: true` ends. They are safe to send again unchanged: `alone` tries the item once more
/// in a new transaction, while the run's time budget lasts.
const CHANGED_MEANWHILE: [&str; 2] = ["delete.parts_changed", "link.replace_changed"];

/// Whether `e` is one of `CHANGED_MEANWHILE`.
pub fn changed_meanwhile(e: &str) -> bool {
    crate::mailbox::error_id(e).is_some_and(|id| CHANGED_MEANWHILE.contains(&id.as_str()))
}

/// The refusal of every further read and write of a call whose order the database aborted (a
/// lock wait, a serialization failure; kernel 0.13.0-beta.6): the order fails at its end whatever
/// the code answers. The writes of `alone` go into transactions of their own beside the order, so
/// the run should never meet it there; if it does, nothing the call does after it lasts, and
/// passing over item after item would count them all as refused: the run stops as for `BUSY`.
const ABORTED: &str = "order.aborted";

/// Whether an error of `alone` means the kernel is busy, the code's time is up or the call's order
/// was aborted, and the run should stop (see `BUSY`, `TIMED_OUT`, `ABORTED`).
pub fn busy(e: &str) -> bool {
    crate::mailbox::error_id(e)
        .is_some_and(|id| BUSY.contains(&id.as_str()) || id == TIMED_OUT || id == ABORTED)
}

/// The refusal of a host that offers no transactions.
pub(crate) fn not_offered() -> String {
    error(
        "mail.no_transactions",
        "this kernel does not offer transactions to module code",
        json!({ "hint": "run the module on kernel 0.13.0-alpha.2 or later" }),
    )
}

/// Writes `ops` (operations, or `{ops, expectVersions}`) as the carrier `system` in a transaction
/// of its own and ends it: the answer of the order (`{local name: id}`), or the error that refused
/// it. A refusal aborts only this transaction; whatever failed, the transaction is rolled back
/// (an aborted one needs nothing, the error of that rollback is ignored). An end answered with
/// `order.retry` is tried again at most `END_RETRIES` times, and only while `budget` (the run's
/// time budget) is not spent; otherwise the transaction is rolled back and `order.retry` comes
/// back, which the caller counts as a refused item and passes over while the run goes on. A
/// refusal the kernel marks as safe to repeat (`CHANGED_MEANWHILE`) is tried once more in a new
/// transaction while `budget` lasts. A write of the order that waits for a row another order holds
/// (not a lock of the kernel's lock list, which `lock.held` refuses at once) waits until the
/// deadline of the module code (kernel 0.13.0-beta.6; before, 5 s) and comes back as
/// `module.timeout`, which `busy` takes as the end of the run. A host without transactions
/// (`Host::transactions`) writes in the open order instead, where a refusal aborts the request.
pub fn alone(host: &dyn Host, ops: &Value, budget: &Budget) -> Result<Value, String> {
    if !host.transactions() {
        return host.order_as_system(ops);
    }
    match alone_once(host, ops, budget) {
        Err(e) if changed_meanwhile(&e) && !budget.spent(host) => alone_once(host, ops, budget),
        r => r,
    }
}

/// One attempt of `alone`: a transaction of its own, ended or rolled back.
fn alone_once(host: &dyn Host, ops: &Value, budget: &Budget) -> Result<Value, String> {
    let tx = host.begin_transaction_as_system(&json!({ "ttl": TTL_SECS }))?;
    let Some(id) = tx.get("id").and_then(Value::as_str).map(String::from) else {
        return Err(error(
            "mail.order_result",
            "the kernel did not name the transaction it opened",
            json!({ "hint": "report this to the operator of the instance" }),
        ));
    };
    let (list, expect) = match ops.get("ops") {
        Some(l) => (l.clone(), ops.get("expectVersions").cloned()),
        None => (ops.clone(), None),
    };
    let mut order = json!({ "ops": list });
    if let Some(e) = expect {
        order["expectVersions"] = e;
    }
    let r = host
        .order_in_transaction_as_system(&id, &order)
        .and_then(|answer| end(host, &id, budget).map(|_| answer));
    if r.is_err() {
        let _ = host.rollback_transaction_as_system(&id);
    }
    r
}

/// Ends transaction `id`, trying again while the end answers `order.retry`, at most `END_RETRIES`
/// times and only while `budget` lasts and more than `LOCK_WAIT_MS` are left of the deadline of
/// module code (a retry can wait that long for the lock again).
fn end(host: &dyn Host, id: &str, budget: &Budget) -> Result<Value, String> {
    let mut retries = 0;
    loop {
        match host.end_transaction_as_system(id, &json!({})) {
            Err(e)
                if retries < END_RETRIES
                    && crate::mailbox::error_id(&e).as_deref() == Some("order.retry")
                    && !budget.spent(host)
                    && budget.deadline_left_ms(host) > LOCK_WAIT_MS =>
            {
                retries += 1;
            }
            r => return r,
        }
    }
}
