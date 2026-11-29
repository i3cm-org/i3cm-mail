## Typen
mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-Mail-description = Mail vom { $receivedAt }
mail-MailAttachment-name = { $title }
mail-MailAttachment-description = Mail-Anhang
mail-Mailbox-name = { $name }
mail-Mailbox-description = Postfach { $account } auf { $server }
mail-Mail-sendStatus-draft = Entwurf
mail-Mail-sendStatus-queued = In der Warteschlange
mail-Mail-sendStatus-sent = Gesendet
mail-Mail-sendStatus-failed = Fehlgeschlagen
mail-Mailbox-smtpSecurity-tls = TLS
mail-Mailbox-smtpSecurity-starttls = STARTTLS

## Sicht mailbox
mail-mailbox--label-_name = Mail-Ablage
mail-mailbox--mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-mailbox--label-sender = Absender
mail-mailbox--label-from = Adresse
mail-mailbox--label-subject = Betreff
mail-mailbox--label-received = Eingang
mail-mailbox--label-folder = Ordner
mail-mailbox--label-attachmentCount = Anhänge
mail-mailbox--label-attachments = Anhänge
mail-mailbox--label-embedded = Weitergeleitete Mails
mail-mailbox--label-file = Datei
mail-mailbox--label-title = Titel
mail-mailbox--label-added = Hinzugefügt
mail-mailbox--label-concerns = Betrifft
mail-mailbox--label-mails = Mails

## Sicht recipients
mail-recipients--label-_name = Mails nach Empfänger
mail-recipients--mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-recipients--label-_none = Ohne Empfänger
mail-recipients--label-sender = Absender
mail-recipients--label-from = Adresse
mail-recipients--label-subject = Betreff
mail-recipients--label-received = Eingang
mail-recipients--label-folder = Ordner
mail-recipients--label-attachmentCount = Anhänge
mail-recipients--label-attachments = Anhänge
mail-recipients--label-embedded = Weitergeleitete Mails
mail-recipients--label-file = Datei
mail-recipients--label-title = Titel
mail-recipients--label-added = Hinzugefügt
mail-recipients--label-concerns = Betrifft
mail-recipients--label-mails = Mails

## Sicht withAttachments
mail-withAttachments--label-_name = Mails mit Anhängen
mail-withAttachments--mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-withAttachments--label-sender = Absender
mail-withAttachments--label-from = Adresse
mail-withAttachments--label-subject = Betreff
mail-withAttachments--label-received = Eingang
mail-withAttachments--label-folder = Ordner
mail-withAttachments--label-attachmentCount = Anhänge
mail-withAttachments--label-attachments = Anhänge
mail-withAttachments--label-embedded = Weitergeleitete Mails
mail-withAttachments--label-file = Datei
mail-withAttachments--label-title = Titel
mail-withAttachments--label-added = Hinzugefügt
mail-withAttachments--label-concerns = Betrifft
mail-withAttachments--label-mails = Mails

## Sicht folders
mail-folders--label-_name = Mails nach Ordner
mail-folders--mail-Mail-name = { $sender } - { $title }
    .fallback = { $sender } - { $title } ({ TIME($receivedAt) })
mail-folders--label-_none = Ohne Ordner
mail-folders--label-sender = Absender
mail-folders--label-from = Adresse
mail-folders--label-subject = Betreff
mail-folders--label-received = Eingang
mail-folders--label-folder = Ordner
mail-folders--label-attachmentCount = Anhänge
mail-folders--label-attachments = Anhänge
mail-folders--label-embedded = Weitergeleitete Mails
mail-folders--label-file = Datei
mail-folders--label-title = Titel
mail-folders--label-added = Hinzugefügt
mail-folders--label-concerns = Betrifft
mail-folders--label-mails = Mails
