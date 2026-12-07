# 0006 — Mails are sent through a queue with a send window; queue states are written only by the module

- Status: accepted
- Date: 2026-12-05

## Context

A mailing queues thousands of mails at once. If the sending drone saw all of them, one mailing
would fill its work list and hold back every other mailbox, and a domain that refuses mail would
block the queue with retries. The queue itself must be trustworthy: a mail must go out as it was
queued, and nobody but the module may queue or cancel.

## Decision

1. `send` and `sendRendered` store the final message and queue the mail; the envelope recipients
   are fixed at that moment.
2. Of the queued mails of a mailbox at most `sendWindow` (default 10) are in the window; only
   those stand in the drone's filters. The window fills oldest first whenever something happens in
   the mailbox.
3. Every report takes a mail out of the window; a retried mail goes to the back of the queue, and
   retried mails hold at most half the window.
4. Waiting mails of a campaign move in only while their mailing is approved.
5. The hook `checkMail` lets only the module write the queue and window attributes and the states
   `queued` and `cancelled`, and fixes what a queued mail is sent as.

## Alternatives considered

- **Rate limiting in the drone only:** the drone would still see the whole queue, and fairness
  between mailboxes would be its business.
- **One queue object per mail:** a second object to keep in step with the mail.

## Consequences

A large mailing cannot starve other mailboxes; drones need no change. The limit is soft (orders at
the same moment may add a few mails), and one fill moves at most 10 mails, so a much larger window
fills over several events. A queued mail cannot be withdrawn by editing it.
