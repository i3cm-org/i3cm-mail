// Entry of the module's browser code: the frame imports modules/mail/mail.js. Each component is a
// class in a file of its own; only this file defines the tags.
import { MailCompose } from "./compose.ts";
import { LetterheadsElement } from "./letterheads.ts";
import { MailboxesElement } from "./mailboxes.ts";
import { MyMailboxElement } from "./my-mailbox.ts";
import { MailOperationForm } from "./operation-form.ts";
import { MailPrincipalPicker } from "./principal-picker.ts";
import { StockElement } from "./stock.ts";
import { MailWorkElement } from "./work.ts";

customElements.define("mail-operation-form", MailOperationForm);
customElements.define("mail-principal-picker", MailPrincipalPicker);
customElements.define("mail-mailboxes", MailboxesElement);
customElements.define("mail-stock", StockElement);
customElements.define("mail-my-mailbox", MyMailboxElement);
customElements.define("mail-letterheads", LetterheadsElement);
customElements.define("mail-compose", MailCompose);
customElements.define("mail-work", MailWorkElement);
