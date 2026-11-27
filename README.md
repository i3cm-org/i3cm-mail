# i3cm-mail

Mail module for [i3cm](https://github.com/i3cm-org/i3cm-base), namespace `mail:`.

It stores e-mails as objects: the original message as `.eml`, sender, recipients,
subject, time of receipt and the body as Markdown and HTML. Every attachment is a
document of the `dms` module, so it is searchable and can be attached to other
objects. Views file mails by day, by recipient and with their attachments.

Mails enter through the API, the tools or the FUSE file system. The operation
`mail:import` takes an original message and stores it with its header data, texts and
attachments in one order. The module does not fetch or send mail itself.

## Operations

Both run in the caller's identity (`POST /v1/modules/mail/ops/<op>`):

| Operation | Parameters | Result |
|---|---|---|
| `import` | `room` (id), `base64` (RFC 822 original, at most 25 MiB decoded), `filename`?, `receivedAt`? (RFC 3339) | `{"mail": id, "attachments": [id, …], "duplicate": false}`; a mail whose Message-ID is already stored is not stored again (`"duplicate": true`) |
| `reply` | `id` (a mail) | `{"to", "subject", "inReplyTo", "markdown", "eml"}`: a reply draft (RFC 822, base64); nothing is written or sent |

Header data: `receivedAt` from the topmost `Received` field, else `Date`; `sender` from
`From`, else `Sender`; `recipients` from `To`, `Cc` and `Bcc`. The text `markdown` is the
plain-text body (made from the HTML body if there is none), `html` the HTML body.
Every attachment becomes a `mail:MailAttachment` with its file name, media type and
`documentDate` set to the day of receipt. Errors: `mail.bad_params`, `mail.bad_base64`,
`mail.too_large`, `mail.unparsable`, `mail.no_date`, `mail.no_sender`, `mail.not_a_mail`.

## Layout

```
i3cm/
  module.ts            module "mail", requires base and dms; profiles reader and clerk
  index.ts             re-exports the types (import from "@i3cm/mail")
  types/mail.ts        Mail, MailAttachment (a dms Document that is part of its mail)
  aspects/mail.ts      views: mailbox (by day), recipients, withAttachments
  i18n/{de,en}.ftl     display texts
  ui/mail.html         templates for the UI frame
ops/
  logic/               reading messages and building orders (plain Rust, tested on the host)
  component/           WebAssembly component (world i3cm:module@0.6.1)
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
