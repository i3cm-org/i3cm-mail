# Mail in the browser

From module 0.26.0 the frame of i3cm shows the work page **Mail** (`#p=mail`): today a button with
the mail icon in the header of the frame, later a row of the sidebar the kernel plans. Everything
the page shows comes from the server with your own rights, and the server checks every call it
makes: a button the page offers may still be refused, and the refusal is shown where you pressed
it.

## Who sees it

Everyone who reads a mailbox or may make one of their own: whoever holds the profile `mail:reader`
(or `drafter`, `sender`, `importer`, which include it), a seat of a mailbox room (`informed`,
`handler`, `responsible`, `owner`), or `mail:mailboxUser`. Tenant administrators see it too. A page
you may not see is simply not listed.

## Mailboxes

On the left are the mailboxes you read (your own and those shared with you), each with the number
of its mails. Choose one to see its mails. When you read none, the page leads to **My mailbox**,
where you can make a mailbox of your own (if you hold `mail:mailboxUser`).

## The list of mails

The mails of the mailbox chosen, newest first, with the columns date, from (for received mails) or
to (for drafts and sent mails), subject, number of attachments and state:

| State | Meaning |
|---|---|
| draft | written here, not sent yet (also after the sending was taken back) |
| being sent | placed for sending: the sending drone takes it |
| unclear | the last attempt to send it had an unclear outcome; a person decides (`resolveUnclear`) |
| sent | sent; it waits for bounces and then freezes |
| failed | the sending failed; it can be edited and sent again |
| received | fetched or imported into the mailbox |
| frozen | shown beside the state: the mail can no longer be changed |

**Search** looks through subject, sender and text with the full-text search of the kernel (the
last word also as the start of a word). **Load more** reads the next mails.

## Reading a mail

Choose a subject to read the mail: its header (from, to, cc, date, subject), its text, its
attachments (each a link to its document) and where it was found. The text is the mail's Markdown
text, shown through the frame's sanitizer with images as their alternative text, or else its plain
text. The HTML of a mail is never shown as HTML, so nothing in a mail runs or loads in the page.
A line above names the room that protects a mail against writing, when there is one.
**Open as object** shows the mail in the tree of the frame.

## Writing

- **New mail** makes a draft in the mailbox you choose (you need to be allowed to write drafts
  there: profile `drafter` or the seat `handler`).
- **Reply** fills in the recipient, the subject and the quoted text the module prepares; the draft
  answers the mail (In-Reply-To, References). **Reply to all** adds the mail's other recipients as
  Cc, without the mailbox's own address. Addresses the module left out are named above the form.
- **Forward** makes a draft with the mail quoted and its attachments, or with the original as an
  attachment; a text of your own goes above the quote.
- **Edit draft** changes the recipients, the subject and the text of a draft (written in Markdown).
  If someone else changed the draft meanwhile, your text stays in the form: open the draft again.
- **Send** places a draft for sending (you need to be allowed to send from the mailbox: profile
  `sender` or the seat `responsible`); **Take the sending back** withdraws it while the drone has
  not begun. Both ask first.

Addresses are plain addresses (`anna@example.org`), separated by commas. The form cannot attach
files yet; attachments of a forwarded mail go along.
