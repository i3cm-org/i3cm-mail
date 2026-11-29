## Types
mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-Mail-description = Mail received { $receivedAt }
mail-MailAttachment-name = { $title }
mail-MailAttachment-description = Mail attachment
mail-Mailbox-name = { $name }
mail-Mailbox-description = Mailbox { $account } at { $server }
mail-Mail-sendStatus-draft = Draft
mail-Mail-sendStatus-queued = Queued
mail-Mail-sendStatus-sent = Sent
mail-Mail-sendStatus-failed = Failed
mail-Mailbox-smtpSecurity-tls = TLS
mail-Mailbox-smtpSecurity-starttls = STARTTLS

## Aspect mailbox
mail-mailbox--label-_name = Mailbox
mail-mailbox--mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-mailbox--label-sender = Sender
mail-mailbox--label-from = Address
mail-mailbox--label-subject = Subject
mail-mailbox--label-received = Received
mail-mailbox--label-folder = Folder
mail-mailbox--label-attachmentCount = Attachments
mail-mailbox--label-attachments = Attachments
mail-mailbox--label-embedded = Forwarded mails
mail-mailbox--label-file = File
mail-mailbox--label-title = Title
mail-mailbox--label-added = Added
mail-mailbox--label-concerns = Concerns
mail-mailbox--label-mails = Mails

## Aspect recipients
mail-recipients--label-_name = Mails by recipient
mail-recipients--mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-recipients--label-_none = Without recipient
mail-recipients--label-sender = Sender
mail-recipients--label-from = Address
mail-recipients--label-subject = Subject
mail-recipients--label-received = Received
mail-recipients--label-folder = Folder
mail-recipients--label-attachmentCount = Attachments
mail-recipients--label-attachments = Attachments
mail-recipients--label-embedded = Forwarded mails
mail-recipients--label-file = File
mail-recipients--label-title = Title
mail-recipients--label-added = Added
mail-recipients--label-concerns = Concerns
mail-recipients--label-mails = Mails

## Aspect withAttachments
mail-withAttachments--label-_name = Mails with attachments
mail-withAttachments--mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-withAttachments--label-sender = Sender
mail-withAttachments--label-from = Address
mail-withAttachments--label-subject = Subject
mail-withAttachments--label-received = Received
mail-withAttachments--label-folder = Folder
mail-withAttachments--label-attachmentCount = Attachments
mail-withAttachments--label-attachments = Attachments
mail-withAttachments--label-embedded = Forwarded mails
mail-withAttachments--label-file = File
mail-withAttachments--label-title = Title
mail-withAttachments--label-added = Added
mail-withAttachments--label-concerns = Concerns
mail-withAttachments--label-mails = Mails

## Aspect folders
mail-folders--label-_name = Mails by folder
mail-folders--mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-folders--label-_none = Without folder
mail-folders--label-sender = Sender
mail-folders--label-from = Address
mail-folders--label-subject = Subject
mail-folders--label-received = Received
mail-folders--label-folder = Folder
mail-folders--label-attachmentCount = Attachments
mail-folders--label-attachments = Attachments
mail-folders--label-embedded = Forwarded mails
mail-folders--label-file = File
mail-folders--label-title = Title
mail-folders--label-added = Added
mail-folders--label-concerns = Concerns
mail-folders--label-mails = Mails
