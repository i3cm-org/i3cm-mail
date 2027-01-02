//! Sources of a mail: where the same message was found (`mail:Source`, pointing to the mail; the
//! mail lists them at `sources`). A second import of a mail already stored in the mailbox is
//! refused as `mail.duplicate`, naming the stored mail; the importer then records the further
//! source with `addSource`. A source is a record of its own beside the mail, so it is added to a
//! frozen mail as well; it is never changed or deleted but by the module.

use serde_json::{Map, Value, json};

use crate::freeze::{refs, room_of_mail};
use crate::import::part;
use crate::{Host, LINK_SOURCE_MAIL, MAIL, SOURCE, clean, error};

/// The words of earlier versions for where a mail came from; they keep their meaning (`imap` a
/// fetching drone, `import` an import of files, `send` sent here, `deposit` deposited into a
/// drafts folder, `client` a mail client). Any other `origin` is free text: the importer's name
/// and version (recommended: `<program> <version> / <tool> <version>`, one part alone when the
/// tool is the program). No right, filter or branch of the module depends on it.
pub const ORIGINS: [&str; 5] = ["imap", "import", "send", "deposit", "client"];
/// Longest `origin`, in characters.
pub const MAX_ORIGIN: usize = 200;

/// A given `origin` (`import`, `addSource`): `Ok(None)` when missing or null; 1 to `MAX_ORIGIN`
/// printable characters (trimmed), else `mail.bad_origin` (400).
pub fn origin_param(params: &Value) -> Result<Option<String>, String> {
    let refuse = |given: &Value| {
        error(
            "mail.bad_origin",
            "origin must be 1 to 200 printable characters",
            json!({ "param": "origin", "given": given, "hint": "give the importer's name and version, for example \"Thunderbird 153.9.0 / i3cm-thunderbird 0.1.96\", or one of imap, import, client" }),
        )
    };
    match params.get("origin") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(o)) => {
            let o = o.trim();
            let n = o.chars().count();
            if n == 0 || n > MAX_ORIGIN || o.chars().any(char::is_control) {
                return Err(refuse(&json!(o)));
            }
            Ok(Some(o.to_string()))
        }
        Some(v) => Err(refuse(v)),
    }
}
/// Longest `account` and `path` kept, in bytes.
const MAX_FIELD: usize = 1000;

fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "mail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

/// A value as `addSource` keeps it: one line, at most `MAX_FIELD` bytes; none when empty.
fn cleaned(s: &str) -> Option<String> {
    let s = clean::line(s);
    (!s.is_empty()).then(|| clean::cut_bytes(&s, MAX_FIELD).to_string())
}

fn field(params: &Value, key: &str) -> Option<String> {
    params.get(key).and_then(Value::as_str).and_then(cleaned)
}

