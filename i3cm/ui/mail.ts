// Entry of the module's browser code: the frame imports modules/mail/mail.js. Each component is a
// class in a file of its own; only this file defines the tags.
import { MailOperationForm } from "./operation-form.ts";
import { MailPrincipalPicker } from "./principal-picker.ts";

customElements.define("mail-operation-form", MailOperationForm);
customElements.define("mail-principal-picker", MailPrincipalPicker);
