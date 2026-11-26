## Types
mail-Mail-name = { $sender } - { $subject }
    .fallback = { $sender } - { $subject } ({ TIME($receivedAt) })
mail-Mail-description = Mail received { $receivedAt }
mail-MailAttachment-name = { $title }
mail-MailAttachment-description = Mail attachment

## Aspect mailbox
mail-mailbox--label-_name = Mailbox
mail-mailbox--mail-Mail-name = { $sender } - { $subject }
    .fallback = { $sender } - { $subject } ({ TIME($receivedAt) })
mail-mailbox--mail-Mail-description = Arrived { $receivedAt }
mail-mailbox--label-sender = Sender
mail-mailbox--label-subject = Subject
mail-mailbox--label-received = Received
mail-mailbox--label-attachmentCount = Attachments
mail-mailbox--label-attachments = Attachments
mail-mailbox--label-file = File
mail-mailbox--label-title = Title
mail-mailbox--label-added = Added
mail-mailbox--label-concerns = Concerns

## Aspect recipients
mail-recipients--label-_name = Mails by recipient
mail-recipients--mail-Mail-name = { $sender } - { $subject }
    .fallback = { $sender } - { $subject } ({ TIME($receivedAt) })
mail-recipients--label-sender = Sender
mail-recipients--label-subject = Subject
mail-recipients--label-received = Received
mail-recipients--label-_none = Without recipient
mail-recipients--label-attachments = Attachments

## Aspect withAttachments
mail-withAttachments--label-_name = Mails with attachments
mail-withAttachments--mail-Mail-name = { $sender } - { $subject }
    .fallback = { $sender } - { $subject } ({ TIME($receivedAt) })
mail-withAttachments--label-sender = Sender
mail-withAttachments--label-subject = Subject
mail-withAttachments--label-received = Received
mail-withAttachments--label-attachmentCount = Attachments
mail-withAttachments--label-attachments = Attachments
mail-withAttachments--label-file = File
mail-withAttachments--label-title = Title
mail-withAttachments--label-added = Added
mail-withAttachments--label-concerns = Concerns
