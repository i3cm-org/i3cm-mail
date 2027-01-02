//! Sources of a mail: where the same message was found (`mail:Source`, pointing to the mail; the
//! mail lists them at `sources`). A second import of a mail already stored in the mailbox is
//! refused as `mail.duplicate`, naming the stored mail; the importer then records the further
//! source with `addSource`. A source is a record of its own beside the mail, so it is added to a
//! frozen mail as well; it is never changed or deleted but by the module.

use serde_json::{Value, json};

use crate::freeze::{refs, room_of_mail};
use crate::import::part;
use crate::{Host, LINK_SOURCE_MAIL, MAIL, SOURCE, clean, error};

/// Where a mail can come from.
pub const ORIGINS: [&str; 5] = ["imap", "import", "send", "deposit", "client"];
/// The ways of an import recorded in `mail:Imported` (`importedVia`) that an `origin` can match.
const IMPORT_WAYS: [&str; 3] = ["import", "imap", "client"];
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

/// `addSource {mail, origin, account, path?}`: records where the mail was found as well (`origin`
/// one of `imap`, `import`, `send`, `deposit`, `client` (a mail client such as an add-on); `account` the mailbox account or import profile;
/// `path` the folder or file). The caller must be allowed to store mails in the mail's mailbox
/// (`importer` or `fetcher`; for a mail without mailbox, to create mails beside it),
/// `mail.not_importer` otherwise (`room.protected` to a reader of the mailbox when a room its mails
/// go to is protected against writing, as at `import`). A source with the same origin, account and path is there
/// already: nothing is written (`created: false`). So is the provenance the mail carries from its
/// own import (`mail:Imported`: `importedVia` equal to `origin`, one of `import`, `imap`,
/// `client`, `importedAccount` equal to `account` without regard to case, and `importedPath`
/// equal to `path`, both sides cleaned alike, or `path` cleaned as `import` cleans a filename):
/// nothing is written, `source` is `null`. The
/// importer must give the same account and the folder it gave at the import (without a folder,
/// the filename) for the repeat to be recognised. Written as the carrier, in the room of the mail, also at a
/// frozen mail (the mail itself does not change). Returns `{mail, source, created}`.
pub fn add_source(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mail = field(params, "mail")
        .or_else(|| field(params, "id"))
        .ok_or_else(|| bad("mail", "mail is required", "give the id of the stored mail"))?;
    let origin = field(params, "origin")
        .filter(|o| ORIGINS.contains(&o.as_str()))
        .ok_or_else(|| {
            bad(
                "origin",
                "origin must be imap, import, send, deposit or client",
                "give where the mail was found",
            )
        })?;
    let account = field(params, "account").ok_or_else(|| {
        bad(
            "account",
            "account is required",
            "give the mailbox account or the import profile",
        )
    })?;
    let path = field(params, "path");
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
    // the mail's own provenance (`mail:Imported`, written at its import) counts as a source: an
    // importer whose answer was lost gets `mail.duplicate` for its own mail when it tries again,
    // and records nothing new. Only the ways an importer names match (`stock` and `recheck` name
    // no import and never equal an `origin`). The stored values are cleaned as the given ones;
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
        if IMPORT_WAYS.contains(&origin.as_str())
            && stored("importedVia").as_deref() == Some(origin.as_str())
            && stored("importedAccount").is_some_and(|a| a.to_lowercase() == account.to_lowercase())
            && (stored_path == path || (stored_path.is_some() && stored_path == as_file))
        {
            return Ok(json!({ "mail": mail, "source": null, "created": false }));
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
        if same("origin", Some(origin.as_str()))
            && same("account", Some(account.as_str()))
            && same("path", path.as_deref())
        {
            return Ok(json!({ "mail": mail, "source": s, "created": false }));
        }
    }
    let room = room_of_mail(host, &sv).ok_or_else(not_a_mail)?;
    let mut attrs =
        json!({ "origin": origin, "account": account, "at": crate::archive::stamp(host.now()) });
    if let Some(p) = &path {
        attrs["path"] = json!(p);
    }
    let created = host.order_as_system(&json!([
        { "op": "create", "ref": "s", "room": room, "types": { SOURCE: attrs } },
        { "op": "link", "reference": LINK_SOURCE_MAIL, "from": "s", "to": mail },
    ]))?;
    let id = created.get("s").and_then(Value::as_str).ok_or_else(|| {
        error(
            "mail.order_result",
            "the kernel did not report the source",
            json!({ "hint": "report this to the operator of the instance" }),
        )
    })?;
    Ok(json!({ "mail": mail, "source": id, "created": true }))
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