/// `addSource {mail, origin, account?, path?, folder?, folderUse?, direction?}`: records where the
/// mail was found as well (`origin` how: free text, the importer's name and version, or one of the
/// words of earlier versions `imap`, `import`, `send`, `deposit`, `client`, see `ORIGINS`;
/// `account` the mailbox account or import profile, the account of the mail's mailbox when
/// missing; `path` the folder or file). The caller must be allowed to store mails in the mail's
/// mailbox (`importer` or `fetcher`; for a mail without mailbox, to create mails beside it),
/// `mail.not_importer` otherwise (`room.protected` to a reader of the mailbox when a room its mails
/// go to is protected against writing, as at `import`). A source is a place: one with the same
/// account (without regard to case) and path is there already, whatever its `origin`: nothing new
/// is recorded (`created: false`). So is the provenance the mail carries from its own import
/// (`mail:Imported`: `importedAccount` equal to `account` without regard to case, and
/// `importedPath` equal to `path`, both sides cleaned alike, or `path` cleaned as `import` cleans a
/// filename; `importedVia` does not count): `source` is `null`. The importer must give the same
/// account and the folder it gave at the import (without a folder, the filename) for the repeat to
/// be recognised. At a mail not frozen, a missing `folder` and `folderUse` are filled in and the
/// direction is given or guessed (`fill_in`); a `direction` that contradicts the one the mail
/// keeps is recorded at a new source (`directionConflict`), never refused. Written as the carrier,
/// in the room of the mail, also at a frozen mail (the mail itself then does not change). Returns
/// `{mail, source, created, direction, directionConflict}`.
pub fn add_source(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mail = field(params, "mail")
        .or_else(|| field(params, "id"))
        .ok_or_else(|| bad("mail", "mail is required", "give the id of the stored mail"))?;
    let origin = origin_param(params)?.ok_or_else(|| {
        error(
            "mail.bad_origin",
            "origin is required",
            json!({ "param": "origin", "hint": "give the importer's name and version, or one of imap, import, client" }),
        )
    })?;
    let given_account = field(params, "account");
    let path = field(params, "path");
    let given = crate::direction::direction_param(params)?;
    let folder_use = crate::direction::folder_use_param(params)?;
    let folder = params
        .get("folder")
        .and_then(Value::as_str)
        .map(clean::line)
        .filter(|f| !f.is_empty());
    let not_a_mail = || {
        error(
            "mail.not_a_mail",
            "the object is not a mail",
            json!({ "id": mail, "hint": "give the id mail.duplicate named" }),
        )
    };
    // the right first: whoever may not store mails there learns nothing about the id (whether it
    // exists, or is a mail); under a protection of the mailbox's room a reader of the mailbox
    // learns that it names an object of that mailbox (`protection` below)
    let read = host.get_as_system(&mail).ok();
    let mailbox = match &read {
        Some(v) => crate::freeze::one_ref(v, "mailbox"),
        None => Ok(None),
    };
    let allowed = match mailbox {
        // a mail that points to two mailboxes (in the middle of an order): refused, after the
        // right at each of them (whoever may store mails in neither learns nothing more)
        Err(_) => {
            let all = read
                .as_ref()
                .map(|v| refs(v, "mailbox"))
                .unwrap_or_default();
            for mb in &all {
                if !crate::work::may_create_at_mailbox(host, mb, "create@mail:Mail")? {
                    return Err(error(
                        "mail.not_importer",
                        "you may not store mails in this mailbox",
                        json!({ "id": mail, "hint": "ask for the profile importer (or fetcher) in the room of the mailbox" }),
                    ));
                }
            }
            return Err(crate::freeze::ambiguous(&mail, "mailbox"));
        }
        // asked at the room of the mailbox, or of a mail without one at the room its source would
        // be created in: asked beside the object it would mean every room the object lies in, its
        // work rooms too
        Ok(Some(mb)) => crate::work::may_create_at_mailbox(host, &mb, "create@mail:Mail")?,
        Ok(None) => match read
            .as_ref()
            .and_then(|v| crate::freeze::room_of_mail(host, v))
        {
            Some(room) => host.may(&room, "create@mail:Mail")?,
            None => false,
        },
    };
    if !allowed {
        // a reader of the mailbox refused by a protection of the room the mailbox's mails go to
        // gets the kernel's `room.protected`, not `mail.not_importer`, as at `import` (for a mail
        // without mailbox: a reader of the mail, the room its source would be created in)
        if let Some(e) = protection(host, &mail, read.as_ref()) {
            return Err(e);
        }
        return Err(error(
            "mail.not_importer",
            "you may not store mails in this mailbox",
            json!({ "id": mail, "hint": "ask for the profile importer (or fetcher) in the room of the mailbox" }),
        ));
    }
    let sv = read.ok_or_else(not_a_mail)?;
    if part(&sv, MAIL).is_none() {
        return Err(not_a_mail());
    }
    // without `account`: the account of the mail's mailbox, as `import` records it
    let account = given_account
        .or_else(|| {
            let mb = refs(&sv, "mailbox").into_iter().next()?;
            let v = host.get_as_system(&mb).ok()?;
            part(&v, crate::MAILBOX)?
                .get("account")
                .and_then(Value::as_str)
                .and_then(cleaned)
        })
        .ok_or_else(|| {
            bad(
                "account",
                "account is required for a mail without a mailbox",
                "give the mailbox account or the import profile",
            )
        })?;
    let fill = fill_in(host, &sv, folder.as_deref(), folder_use, given);
    let mail_ops: Vec<Value> = if fill.update.is_empty() {
        vec![]
    } else {
        vec![json!({ "op": "update", "id": mail, "types": { MAIL: fill.update } })]
    };
    let conflict = fill.conflict;
    // what the answer says of the direction, and writes the mail's update when no source is made
    let answer = |source: Value, created: bool| -> Result<Value, String> {
        if !created && !mail_ops.is_empty() {
            host.order_as_system(&Value::Array(mail_ops.clone()))?;
        }
        Ok(json!({ "mail": mail, "source": source, "created": created,
            "direction": fill.direction, "directionConflict": conflict }))
    };
    // the mail's own provenance (`mail:Imported`, written at its import) counts as a source: an
    // importer whose answer was lost gets `mail.duplicate` for its own mail when it tries again,
    // and records nothing new, also when it now comes another way (a client after the fetching
    // drone). The stored values are cleaned as the given ones;
    // the account is compared without case (the mailbox's account as the import recorded it), the
    // path as it is. An absent path is not guessed: the import recorded the folder, or without
    // one the filename, and the importer must give the same.
    if let Some(i) = part(&sv, crate::inbox::IMPORTED) {
        let stored = |k: &str| i.get(k).and_then(Value::as_str).and_then(cleaned);
        // without a folder the import recorded the filename as `import` cleans it (NFC, no
        // leading dots or spaces, no path, at most 200 bytes): the path given is compared in that
        // form as well, so the importer's own provenance is found again
        // only for a mail without `folder` (a limit: `folder` can be edited later, so a mail filed
        // after its import loses this form and one whose folder was cleared regains it): with one
        // the import recorded the folder, which is
        // compared as a line (`INBOX/Archive` is not the folder `Archive`). The filename form is
        // made from the raw parameter, as `import` makes it (control characters removed)
        let stored_path = stored("importedPath");
        let has_folder = part(&sv, MAIL)
            .and_then(|m| m.get("folder"))
            .and_then(Value::as_str)
            .is_some_and(|f| !f.trim().is_empty());
        let as_file = if has_folder {
            None
        } else {
            params
                .get("path")
                .and_then(Value::as_str)
                .and_then(clean::filename)
                // then cleaned as a line, as the stored side is
                .and_then(|f| cleaned(&f))
        };
        // a place: account and path count, not how the mail came (`origin`, `importedVia`)
        if !conflict
            && stored("importedAccount").is_some_and(|a| a.to_lowercase() == account.to_lowercase())
            && (stored_path == path || (stored_path.is_some() && stored_path == as_file))
        {
            return answer(Value::Null, false);
        }
    }
    for s in refs(&sv, "sources") {
        let Ok(v) = host.get_as_system(&s) else {
            continue;
        };
        let Some(a) = part(&v, SOURCE) else {
            continue;
        };
        let same = |k: &str, want: Option<&str>| a.get(k).and_then(Value::as_str) == want;
        // a source that records a conflict of the direction is there already only for the same
        // conflicting direction
        let recorded = !conflict
            || (a.get("directionConflict").and_then(Value::as_bool) == Some(true)
                && same("direction", given));
        // a place: account (without case) and path count, not how the mail came (`origin`)
        let same_account = a
            .get("account")
            .and_then(Value::as_str)
            .is_some_and(|x| x.to_lowercase() == account.to_lowercase());
        if same_account && same("path", path.as_deref()) && recorded {
            return answer(json!(s), false);
        }
    }
    let room = room_of_mail(host, &sv).ok_or_else(not_a_mail)?;
    let mut attrs =
        json!({ "origin": origin, "account": account, "at": crate::archive::stamp(host.now()) });
    if let Some(p) = &path {
        attrs["path"] = json!(p);
    }
    // what the importer said of the direction at this place, and whether it contradicts what the
    // mail keeps (the finding; the mail keeps its value)
    if let Some(d) = given {
        attrs["direction"] = json!(d);
    }
    if conflict {
        attrs["directionConflict"] = json!(true);
    }
    let mut ops = vec![
        json!({ "op": "create", "ref": "s", "room": room, "types": { SOURCE: attrs } }),
        json!({ "op": "link", "reference": LINK_SOURCE_MAIL, "from": "s", "to": mail }),
    ];
    ops.extend(mail_ops.iter().cloned());
    let created = host.order_as_system(&Value::Array(ops))?;
    let id = created.get("s").and_then(Value::as_str).ok_or_else(|| {
        error(
            "mail.order_result",
            "the kernel did not report the source",
            json!({ "hint": "report this to the operator of the instance" }),
        )
    })?;
    answer(json!(id), true)
}

