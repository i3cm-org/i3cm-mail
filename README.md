# i3cm-mail

Mail module for [i3cm](https://github.com/i3cm-org/i3cm-base), namespace `mail:`.

It stores e-mails as documents of the `dms` module: the original message as `.eml`, the header
data as attributes, and four texts (`txt` and `html` verbatim, `md` as the best Markdown, `mdplain`
as the searchable text). Every attachment, inline images included, is a document of its own, so it
is searchable and can be attached to other objects. A mail forwarded as an attachment becomes a mail
of its own. Each mailbox has a room of its own; views file mails by day, recipient, folder and with
their attachments. A day, a folder or a recipient also shows its mails as a table (sender address, subject,
received, attachments); the table of a recipient has only columns that sort in the database (address,
subject, received), since a recipient may have very many mails.

Mails enter through the operation `mail:import`, called by an importer, the tools or the API. The
module does not fetch or send mail itself.

## Operations

All run in the caller's identity (`POST /v1/modules/mail/ops/<op>`):

| Operation | Parameters | Result |
|---|---|---|
| `import` | `mailbox` (id) or `room` (id); the original as `upload` (handle) or `base64` (at most 16 MiB read); for larger mails `stripped` and `parts` (below); `filename`?, `receivedAt`? (RFC 3339), `folder`?, `flags`? | `{"mail", "attachments", "embedded", "duplicateOf", "warnings"}` |
| `createMailbox` | `name`, `server`, `account`, `credentialRef`?, `description`?, `readers`? (ids, at most 200), `parent`? (room id, default the module room `mail`) | `{"mailbox", "room"}`: a room below `parent` and the mailbox in it |
| `reply` | `id` (a mail) | `{"to", "subject", "inReplyTo", "references", "markdown", "eml"}`: a reply draft (RFC 822, base64); nothing is written or sent |

**Header data** are kept raw, on one line each: `title` (the subject, or "(no subject)"), `subject`,
`sender` (display name, else address), `from`, `to`, `cc`, `bcc`, `replyTo`, `recipients`,
`sentAt`, `dateAsWritten` (when `Date` cannot be read), `receivedAt` (from the importer, else the
topmost `Received`, else `Date`), `messageId`, `inReplyTo`, `references`, `contentType`, `folder`,
`flags`. `documentDate` is the day the mail was sent.

**Texts:** `md` is made from the HTML body (scripts, styles, frames and forms dropped; links and
images only with `http`, `https`, `mailto` or a resolved `cid:`), else it is the plain text. Images
of the mail link to `attachments/<file>/<file>`, the file of the attachment in the views. HTML larger
than 2 MiB or nested deeper than 256 elements is not converted. In the views, `mail.md` shows `md`, else the plain text; writing
`mail.md` always writes `md`.

**Duplicates:** `contentHash` is `mailv2:` and a SHA-256 over the parsed, normalised content
(Message-ID, subject, sender, `To`, date, bodies, and name, type, size and hash of every other
part), so the same mail delivered on different routes gets the same key. A mail already stored in the
same room is refused with `mail.duplicate` (`params.existing` names it); one stored in another room
is imported and linked as `duplicateOf` to the original. The key is also unique per room among
mails, checked by the kernel when the order commits: of two imports of the same mail into the same
mailbox running at the same moment, one stores it and the other fails with `409
integrity.not_unique` (`params.type` `mail:Mail`, `params.attribute` `contentHash`); treat that as
a duplicate too. Two such imports into different mailboxes both succeed, but may both miss the
`duplicateOf` link.

**Upload handles** (kernel world `i3cm:module@0.6.2` or later): the original given as `upload`
becomes the mail's content as it is; attachments are stored through new handles instead of base64.
A mail larger than 16 MiB comes as three uploads: `upload` (the complete original, not read),
`stripped` (a copy with the bodies of the large parts left empty, which is parsed) and `parts`
(`[{"part": "2.1", "upload", "size", "sha256"}]`, the decoded large parts by their MIME path as in
IMAP `BODYSTRUCTURE`); size and hash of these parts enter the duplicate key and are checked against
the stored content. A large part inside a forwarded mail is not named alone: the whole
`message/rfc822` part that contains it is cut and named (it is then stored as an `.eml` attachment,
not as a mail of its own). The stripped copy is only read, not used up: delete it after the import
(`DELETE /v1/uploads/{id}`), as it counts against the open uploads of the account.

**Limits:** at most 100 objects (attachments, inline parts and nested mails) and 20 nested mails per
import, nesting depth 3 (deeper mails stay `.eml` attachments). File names are reduced to their last
path part, cleaned and at most 200 bytes.

**Errors:** `mail.bad_params`, `mail.bad_base64`, `mail.too_large`, `mail.too_many_parts`,
`mail.unparsable`, `mail.no_date`, `mail.duplicate`, `mail.not_a_mailbox`, `mail.mailbox_exists`,
`mail.not_a_mail`, `mail.upload` (the kernel offers no upload handles); each with `hint` and an HTTP
`status`: 409 for `mail.duplicate` and `mail.mailbox_exists`, 404 for `mail.not_a_mailbox` and
`mail.not_a_mail`, 422 for `mail.too_large` and `mail.too_many_parts`, 400 otherwise. Errors of the
kernel about upload handles (`upload.not_found`, `upload.consumed`, …) come back unchanged. **Warnings:** `mail.cid_unresolved`,
`mail.html_not_rendered`, `mail.depth_exceeded`, `mail.address_dropped`.

**Profiles:** `reader`, `importer` (reads and creates, changes nothing), `clerk`, `mailboxAdmin`,
`mailboxReader` (reads the mails of mailboxes that name the account or a group of it in `readers`;
attachments are read with the rights on their mail);
the carrier `system` (profile `keeper`) creates mailbox rooms.

## Layout

```
i3cm/
  module.ts            module "mail", requires base and dms; profiles, carrier, operations
  index.ts             re-exports the types (import from "@i3cm/mail")
  types/mail.ts        Mailbox, Mail and MailAttachment (both dms Documents)
  aspects/mail.ts      views: mailbox (by day), recipients, withAttachments, folders
  i18n/{de,en}.ftl     display texts
  ui/mail.html         templates for the UI frame
ops/
  logic/               reading messages and building orders (plain Rust, tested on the host);
                       uses the crate i3cm-mdplain (pinned git revision) to cut mdplain from md
  component/           WebAssembly component (world i3cm:module@0.6.6)
  wit/module.wit       the kernel's WIT world
```

Check against the kernel with its type compiler:

```sh
node tools/typecat/typecat.mjs check types --module <path>/i3cm-dms --module <path>/i3cm-mail
```

Build and test the code, then pack (without signature for development instances):

```sh
cd ops && cargo test -p mail-logic && cargo build --release --target wasm32-wasip2 && cd ..
node $KERNEL/tools/typecat/pack.mjs $KERNEL/types . --module <path>/i3cm-dms \
     --wasm ops/target/wasm32-wasip2/release/mail_ops.wasm --version <version> --out dist
```

License: Apache-2.0, see [LICENSE](LICENSE).
