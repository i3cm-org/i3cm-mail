import type { ProfileDef } from "@i3cm/lib";

/**
 * The way module of the sending drone. It brings no types: `send`, `sendRendered`, `sendJob` and
 * `sent` stay in `mail`, and so does the work room `mail-work/smtp`, where `mail` puts every mail
 * the drone may report on (filter `@mail:reportable`). The drone takes mails from
 * `@mail:readyToSend`.
 */
export const module = { name: "mail-smtp", requires: ["base", "dms", "mail"], version: "0.16.0" };
export const rooms: string[] = [];

export const profiles: ProfileDef[] = [
  /**
   * For the sending drone: reads mailboxes in `mail` and `mail-private` (their SMTP settings), the
   * campaigns there (`mail:Campaign`: `@mail:readyToSend` follows `campaignRef` to `paused` and
   * `cancelled`, and a campaign the drone could not read would count as neither) and the mails
   * that lie in the work room `mail-work/smtp`, and reports on them (`sent` asks for
   * `create@mail:Report` at the mail, then writes as the carrier of `mail`). The message comes from
   * `sendJob`, from the mail's own content. A direct change of a queued mail is refused
   * (`mail.module_only`). Assign it without a room, so that each right acts at the room it names.
   * The drone's settings (text `base:settings` of its account, not part of this package) name
   * `retryIds: ["mail.campaign_paused"]` and `closedIds: ["mail.campaign_cancelled"]`, so that it
   * reports a mail of a paused campaign as `retry` and drops one of a cancelled campaign.
   */
  { name: "dispatcher",
    selfService: "the sending drone ends the queue entry of a mail it sent; that it then may no longer write the mail is intended", rights: [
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
    { sign: "+", art: ["create"], types: ["mail:Report"], room: "mail-work/smtp" } ] },
];
