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
of mails linked to it that you read (a mail nested in another one may count too). This is a
limit of the kernel: up to 1000 are counted, from kernel 0.13.0-beta.9 the full count; a larger
mailbox shows "1000+". The numbers come in after the mailboxes are shown; the counts and the
reading of the list and of a mail share a limit of four requests at a time, so the list of a
mailbox is never held up by more than those, and a list you left stops its requests. Choose one to see its mails. When you read none, the page leads to **My mailbox**,
where you can make a mailbox of your own (if you hold `mail:mailboxUser`).

## The list of mails

The mails of the mailbox chosen, newest first, with the columns date, from (for received mails) or
to (for drafts and sent mails), subject, number of attachments, state and direction:

| State | Meaning |
|---|---|
| draft | written here, not sent yet (also after the sending was taken back) |
| being sent | placed for sending: the sending drone takes it |
| unclear | the last attempt to send it had an unclear outcome; a person with `mail:sender` decides with the operation `resolveUnclear`, which this page does not offer |
| sending failed, waiting | the kernel's failure of the sending hangs; it is decided in the failure list |
| sent | sent; it waits for bounces and then freezes |
| failed | the sending failed; it can be edited and sent again |
| received | fetched or imported into the mailbox |
| frozen | shown beside the state: the mail can no longer be changed |

The column **Direction** says whether a mail was *received* or *sent* (sent from the mailbox or
written here); *direction unknown* for a mail stored before module 0.27.0 that the administrator's
stock run has not reached yet. The importer names it when it knows it; otherwise the module decides
by the folder and the sender, so a mail you sent to yourself counts as received. The choice
**Show** beside the search keeps all mails, the received ones or the sent ones in the list (among
the mails the page has read; it asks the server nothing).

**Search** looks through what the kernel's full-text index holds of a mail (its subject and its
texts; the last word also as the start of a word). The page reads the 2,000 mails most recently
linked to a mailbox and sorts them itself, so new mails and new drafts are always there; in a larger
mailbox it says "Showing the 2000 most recent of N mails" (or "the 2000 most recent mails" when the
number is "1000+"), and **Load more** reads the next 2,000
older ones. A search shows its most recent 2,000 hits the same way.

## Reading a mail

Choose a subject to read the mail: its header (from, to, cc, date, subject, state, direction), its
text, its attachments (each a link to its document) and where it was found (the program that
brought it with its version, as the importer names itself, or how: fetched from the server,
imported from a file, mail program). The text is the mail's Markdown
text, shown through the frame's sanitizer with images as their alternative text, or else its plain
text. The HTML of a mail is never shown as HTML, so nothing in a mail runs or loads in the page.
A line above names the room that protects a mail against writing, when there is one.
**Open as object** shows the mail in the tree of the frame.

## Writing

- **New mail** makes a draft in the mailbox you choose (you need to be allowed to write drafts
  there: profile `drafter` or the seat `handler`).
- **Reply** fills in the recipient, the subject and the line naming who wrote (the module quotes
  no text of the mail); the draft
  answers the mail (In-Reply-To, References). **Reply to all** adds the mail's other recipients as
  Cc, as plain addresses, without the mailbox's own addresses. Entries that are no plain address
  (a group, a name only) are left out and named above the form.
- **Forward** makes a draft with the mail quoted and its attachments, or with the original as an
  attachment; a text of your own goes above the quote.
- **Edit draft** changes the recipients, the subject and the text of a draft (written in Markdown).
  If someone else changed the draft meanwhile, your values stay in the form: **Read the draft
  again** reads the newer version. Each field you did not change then shows the newer value; the
  fields you changed keep your values, and the form names those the other person changed as well.
  Saving writes that over the newer version. A draft whose text could not be read is not offered
  for editing. An address that is not a plain address is refused before anything is written.
- **Send** places a draft for sending (you need to be allowed to send from the mailbox: profile
  `sender` or the seat `responsible`); **Take the sending back** withdraws it while the drone has
  not begun. Both ask first. What the server answered (with its warnings) stays under the mail
  after its state changed.

Choosing another mail or another mailbox closes an open form. While the form is being saved, the
page waits for the answer first. When you typed something in it that is not saved yet, the page
asks first whether to discard it; if you say no, the form and what you typed stay.

Addresses are plain addresses (`anna@example.org`), separated by commas. The form cannot attach
files yet; attachments of a forwarded mail go along. A forward draft lists them under
**Forwarded with this mail** (the attachments of the original, or the original itself when it is
forwarded as an attachment), and the Attachments column counts them.
