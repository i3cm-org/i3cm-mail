# 0003 — The module never talks to mail servers; drones and workers do, through jobs and reports

- Status: accepted
- Date: 2026-11-29

## Context

Module code runs inside an order with a deadline of seconds, with no network access and no
secrets. Fetching, sending and appending over IMAP or SMTP take long, fail in many ways, and need
credentials. Rendering PDF/A and unpacking TNEF need tools the kernel does not ship.

## Decision

1. The module holds data, rules and work lists; it opens no connection.
2. Separate programs do the outside work: an importer calls `import`; a sending drone and a
   depositing drone take mails and deposits from named filters; workers make archive PDFs and
   unpack TNEF attachments.
3. Each kind of work has a job operation that only reads and report operations that record the
   outcome (`sendJob`/`sent`, `depositJob`/`deposited`, `archiveJob`/`storeArchivePdf`,
   `tnefJob`/`addTnefParts`).
4. Mailboxes name credentials (`credentialRef`, `smtpCredentialRef`); the secrets stay with the
   drones.

Note (2026-12-30): item 3 no longer holds without exception. `sendJob` writes when it answers
`send: false`: it ends an order whose send log says `sent`, and records unclear an attempt begun
and never reported for a mailbox without SMTP server. The drones also note that they begin
(`beginAttempt`, `beginDeposit`) before they talk to the server, so that the next holder never
sends or appends twice. The module still opens no connection.

## Alternatives considered

- **Sending from module code:** impossible within an order's deadline, and it would put secrets
  into the tenant.

## Consequences

A mail is "sent" only when the drone reports it. Drones can be replaced, scaled and restarted
independently; a stopped drone leaves its work visible in the filters. Every report must be
checked against the caller (see [0007](0007-reports-written-as-the-carrier.md)).