/// What `addSource` fills in at a mail.
struct Fill {
    /// the attributes of `mail:Mail` to write (empty: nothing)
    update: Map<String, Value>,
    /// the mail's direction after the call
    direction: Value,
    /// the given direction contradicts the one the importer gave before or the module knows
    conflict: bool,
}

/// What `addSource` fills in at the stored mail `sv` (read as the carrier): at a mail not frozen,
/// a missing `folder` and `folderUse` (present values are never overwritten); a given direction
/// replaces a missing or guessed one (`importer`); without one, a missing direction is guessed,
/// and a guessed one is guessed again when `folder` or `folderUse` were just filled in. A given
/// direction that contradicts one the importer gave before, or the module's, changes nothing and
/// is a conflict (recorded at the source). At a frozen mail nothing is filled in; a conflict is
/// still told.
fn fill_in(
    host: &dyn Host,
    sv: &Value,
    folder: Option<&str>,
    folder_use: Option<&str>,
    given: Option<&str>,
) -> Fill {
    use crate::direction::{BY_HEURISTIC, BY_IMPORTER, attrs, guess_stored, mine_at};
    let a = part(sv, MAIL).cloned().unwrap_or_default();
    let s = |k: &str| {
        a.get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .map(String::from)
    };
    let (direction, by) = (s("direction"), s("directionBy"));
    let known = direction.is_some() && by.as_deref().is_some_and(|b| b != BY_HEURISTIC);
    let conflict = known && given.is_some_and(|g| direction.as_deref() != Some(g));
    let mut update = Map::new();
    if crate::freeze::is_frozen(sv) {
        return Fill {
            update,
            direction: json!(direction),
            conflict,
        };
    }
    if let Some(f) = folder
        && s("folder").is_none()
    {
        update.insert("folder".into(), json!(f));
    }
    if let Some(u) = folder_use
        && s("folderUse").is_none()
    {
        update.insert("folderUse".into(), json!(u));
    }
    let filled = !update.is_empty();
    let mut after = direction.clone();
    match given {
        Some(g) if !known => {
            if direction.as_deref() != Some(g) || by.as_deref() != Some(BY_IMPORTER) {
                update.extend(attrs(g, BY_IMPORTER));
            }
            after = Some(g.to_string());
        }
        Some(_) => {}
        None if direction.is_none() || (by.as_deref() == Some(BY_HEURISTIC) && filled) => {
            let mut now = a.clone();
            now.extend(update.clone());
            let mailbox = crate::freeze::refs(sv, "mailbox").into_iter().next();
            let d = guess_stored(&now, &mine_at(host, mailbox.as_deref()));
            if direction.as_deref() != Some(d) || by.as_deref() != Some(BY_HEURISTIC) {
                update.extend(attrs(d, BY_HEURISTIC));
            }
            after = Some(d.to_string());
        }
        None => {}
    }
    Fill {
        update,
        direction: json!(after),
        conflict,
    }
}

