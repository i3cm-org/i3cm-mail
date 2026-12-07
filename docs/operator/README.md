# Operator guide

The mail module is installed per instance by the operator and activated per tenant by the tenant
administrator ([../tenant-admin/README.md](../tenant-admin/README.md)). It holds no secrets and
opens no network connections; the drones and workers that fetch, send and deposit mail, make
archive PDFs and unpack TNEF attachments are separate programs the operator runs.

## Requirements

| Item | Requirement |
|---|---|
| Kernel | 0.11.1 or later (rights paths with the step `_room`; the carrier assigns a caller's upload in `storeArchivePdf`). Module 0.12.0 is built and checked against kernel 0.11.3. |
| Modules | `base` and `dms` must be active in the tenant |
| Module world | the component is built against `i3cm:module@0.6.6` |
| Mandatory | no: the module is activated per tenant. **Planned (kernel 0.12):** mandatory and active in every tenant |

## Installing

Install the signed package like any module (see the kernel's operator documentation):

```sh
i3cm-server module install mail-<version>.tar.gz          # signature read from mail-<version>.tar.gz.sig
i3cm-server module install mail@<version> --registry <url or file>
```

The module is in force after the next start of the main containers; tenants then activate it with
`POST /v1/modules/mail/activate`. Activation creates the room `mail`, the module's profiles and its
carrier `system` (profile `keeper`). The carrier's rights reach the root room (it reads rooms,
mailboxes and accounts there), so activation reports them `red`.

Updates reach existing tenants at the next start; profiles of the module are set to the module's
definition by the kernel's module sync.

### Building from source

The code is a WebAssembly component in `ops/` (Rust, `wasm32-wasip2`), built for size (it is
compiled at every start of the kernel). Check the types and pack as described in the repository
README with the kernel's `typecat` (check) and `pack.mjs` (package). The release workflow packs,
signs and publishes the package on every tag `v<x.y.z>`.

## Drones and workers

Create one drone account per program (`POST /v1/drones`), with the profile it needs, and attach its
configuration (`base:DroneConfig`) naming the filters it works on. Credentials stay in the
environment of the drone, never in the tenant.

| Program | Profile | Filters |
|---|---|---|
| Importer (fetching drone) | `mail:importer` | none (calls `mail:import`) |
| Sending drone | `mail:dispatcher` | `mail:needsSend`, `mail:readyToSend` |
| Depositing drone | `mail:depositor` (plus `mail:importer` when it imports from a connection) | `mail:needsDeposit`, `mail:readyToDeposit` or `mail:readyToDepositImap`, `mail:mailboxesWithoutDraftsFolder` |
| Archiving worker (`archive-pdf`) | `mail:archiver` | `mail:needsArchivePdf`, `mail:readyToArchive` |
| TNEF worker (`tnef`) | `mail:tnefReader` | `mail:needsTnef`, `mail:readyForTnef` |

Give `dispatcher`, `archiver`, `tnefReader` and `depositor` only to their programs: their write
rights are plain rights on the objects in their work lists, and only the module's hooks and
operations keep them to their reports.

If `storeArchivePdf` answers `mail.kernel_too_old`, the kernel does not let the carrier assign the
worker's upload: update the kernel; the worker stops archiving until then.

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
| Readers | `readers` (accounts and groups that read the mailbox room) |

The sender address is `sendFrom`, else `smtpAccount`, else `account`, and must be an address.
Addresses are ASCII; internationalized addresses are not supported yet.

## Limits

| Limit | Value |
|---|---|
| One read of an original, upload or content | 16 MiB (larger mails: `stripped` and `parts`) |
| Objects per import | 100, of them at most 20 nested mails; nesting depth 3; fewer than 400 MIME parts |
| Recipients per message | 100 |
| Attachments per draft, `compose` or send | 50 |
| `sendRendered` | 50 items and 2 097 152 bytes per call |
| Mailboxes per tenant for the room check | 5000 |
| Worker tries (archive, TNEF) | 3 |
| Deposit reports | 8; confirmation valid 7 days |

## Planned (kernel 0.12)

Not built yet. With kernel 0.12 the module becomes mandatory and is activated in existing tenants
by the upgrade. The move is one cut: a package built for kernel 0.11.x is not meant to run on
kernel 0.12, nor the other way round. Plan for:

- emptying the send and deposit queues before the cut, and noting profile assignments;
- after the cut: activating the delivery-way modules, giving each drone and worker a read profile
  on the room `mail` and a write profile on its work room (the conditioned profiles `dispatcher`,
  `depositor`, `mailboxReader`, `archiver` and `tnefReader` are not carried over), giving the text
  worker of `dms` its right on the room `mail`, and running `freezeStock` until it answers
  `next: null`;
- `send` refusing mailboxes without `smtpServer`.
