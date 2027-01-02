//! The direction of a mail: received (`in`) or sent or written here (`out`), and where the value
//! came from (`directionBy`): the importer, which gives it only when it knows it for certain
//! (`importer`), the module, for every mail it writes (`module`), or the heuristic below
//! (`heuristic`). The heuristic is a pure function of what the mail and its mailbox say; it reads
//! nothing itself.
//!
//! `folderUse` is the special-use marker of the folder a mail was found in, as the server
//! (RFC 6154) or the mail program names it: a fact about the folder, not a direction.

use serde_json::{Map, Value, json};

/// `direction`: received.
pub const IN: &str = "in";
/// `direction`: sent or written here.
pub const OUT: &str = "out";
/// `directionBy`: given by the importer.
pub const BY_IMPORTER: &str = "importer";
/// `directionBy`: the module wrote the mail.
pub const BY_MODULE: &str = "module";
/// `directionBy`: guessed by [`guess`].
pub const BY_HEURISTIC: &str = "heuristic";

/// The values of `folderUse` (the special-use markers of RFC 6154, and `inbox`, `templates` and
/// `outbox`, which mail programs name).
pub const FOLDER_USES: [&str; 9] = [
    "inbox",
    "sent",
    "drafts",
    "trash",
    "junk",
    "archives",
    "all",
    "templates",
    "outbox",
];

/// Folder names that hold mails sent or written by the owner of a mailbox, lower case, compared
/// with the last level of the folder's name (after any hierarchy prefix such as `INBOX.`, `INBOX/`
/// or `[Gmail]/`), case-insensitively: the common names of the folders of sent mails and drafts of
/// English and German mail programs and servers. Used only when the importer gives no `folderUse`
/// and the folder is none the mailbox knows.
pub const OUT_FOLDERS: [&str; 9] = [
    "sent",
    "sent items",
    "sent messages",
    "sent mail",
    "gesendet",
    "gesendete elemente",
    "gesendete objekte",
    "drafts",
    "entwürfe",
];

/// What the heuristic knows of a mailbox: its own addresses (lower case, address part only) and
/// the names of its folders of sent mails and drafts it knows (as stored, compared without case).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mine {
    pub addresses: Vec<String>,
    pub out_folders: Vec<String>,
}

/// What the heuristic knows of a mail.
#[derive(Debug, Clone, Copy, Default)]
pub struct Seen<'a> {
    pub folder: Option<&'a str>,
    pub folder_use: Option<&'a str>,
    pub from: Option<&'a str>,
    pub to: &'a [String],
    pub cc: &'a [String],
    pub delivered_to: &'a [String],
}

/// The address part of an address as written (`Name <a@b>` gives `a@b`), trimmed and lower
/// case; `None` when it is no address (no `@` inside).
pub fn address_part(s: &str) -> Option<String> {
    let s = s.trim();
    let inner = match (s.rfind('<'), s.rfind('>')) {
        (Some(a), Some(b)) if a < b => &s[a + 1..b],
        _ => s,
    };
    let inner = inner.trim().trim_matches(['"', '\'']).trim();
    (inner.contains('@') && !inner.starts_with('@') && !inner.ends_with('@'))
        .then(|| inner.to_lowercase())
}

/// The last level of a folder name: what follows the last hierarchy delimiter (`/`, `.` or `\`),
/// trimmed and lower case.
fn last_level(folder: &str) -> String {
    let f = folder.trim();
    let last = f.rsplit(['/', '.', '\\']).next().unwrap_or(f);
    last.trim().to_lowercase()
}

/// Whether `folder` is a folder of sent mails or drafts: one the mailbox knows (the whole name, or
/// its last level, without case), else one of [`OUT_FOLDERS`].
pub fn is_out_folder(folder: &str, mine: &Mine) -> bool {
    let whole = folder.trim().to_lowercase();
    let last = last_level(folder);
    if last.is_empty() {
        return false;
    }
    let own = mine.out_folders.iter().any(|f| {
        let f = f.trim().to_lowercase();
        !f.is_empty() && (f == whole || last_level(&f) == last)
    });
    own || OUT_FOLDERS.contains(&last.as_str())
}