/// The kernel's `room.protected` for `addSource` refused at mail `mail` (`read`, as the carrier
/// read it): for a caller who reads the mail's mailbox, a protected room the mailbox's mails go
/// to; for a mail without mailbox, to a caller who reads the mail, its protected room. `None`
/// otherwise: the caller gets `mail.not_importer`, which tells it nothing. `params.id` is the mail
/// as given. So while the mailbox's room is protected a reader of the mailbox learns that the id
/// names an object of that mailbox (also a mail it cannot read itself); a drone that reads the
/// mailbox but not its mails must learn of the protection, and it names no other id.
fn protection(host: &dyn Host, mail: &str, read: Option<&Value>) -> Option<String> {
    let read = read?;
    match crate::freeze::one_ref(read, "mailbox") {
        Ok(Some(mb)) => {
            let mine = host.get(&mb).ok()?;
            part(&mine, crate::MAILBOX)?;
            let view = host.get_as_system(&mb).unwrap_or(mine);
            crate::protect::mailbox_refusal(host, &mb, &view, "create@mail:Mail", mail)
        }
        Ok(None) => {
            host.get(mail).ok()?;
            let room = room_of_mail(host, read)?;
            crate::protect::refusal_at(host, &[room], mail, "create@mail:Mail")
        }
        Err(_) => None,
    }
}
