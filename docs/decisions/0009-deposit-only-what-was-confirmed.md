# 0009 — A draft is deposited only as the exact bytes an account confirmed

- Status: accepted
- Date: 2026-12-03

## Context

An agent prepares a reply; a person should send it from their own mail program. The draft must
arrive in the drafts folder exactly as it was approved, in the folder that was shown, and a later
edit of the draft or of the mailbox must not slip through unnoticed.

## Decision

1. `depositPreview` builds the message once and freezes it, with its target (mailbox, server,
   account, folder, UIDVALIDITY, flags), as a `mail:Deposit` with a fingerprint over both.
2. `confirmDeposit` records which account confirmed that fingerprint; any account that may write
   the draft may confirm, a person's or an agent's, because a deposited draft sends nothing.
3. `deposit` queues only a confirmed, unchanged deposit, confirmed within 7 days; the drone checks
   the fingerprint, the confirmation age and the folder again before appending.
4. Only the module writes deposits (hook `checkDeposit`); server error texts are never stored.

## Alternatives considered

- **Deposit the draft as it is at append time:** what was approved and what arrives could differ.
- **Only persons may confirm:** the person sending from the mail program is the real control.

## Consequences

Edits after the preview do not change the deposit; a changed target or a new sign-in makes the
preview stale and needs a new one. The deposited message carries `Bcc` and an
`X-I3cm-Deposit-Id` header, by which the drone finds it again after a crash.