/// The heuristic direction of a mail, in this order:
/// 1. `folderUse` given: `sent`, `drafts`, `outbox`, `templates` give `out`; `inbox`, `junk` give
///    `in`; `trash`, `archives`, `all` say nothing of the direction: on with step 3, the folder's
///    name is not looked at.
/// 2. `folder` given (and no `folderUse`): a folder of sent mails or drafts ([`is_out_folder`])
///    gives `out`, any other folder `in`.
/// 3. `From` is an address of the mailbox and none of the mailbox's addresses is among `To`, `Cc`
///    or `Delivered-To`: `out`.
/// 4. Otherwise `in`.
pub fn guess(seen: &Seen<'_>, mine: &Mine) -> &'static str {
    match seen.folder_use.map(str::trim).filter(|s| !s.is_empty()) {
        Some("sent" | "drafts" | "outbox" | "templates") => return OUT,
        Some("inbox" | "junk") => return IN,
        Some(_) => return by_sender(seen, mine),
        None => {}
    }
    if let Some(f) = seen.folder.map(str::trim).filter(|s| !s.is_empty()) {
        return if is_out_folder(f, mine) { OUT } else { IN };
    }
    by_sender(seen, mine)
}

/// Steps 3 and 4 of [`guess`].
fn by_sender(seen: &Seen<'_>, mine: &Mine) -> &'static str {
    let own = |a: &str| address_part(a).is_some_and(|a| mine.addresses.contains(&a));
    let from_me = seen.from.is_some_and(own);
    let to_me = seen
        .to
        .iter()
        .chain(seen.cc)
        .chain(seen.delivered_to)
        .any(|a| own(a));
    if from_me && !to_me { OUT } else { IN }
}

fn attr<'a>(a: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    a.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// What the heuristic knows of a mailbox, from the attributes of its `mail:Mailbox` part: its
/// addresses are `account`, `sendFrom` and `smtpAccount` where they are addresses; the folders it
/// knows are `draftsFolderName` (the one the depositing drone found) and `draftsFolder`. (A
/// mailbox records no folder of sent mails; the common names serve for it.)
pub fn mine_of(mailbox: Option<&Map<String, Value>>) -> Mine {
    let Some(a) = mailbox else {
        return Mine::default();
    };
    let mut addresses: Vec<String> = Vec::new();
    for k in ["account", "sendFrom", "smtpAccount"] {
        if let Some(x) = attr(a, k).and_then(address_part)
            && !addresses.contains(&x)
        {
            addresses.push(x);
        }
    }
    let out_folders = ["draftsFolderName", "draftsFolder"]
        .iter()
        .filter_map(|k| attr(a, k).map(String::from))
        .collect();
    Mine {
        addresses,
        out_folders,
    }
}

/// [`mine_of`] the mailbox `id`, read as the carrier (nothing known when it cannot be read).
pub fn mine_at(host: &dyn crate::Host, id: Option<&str>) -> Mine {
    let view = id.and_then(|i| host.get_as_system(i).ok());
    mine_of(
        view.as_ref()
            .and_then(|v| crate::import::part(v, crate::MAILBOX)),
    )
}

/// A given `direction` (import, addSource): `Ok(None)` when missing or null, `in` or `out`, else
/// `mail.bad_direction` (400).
pub fn direction_param(params: &Value) -> Result<Option<&'static str>, String> {
    match params.get("direction") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim() == IN => Ok(Some(IN)),
        Some(Value::String(s)) if s.trim() == OUT => Ok(Some(OUT)),
        Some(v) => Err(crate::error(
            "mail.bad_direction",
            "direction must be in or out",
            json!({ "param": "direction", "given": v, "hint": "give in (received) or out (sent by the owner of the mailbox) only when you know it for certain; leave it out otherwise" }),
        )),
    }
}

/// A given `folderUse` (import, addSource): `Ok(None)` when missing or null, one of
/// [`FOLDER_USES`], else `mail.bad_folder_use` (400).
pub fn folder_use_param(params: &Value) -> Result<Option<&'static str>, String> {
    match params.get("folderUse") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if FOLDER_USES.contains(&s.trim()) => {
            Ok(FOLDER_USES.iter().copied().find(|u| *u == s.trim()))
        }
        Some(v) => Err(crate::error(
            "mail.bad_folder_use",
            "folderUse must be one of inbox, sent, drafts, trash, junk, archives, all, templates, outbox",
            json!({ "param": "folderUse", "given": v, "hint": "give the folder's special-use marker as the server or the mail program names it, or leave it out" }),
        )),
    }
}

/// The attributes `direction` and `directionBy` of a mail.
pub fn attrs(direction: &str, by: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("direction".into(), Value::from(direction));
    m.insert("directionBy".into(), Value::from(by));
    m
}

