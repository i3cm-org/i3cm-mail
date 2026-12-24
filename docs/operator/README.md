# Operator guide

The mail module is installed per instance by the operator. It is mandatory: the kernel activates
it in every tenant ([../tenant-admin/README.md](../tenant-admin/README.md)). It holds no secrets and
opens no network connections; the drones and workers that fetch, send and deposit mail, make
archive PDFs and unpack TNEF attachments are separate programs the operator runs.

## Requirements

| Item | Requirement |
|---|---|
| Kernel | 0.12 (rights at rooms, profiles without conditions, filter and lifecycle hooks, mandatory modules). Module 0.13.1 is built and checked against kernel 0.12.4 (tag `v0.12.4-rc.1`) and `dms` 0.5.0. It is not meant to run on kernel 0.11.x. |
| Modules | `base`, and `dms` 0.5.0 or later |
| Module world | the component is built against `i3cm:module@0.12.0` (kernel 0.12.7 or later, as `dms` 0.6 requires; `minKernel` in `module.ts`). Since WIT 0.10 `may(<room>, "create@…")` answers as an order creating in the room would, also when the caller cannot read the room |
| Mandatory | yes: the module is active in every tenant |
| Way modules | `mail-smtp` (sending drone) and `mail-imap` (fetching drone) are modules of their own in this repository (`ways/`), with no WebAssembly component, only `module.ts` and display texts; they require `base`, `dms` and `mail`. They are **not yet packaged** (see [Way modules from source](#way-modules-from-source)). The way module of the depositing drone, `mail-imap-proposal`, is not part of this repository. |

## Installing

Install the signed package like any module (see the kernel's operator documentation):

```sh
i3cm-server module install mail-<version>.tar.gz          # signature read from mail-<version>.tar.gz.sig
i3cm-server module install mail@<version> --registry <url or file>
```

The module is in force after the next start of the main containers; as a mandatory module it is
active in every tenant. Activation creates the module rooms, the module's profiles and its carrier
`system` (profile `keeper`), and runs the lifecycle hook `setup`, which does no work over the stock (mailboxes without a room
get one from `prepareStock`). The module rooms lie directly below the root room; the `/` is part of the name:

| Room | Holds |
|---|---|
| `mail` | the mailbox rooms (one per mailbox below it), and every mail, attachment, deposit and archive PDF of the mailboxes below it (those of connection mailboxes lie in `mail-private` and their own room) |
| `mail-private` | the mailboxes of mailbox connections and their mails; no profile of a person names it |
| `mail-work/smtp` | mails the sending drone may report on (in addition to their mailbox room) |
| `mail-work/imap-proposal` | queued deposits, and mailboxes the depositing drone reaches |
| `mail-work/tnef` | TNEF attachments of received mails waiting for the TNEF worker |
| `mail-work/archive` | open archive tasks (`mail:ArchiveTask`) of mails waiting for their archive PDF |

An object lies in several rooms: a mail in its mailbox room, and, while a drone or worker has work
on it, in that program's work room as well; attachments lie where their mail lies. The carrier's
rights reach the root room, so activation reports them `red`: it reads rooms, mailboxes and
accounts and groups (`base:Carrier`) there, creates (but never writes) rooms, places and removes
`mail:Mailbox`, `dms:Channel` and `mail:Mail`, and places `mail:Recheck` there, because the rooms
of connection mailboxes lie below the connections' rooms, outside the module's rooms. In
the module's rooms it places and removes only the types placed there.

Updates reach existing tenants at the next start; profiles of the module are set to the module's
definition by the kernel's module sync, and the lifecycle hook `setup` runs again when the module's
version rises.

### Building from source

The code is a WebAssembly component in `ops/` (Rust, `wasm32-wasip2`), built for size (it is
compiled at every start of the kernel). Check the types and pack as described in the repository
README with the kernel's `typecat` (check) and `pack.mjs` (package). The release workflow packs,
signs and publishes the package on every tag `v<x.y.z>`.

### Way modules from source

The way modules in `ways/` are not yet packaged: neither the CI nor the release workflow builds
them. Pack one from its directory with the kernel's `pack.mjs`, without `--wasm` (it has no code),
giving `dms` and `mail` as required modules; the repository README shows the commands. Then
install the package as above: unsigned only on a development instance, else signed with your own
key, which you add as trusted (see the kernel's operator documentation).

## Drones and workers

Create one drone account per program (`POST /v1/drones`), with the profile it needs, and attach its
configuration (`base:DroneConfig`) naming the filters it works on. Credentials stay in the
environment of the drone, never in the tenant.

Profiles carry no conditions: every right names a fixed room. **Assign the drone and worker
profiles without a room**, so that each right acts at the room it names (reading in `mail` and
`mail-private`, writing in the program's work room).

| Program | Profile (module) | Filters |
|---|---|---|
| Fetching drone | `mail:fetcher` (`mail`; reads mailboxes only, stores mails with `mail:import`) | none (calls `mail:import`); its way module `mail-imap` brings no profile yet |
| Sending drone | `mail-smtp:dispatcher` (`mail-smtp`, not yet packaged) | `mail:needsSend`, `mail:readyToSend` |
| Depositing drone | `mail-imap-proposal:depositor` (`mail-imap-proposal`, not in this repository) | `mail:needsDeposit`, `mail:readyToDeposit`, and the filters of its way module |
| Archiving worker (`archive-pdf`) | `mail:archiver` (`mail`) | `mail:needsArchivePdf`, `mail:readyToArchive` (archive tasks, `mail:ArchiveTask`) |
| TNEF worker (`tnef`) | `mail:tnefReader` (`mail`) | `mail:needsTnef`, `mail:readyForTnef` |

The sending drone (job mode, executor `smtp`) also needs these free settings, the text
`base:settings` of its account: `{"retryIds": ["mail.campaign_paused"], "closedIds": ["mail.campaign_cancelled"]}`. With them it reports a mail of a paused campaign as
`retry` (it waits outside the send window, no attempt counted) and drops a mail of a cancelled
campaign without a report; without them it reports both as `failed`.

An importer that should also read the mails it stores gets `mail:importer` at the room it works in
instead of `mail:fetcher`.

A drone or worker may report only on an object that lies in its work room (`mail.not_waiting`
otherwise) and only while it may create the marker type `mail:Report` in that work room, which its
profile allows there only. A drafter or sender who may write the same object holds no such right,
so it cannot report in a program's place. Give the drone and worker profiles only to their
programs all the same: within its work room a program's write right is a plain one.

The write right of the sending drone, the archiving worker and the TNEF worker in their work rooms
serves the write lock they take objects by; the module records their reports as its carrier.

If `storeArchivePdf` answers `mail.kernel_too_old`, the kernel does not let the carrier assign the
worker's upload (kernel 0.12 does): run the module on kernel 0.12; the worker stops archiving until
then.

## Mailbox fields

A mailbox (`mail:Mailbox`) names everything a drone needs to reach the account, but never a
secret: `credentialRef` and `smtpCredentialRef` are names the drone resolves in its own
environment.

| Purpose | Fields |
|---|---|
| Identity | `name`, `server` (host, optional `:port`), `account` (login), `description?` |
| Fetching | `credentialRef?` |
| Sending | `smtpServer?` (`host:port`), `smtpSecurity?` (`tls`, `starttls`), `smtpAccount?` (default `account`), `smtpCredentialRef?` (default `credentialRef`), `sendFrom?` (sender address when the login is not one), `appendSent?` (store sent mails in the IMAP sent folder) |
| Pace | `sendRate?` (mails per minute, 1 to 600, default 30), `sendWindow?` (queued mails the drone sees at once, 1 to 1000, default 10) |
| Depositing drafts | `access?` (`imap-password` default, `imap-oauth`, `graph`, `davmail`), `draftsFolder?` (instead of the server's `\Drafts`); `draftsFolderName`, `draftsUidValidity`, `draftsResolvedAt` are recorded by the drone (clear `draftsFolderName` to let it look again) |
| Connection | `connection` (set only by `createConnectionMailbox`) |
| Readers | `readers` (accounts and groups meant to read the mailbox; recorded only: they read once the tenant administrator assigns them `mail:reader` at the mailbox's room; empty at a mailbox of a mailbox connection) |
| Queue | `queueSeq` (counted up by `sendRendered`, written only by the module) |

The sender address is `sendFrom`, else `smtpAccount`, else `account`, and must be an address.
Addresses are ASCII; internationalized addresses are not supported yet.

## Limits

| Limit | Value |
|---|---|
| One read of an original, upload or content | 16 MiB (a larger mail is stored uncut from its upload and cut by the cutting drone) |
| Objects per import | 100, of them at most 20 nested mails; nesting depth 3; fewer than 400 MIME parts (beyond: stored uncut for the cutting drone) |
| Recipients per message | 100 |
| Attachments per draft, `compose` or send | 50 |
| `sendRendered` | 50 items and 2 097 152 bytes per call |
| Mailboxes per tenant for the room check | 5000 |
| Worker tries (archive, TNEF) | 3 |
| Deposit reports | 8; confirmation valid 7 days |

## Upgrading from module 0.12 (kernel 0.11.x)

The move to kernel 0.12 is one cut: module 0.12 was built for kernel 0.11.x, module 0.13 for
kernel 0.12. Note the profile assignments of drones, workers and mailbox readers before the cut.
After it:

- the upgrade runs the lifecycle hook `setup`, which does no work over the stock; mailboxes without
  a room get one in the first phase of `prepareStock` (mailboxes of connections and mailboxes
  outside `mail` are left as they are);
- install the way module `mail-smtp` (from source for now, see
  [Way modules from source](#way-modules-from-source)) and the depositing drone's way module, let
  the tenants activate them, and give each drone
  and worker its profile from the table above, without a room. The profiles `mail:dispatcher`,
  `mail:depositor` and `mail:mailboxReader` no longer exist;
- give the readers of each mailbox `mail:reader` at the mailbox's room (see the
  [tenant administration guide](../tenant-admin/README.md));
- let the tenant administrator call `mail:prepareStock` until it answers `next: null`: it gives the
  remaining mailboxes their rooms and brings the mails, attachments, mailboxes and deposits stored
  before into their rooms and work rooms, queued mails and deposits included. Attachments stored
  before keep their own placement in the room they were created in as well (a known limitation:
  whoever reads that room still reads these attachments after their mail has moved);
- workers of `dms` that make texts of mails and attachments reach them as far as their profile
  reaches the rooms the mails lie in (`mail`, and `mail-private` for mailboxes of connections);
  they write the derived texts of frozen attachments with their own profiles;
- the archiving worker now takes archive tasks (`mail:ArchiveTask`) from `needsArchivePdf` and
  `readyToArchive`, and its job operations take the task or the mail as `id`: update the worker
  with the module;
- after `prepareStock`, let the tenant administrator call `mail:freezeStock` until it answers
  `next: null` (with `dryRun: true` first to count): it freezes the mails stored before. Mails are
  frozen at once; page images and unpacked archive parts of frozen attachments depend on a later
  `dms`.

`send` now refuses a mailbox without `smtpServer` (`mail.no_smtp`), and `createMailbox` a parent
outside `mail` (`mail.bad_parent`).

### Breaking: archiving worker

The archiving worker's contract changes with module 0.13:
- `needsArchivePdf` and `readyToArchive` list `mail:ArchiveTask` objects, not `mail:Mail`. The
  worker locks the task and reports with `expectVersions` on the task.
- `archiveJob` answers `archiveTask` as well; `inputs[].object` is still the mail.
- `storeArchivePdf` no longer answers `replaced`; it stores a new frozen archive PDF beside the
  mail and deletes the task. On a mail that is not frozen it gives `mail.not_frozen`.
- The profile `archiver` writes archive tasks in `mail-work/archive`, no longer mails.

Steps: stop the worker before the upgrade; update it; start it again after `prepareStock` and
`freezeStock` have run. Mails stored before get archive tasks only through `freezeStock`.

### Freezing

`freezeStock` cannot be undone: a frozen mail is never unfrozen. Note before running it: mails in
`Junk` freeze too and can then no longer be deleted (spam handling is planned); objects that mails
point to through `concerns` or `duplicateOf` can no longer be deleted while a frozen mail points to
them, and `concerns` of a frozen mail can no longer be changed (tasks, projects and binders that
should relate to a mail later must hold the reference on their side; binders of `dms` 0.5 hold
their documents at the binder and take frozen mails); a sent mail still linked to its
letterhead loses that link, so the letterhead stays deletable; `skipped` counts mails of mailboxes you may not write (another administrator who may write
them must run it as well) and mails in rooms where the module may not freeze
(`skippedFor` says which).

**A mail waiting for TNEF** (`waitsFor: "tnef"`, filter `mail:waitingForTnef`) stays open and is
written only by the module until the TNEF worker reports on its last TNEF attachment. There is no
deadline: a worker that never reports leaves the mail waiting. The way out is to give up on the
attachment by hand. Only the TNEF worker's account holds the marker in `mail-work/tnef`, so the
call needs that account's token: ask whoever runs the worker, stop the worker first, and send
`mail:failTnef {id: <the TNEF attachment>, status: "failed"}` with it:

```sh
curl -s -H "Authorization: Bearer $TNEF_WORKER_TOKEN" -H 'Content-Type: application/json' \
  -X POST $SERVER/v1/modules/mail/ops/failTnef -d '{"id": "<attachment id>", "status": "failed"}'
```

The mail then freezes without the unpacked parts; start the worker again afterwards.

## Planned

Not built yet: spam handling; showing in the views whether a mail is frozen. See [architecture.md](../architecture.md#planned).
