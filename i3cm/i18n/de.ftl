## Typen
mail-Mail-name = { $sender } - { $subject }
    .fallback = { $sender } - { $subject } ({ TIME($receivedAt) })
mail-Mail-description = Mail vom { $receivedAt }
mail-MailAttachment-name = { $title }
mail-MailAttachment-description = Mail-Anhang

## Sicht mailbox
mail-mailbox--label-_name = Mail-Ablage
mail-mailbox--mail-Mail-name = { $sender } - { $subject }
    .fallback = { $sender } - { $subject } ({ TIME($receivedAt) })
mail-mailbox--mail-Mail-description = Eingegangen am { $receivedAt }
mail-mailbox--label-sender = Absender
mail-mailbox--label-subject = Betreff
mail-mailbox--label-received = Empfangen
mail-mailbox--label-attachmentCount = Anzahl Anhänge
mail-mailbox--label-attachments = Anhänge
mail-mailbox--label-file = Datei
mail-mailbox--label-title = Titel
mail-mailbox--label-added = Hinzugefügt
mail-mailbox--label-concerns = Bezüge

## Sicht recipients
mail-recipients--label-_name = Mails nach Empfänger
mail-recipients--mail-Mail-name = { $sender } - { $subject }
    .fallback = { $sender } - { $subject } ({ TIME($receivedAt) })
mail-recipients--label-sender = Absender
mail-recipients--label-subject = Betreff
mail-recipients--label-received = Empfangen
mail-recipients--label-_none = Ohne Empfänger
mail-recipients--label-attachments = Anhänge

## Sicht withAttachments
mail-withAttachments--label-_name = Mails mit Anhängen
mail-withAttachments--mail-Mail-name = { $sender } - { $subject }
    .fallback = { $sender } - { $subject } ({ TIME($receivedAt) })
mail-withAttachments--label-sender = Absender
mail-withAttachments--label-subject = Betreff
mail-withAttachments--label-received = Empfangen
mail-withAttachments--label-attachmentCount = Anzahl Anhänge
mail-withAttachments--label-attachments = Anhänge
mail-withAttachments--label-file = Datei
mail-withAttachments--label-title = Titel
mail-withAttachments--label-added = Hinzugefügt
mail-withAttachments--label-concerns = Bezüge