/// The attributes of a mail the module writes: `out`, by the module.
pub fn written_here() -> Map<String, Value> {
    attrs(OUT, BY_MODULE)
}

fn list(a: &Map<String, Value>, k: &str) -> Vec<String> {
    a.get(k)
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// The heuristic direction of a stored mail, from its attributes (`folder`, `folderUse`, `from`,
/// `to`, `cc`; `Delivered-To` is not stored and does not count here), for the stock and for
/// `addSource`.
pub fn guess_stored(a: &Map<String, Value>, mine: &Mine) -> &'static str {
    let (to, cc) = (list(a, "to"), list(a, "cc"));
    guess(
        &Seen {
            folder: attr(a, "folder"),
            folder_use: attr(a, "folderUse"),
            from: attr(a, "from"),
            to: &to,
            cc: &cc,
            delivered_to: &[],
        },
        mine,
    )
}

/// Whether a stored mail was written here: it has `sendStatus` (a draft, or queued by an earlier
/// version), carries the module's send records (`mail:SendLog`, `mail:SendOrder`), is stored
/// finished (`prerendered`) or belongs to a campaign, and was not imported (`mail:Imported`).
pub fn written_here_view(view: &Value) -> bool {
    let Some(a) = crate::import::part(view, crate::MAIL) else {
        return false;
    };
    if crate::import::part(view, crate::inbox::IMPORTED).is_some() {
        return false;
    }
    attr(a, "sendStatus").is_some()
        || a.get("prerendered").and_then(Value::as_bool) == Some(true)
        || attr(a, "campaign").is_some()
        || crate::order::has_order(view)
        || crate::order::log_of(view).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mine() -> Mine {
        Mine {
            addresses: vec!["owner@example.org".into(), "team@example.org".into()],
            out_folders: vec![],
        }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn to_self_through_a_list_in_the_inbox_is_received() {
        let to = s(&["list@example.org"]);
        let seen = Seen {
            folder: Some("INBOX"),
            from: Some("Owner <Owner@Example.org>"),
            to: &to,
            ..Default::default()
        };
        assert_eq!(guess(&seen, &mine()), IN);
    }

    #[test]
    fn from_self_without_folder_but_to_self_is_received() {
        let to = s(&["owner@example.org"]);
        let seen = Seen {
            from: Some("owner@example.org"),
            to: &to,
            ..Default::default()
        };
        assert_eq!(guess(&seen, &mine()), IN);
        let list = s(&["list@example.org"]);
        let dt = s(&["OWNER@example.org"]);
        let seen = Seen {
            from: Some("owner@example.org"),
            to: &list,
            delivered_to: &dt,
            ..Default::default()
        };
        assert_eq!(guess(&seen, &mine()), IN);
        let cc = s(&["Team <team@example.org>"]);
        let seen = Seen {
            from: Some("owner@example.org"),
            to: &list,
            cc: &cc,
            ..Default::default()
        };
        assert_eq!(guess(&seen, &mine()), IN);
    }

    #[test]
    fn from_self_without_folder_to_others_is_sent() {
        let to = s(&["someone@example.com"]);
        let seen = Seen {
            from: Some("Owner@Example.ORG"),
            to: &to,
            ..Default::default()
        };
        assert_eq!(guess(&seen, &mine()), OUT);
        let seen = Seen {
            from: Some("someone@example.com"),
            to: &to,
            ..Default::default()
        };
        assert_eq!(guess(&seen, &mine()), IN);
        assert_eq!(guess(&Seen::default(), &mine()), IN);
    }

    #[test]
    fn localized_sent_and_drafts_folders_are_out() {
        for f in [
            "Sent",
            "sent items",
            "Sent Messages",
            "SENT MAIL",
            "Gesendet",
            "Gesendete Elemente",
            "Gesendete Objekte",
            "Drafts",
            "Entwürfe",
        ] {
            let seen = Seen {
                folder: Some(f),
                ..Default::default()
            };
            assert_eq!(guess(&seen, &mine()), OUT, "{f}");
        }
    }

    #[test]
    fn hierarchy_prefixes_are_looked_through() {
        for f in [
            "INBOX.Sent",
            "INBOX/Sent Items",
            "[Gmail]/Sent Mail",
            "[Gmail]/Entwürfe",
            "INBOX.Gesendete Objekte",
        ] {
            let seen = Seen {
                folder: Some(f),
                ..Default::default()
            };
            assert_eq!(guess(&seen, &mine()), OUT, "{f}");
        }
        let to = s(&["someone@example.com"]);
        for f in [
            "INBOX",
            "INBOX.Projects",
            "Archive/2026",
            "[Gmail]/All Mail",
        ] {
            // a known folder that is no sent or drafts folder: received, whoever wrote it
            let seen = Seen {
                folder: Some(f),
                from: Some("owner@example.org"),
                to: &to,
                ..Default::default()
            };
            assert_eq!(guess(&seen, &mine()), IN, "{f}");
        }
    }

    #[test]
    fn the_mailboxs_own_folder_counts() {
        let m = Mine {
            addresses: vec![],
            out_folders: vec!["INBOX.Brouillons".into()],
        };
        for f in ["INBOX.Brouillons", "inbox.brouillons", "Brouillons"] {
            let seen = Seen {
                folder: Some(f),
                ..Default::default()
            };
            assert_eq!(guess(&seen, &m), OUT, "{f}");
        }
    }

    #[test]
    fn without_addresses_of_the_mailbox_only_the_folder_decides() {
        let none = Mine::default();
        let to = s(&["someone@example.com"]);
        let seen = Seen {
            from: Some("owner@example.org"),
            to: &to,
            ..Default::default()
        };
        assert_eq!(guess(&seen, &none), IN);
        let seen = Seen {
            folder: Some("Sent"),
            ..seen
        };
        assert_eq!(guess(&seen, &none), OUT);
    }

    #[test]
    fn every_folder_use_value() {
        let to = s(&["someone@example.com"]);
        // the marker comes before the folder's name (filed under INBOX or Sent by name)
        let from_owner = Seen {
            folder: Some("INBOX"),
            from: Some("owner@example.org"),
            to: &to,
            ..Default::default()
        };
        let from_other = Seen {
            folder: Some("Sent"),
            from: Some("someone@example.com"),
            to: &to,
            ..Default::default()
        };
        for (u, owner, other) in [
            ("sent", OUT, OUT),
            ("drafts", OUT, OUT),
            ("outbox", OUT, OUT),
            ("templates", OUT, OUT),
            ("inbox", IN, IN),
            ("junk", IN, IN),
            // no direction in the marker: the sender decides, the folder's name is not looked at
            ("trash", OUT, IN),
            ("archives", OUT, IN),
            ("all", OUT, IN),
        ] {
            let a = Seen {
                folder_use: Some(u),
                ..from_owner
            };
            assert_eq!(guess(&a, &mine()), owner, "{u} from the owner");
            let b = Seen {
                folder_use: Some(u),
                ..from_other
            };
            assert_eq!(guess(&b, &mine()), other, "{u} from another");
        }
    }

    #[test]
    fn mailbox_addresses_and_folders() {
        let mut a = Map::new();
        a.insert("account".into(), Value::from("login-name"));
        a.insert("smtpAccount".into(), Value::from("Owner@Example.org"));
        a.insert("sendFrom".into(), Value::from("Owner <owner@example.org>"));
        a.insert("draftsFolderName".into(), Value::from("INBOX.Drafts"));
        let m = mine_of(Some(&a));
        assert_eq!(m.addresses, vec!["owner@example.org".to_string()]);
        assert_eq!(m.out_folders, vec!["INBOX.Drafts".to_string()]);
        assert_eq!(mine_of(None), Mine::default());
    }

    #[test]
    fn parameters() {
        assert_eq!(direction_param(&json!({})), Ok(None));
        assert_eq!(direction_param(&json!({ "direction": null })), Ok(None));
        assert_eq!(
            direction_param(&json!({ "direction": "out" })),
            Ok(Some(OUT))
        );
        assert_eq!(direction_param(&json!({ "direction": "in" })), Ok(Some(IN)));
        for bad in [json!("sent"), json!(""), json!(1), json!(true)] {
            let e = direction_param(&json!({ "direction": bad })).unwrap_err();
            assert!(e.contains("\"mail.bad_direction\""), "{e}");
            assert!(e.contains("\"status\":400"), "{e}");
        }
        for u in FOLDER_USES {
            assert_eq!(folder_use_param(&json!({ "folderUse": u })), Ok(Some(u)));
        }
        for bad in [json!("Sent"), json!("flagged"), json!(""), json!(3)] {
            let e = folder_use_param(&json!({ "folderUse": bad })).unwrap_err();
            assert!(e.contains("\"mail.bad_folder_use\""), "{e}");
            assert!(e.contains("\"status\":400"), "{e}");
        }
    }
}
