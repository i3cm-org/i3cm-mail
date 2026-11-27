import { ns, hasContent, texts, partOf, indexed, Ref, DateTime, Formatted } from "@i3cm/lib";
import { Document } from "@i3cm/dms";

/**
 * An e-mail. The content is the original message as received (`message/rfc822`, an `.eml` file).
 * Sender, recipients, subject and time of receipt are taken from its header; the body is kept as
 * two texts, `markdown` (searchable) and `html`. Mails enter through the API, the tools or by
 * copying an `.eml` file into a folder of the file system; the module does not fetch mail.
 */
@ns("mail") @hasContent("message/rfc822") @texts("markdown:text/markdown", "html:text/html")
export class Mail {
  @indexed receivedAt!: DateTime;
  @indexed sender!: Formatted<"email">;
  @indexed subject!: string;
  recipients?: Formatted<"email">[];
  @indexed messageId?: string;
}

/**
 * An attachment of a mail. It is a document of `dms`: it has content (with its file name), full text and can
 * be attached to further objects. It is part of its mail and is deleted with it.
 */
@ns("mail")
export class MailAttachment extends Document {
  @partOf mail!: Ref<Mail, "attachments">;
}
