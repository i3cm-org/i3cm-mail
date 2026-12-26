import type { ProfileDef } from "@i3cm/lib";

/**
 * The way module of the sending drone. It brings no types: `send`, `sendRendered`, `sendJob`,
 * `beginAttempt` and `recordAttempt` stay in `mail`, and so does the work room `mail-work/smtp`,
 * where `mail` puts every mail that carries an order to send it (filter `@mail:sendWork`; mails
 * queued by earlier versions: `@mail:reportable`). The drone takes mails by lock from
 * `@mail:readyToSend`, the kernel's send window on `mail:SendOrder`, woken by `@mail:needsSend`.
 */
export const module = { name: "mail-smtp", requires: ["base", "dms", "mail"], version: "0.19.0-alpha.1" };
export const rooms: string[] = [];

export const profiles: ProfileDef[] = [
  /**
   * For the sending drone: reads mailboxes in `mail` and `mail-private` (their SMTP settings), the
   * campaigns there (`mail:Campaign`: `@mail:readyToSend` follows `campaignRef` to `paused` and
   * `cancelled`, and a campaign the drone could not read would count as neither) and the mails
   * that lie in the work room `mail-work/smtp` with their orders and send logs. It locks a mail by
   * `write` on its order (`mail:SendOrder`) and reports on it with `beginAttempt` and
   * `recordAttempt` (they ask for that right at the mail, then write as the carrier of `mail`); a
   * failed attempt it reports to the kernel (`fail`). The message comes from `sendJob`, from the
   * mail's own content. A direct change of the order or the mail is refused (`mail.module_only`).
   * Mails queued by earlier versions it reports on with `sent` (`create@mail:Report` at the mail).
   * A report repeated after the order ended is answered by `create@mail:Report` in the work room,
   * the marker the right below gives (the right at the mail ended with the order).
   * Assign it without a room, so that each right acts at the room it names.
   * The drone's settings (text `base:settings` of its account, not part of this package) name
   * `closedIds: ["mail.campaign_cancelled"]`, so that it drops a mail of a cancelled campaign; a
   * mail of a paused campaign it releases without a report (for mails queued by earlier versions
   * reported with `sent`, `retryIds: ["mail.campaign_paused"]` reports it as `retry`).
   */
  { name: "dispatcher",
    selfService: "the sending drone ends the order of a mail it sent; that it then may no longer lock the mail is intended", rights: [
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:Mailbox"], room: "mail-private" },
    // the campaigns of the mails: the filter `readyToSend` sees their `paused` and `cancelled` only
    // through the drone's read
    { sign: "+", art: ["read"], types: ["mail:Campaign"], room: "mail" },
    { sign: "+", art: ["read"], types: ["mail:Campaign"], room: "mail-private" },
    // write on the mail only for the write lock it takes the mail by (`@mail:readyToSend`); the
    // mail itself is changed by `sent`, as the carrier of `mail`
    { sign: "+", art: ["read", "write"], types: ["mail:Mail"], room: "mail-work/smtp" },
    { sign: "+", art: ["read"], types: ["dms:Document", "mail:MailAttachment"], room: "mail-work/smtp" },
    // write on the order only for the write lock it takes the mail by (`@mail:readyToSend`) and
    // for its report of a failed attempt to the kernel; the order itself is changed by the reports
    { sign: "+", art: ["read", "write"], types: ["mail:SendOrder"], room: "mail-work/smtp" },
    { sign: "+", art: ["read"], types: ["mail:SendLog"], room: "mail-work/smtp" },
    { sign: "+", art: ["create"], types: ["mail:Report"], room: "mail-work/smtp" } ] },
];
