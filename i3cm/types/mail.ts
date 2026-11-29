import { ns, hasContent, partOf, inheritsRights, indexed, uniqueIn, Ref, DateTime } from "@i3cm/lib";
import { Carrier } from "@i3cm/base";
import { Document } from "@i3cm/dms";

/**
 * A mailbox (one IMAP account). It lives in a room of its own; the mails of the mailbox live in the
 * same room and point to it through `mailbox`. `readers` are the accounts and groups allowed to read
 * its mails. `credentialRef` names the importer's credentials; it never holds a secret.
 */
@ns("mail")
export class Mailbox {
  @indexed name!: string;
  @indexed server!: string;
  @indexed account!: string;
  credentialRef?: string;
  description?: string;
  readers!: Ref<Carrier, "readableMailboxes">[];
}

/**
 * An e-mail, a document of `dms`. The content is the original message (`message/rfc822`, an `.eml`
 * file). Header data are kept raw (encoded words decoded, values on one line): `title` is the
 * subject (or "(no subject)"), `sender` the display name of the sender (or the address), `from` the
 * address; `documentDate` is the day it was sent. The texts come from `dms:Document`: `txt` and
 * `html` are the bodies verbatim, `md` the best Markdown (from HTML, else the plain text; images link
 * to the files of the attachments), `mdplain` the searchable text cut from `md`. `contentHash` is
 * the duplicate key (`mailv2:<hex>`); a mail already stored in another mailbox is `duplicateOf` it.
 * A mail nested in another (`message/rfc822` part) is a mail of its own and part of its `carrier`;
 * it has no `contentHash`. Within one room (mailbox) the key is unique among mails; attachments with
 * the same file hash do not count.
 */
@ns("mail") @hasContent("message/rfc822") @uniqueIn("room", "contentHash")
export class Mail extends Document {
  @indexed subject?: string;
  @indexed from?: string;
  to?: string[];
  cc?: string[];
  bcc?: string[];
  replyTo?: string[];
  recipients?: string[];
  @indexed sentAt?: DateTime;
  dateAsWritten?: string;
  @indexed receivedAt!: DateTime;
  @indexed messageId?: string;
  inReplyTo?: string;
  references?: string[];
  contentType?: string;
  @indexed folder?: string;
  flags?: string[];
  mailbox?: Ref<Mailbox, "mails">;
  @partOf carrier?: Ref<Mail, "embedded">;
}

/**
 * An attachment of a mail, a document of `dms`: content with its file name, texts, and links to
 * further objects through `concerns`. Inline parts (images in the HTML body) are attachments too,
 * with their `contentId`. It is part of its mail and is deleted with it, and it is read and written
 * with the rights the caller has on its mail.
 */
@ns("mail")
export class MailAttachment extends Document {
  @partOf @inheritsRights mail!: Ref<Mail, "attachments">;
  @indexed contentId?: string;
  inline!: boolean;
}
