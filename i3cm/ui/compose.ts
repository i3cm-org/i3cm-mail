// <mail-compose>: the form of the page Mail for a new draft, a reply, a forward and the edit of a
// draft. It only calls what the module and the kernel offer: `draft` (new, reply, reply to all),
// `forward`, and for an edit one order that writes the draft's recipients, subject and text
// against the version read. The addresses are lists, which the operation form of the frame has
// no field for, so the page brings this form of its own. The server checks every call.
import { ApiError, I3cmElement, el } from "@i3cm/ui";
import { RetryKeys, errorView, isId, text, type T } from "./common.ts";

/** What the form does. */
export type ComposeMode = "new" | "reply" | "replyAll" | "forward" | "edit";

/** The values of the form. `id` is the mail forwarded or the draft edited; `answering` the mail
 *  answered; `version` the draft's version read (edit). */
export interface ComposeValues {
  mailbox: string;
  to: string[];
  cc: string[];
  bcc: string[];
  subject: string;
  markdown: string;
  asAttachment: boolean;
  answering: string | null;
  id: string | null;
  version: number | null;
  /** The draft's text as read (edit); null when it has none. Only a changed text is written. */
  readMarkdown: string | null;
}

/** A mailbox the form offers to write from. */
export interface MailboxChoice { id: string; name: string }

/** The subject of a draft without one, as the module writes it (`title`). */
export const NO_SUBJECT = "(no subject)";

/** The addresses of a field: separated by commas, semicolons or blanks, each once (without case). */
export function splitAddresses(s: string): string[] {
  const out: string[] = [];
  for (const a of String(s ?? "").split(/[\s,;]+/)) {
    const x = a.trim();
    if (x && !out.some((y) => y.toLowerCase() === x.toLowerCase())) out.push(x);
  }
  return out;
}

/** Empty values, over which given ones are put. */
export function composeValues(v: Partial<ComposeValues> = {}): ComposeValues {
  return {
    mailbox: v.mailbox ?? "", to: [...(v.to ?? [])], cc: [...(v.cc ?? [])], bcc: [...(v.bcc ?? [])],
    subject: v.subject ?? "", markdown: v.markdown ?? "", asAttachment: v.asAttachment === true,
    answering: v.answering ?? null, id: v.id ?? null, version: v.version ?? null,
    readMarkdown: v.readMarkdown ?? null,
  };
}

/** To, Cc and Bcc together, each address once (compared without case), null when none. */
export function envelopeOf(v: Pick<ComposeValues, "to" | "cc" | "bcc">): string[] | null {
  const all = splitAddresses([...v.to, ...v.cc, ...v.bcc].join(","));
  return all.length ? all : null;
}

/** A list of addresses as sent: left out when empty. */
const listOf = (body: Record<string, unknown>, key: string, v: string[]) => { if (v.length) body[key] = v; };

/**
 * The call the form makes: the path and the body. New, reply and reply to all make a draft
 * (`draft`, with `answering` for a reply); forward calls `forward`; edit writes one order: the
 * recipients and the subject of the draft (`title` is what `send` takes, `(no subject)` without
 * one) and, only when it changed, its text (`dms:md`; emptied, a text that was there is ended),
 * expecting the version read.
 */
export function composeCall(mode: ComposeMode, v: ComposeValues): { path: string; body: Record<string, unknown> } {
  if (mode === "forward") {
    const body: Record<string, unknown> = { id: v.id };
    listOf(body, "to", v.to); listOf(body, "cc", v.cc); listOf(body, "bcc", v.bcc);
    if (v.mailbox) body.mailbox = v.mailbox;
    if (v.markdown.trim()) body.additionalText = { md: v.markdown };
    body.asAttachment = v.asAttachment;
    return { path: "/v1/modules/mail/ops/forward", body };
  }
  if (mode === "edit") {
    const subject = v.subject.trim();
    const mail: Record<string, unknown> = {
      to: v.to.length ? v.to : null, cc: v.cc.length ? v.cc : null, bcc: v.bcc.length ? v.bcc : null,
      subject: subject || null,
      // the envelope as `draft` writes it (each address once); `send` fixes it again
      recipients: envelopeOf(v),
    };
    const ops: unknown[] = [{ op: "update", id: v.id, types: { "mail:Mail": mail, "dms:Document": { title: subject || NO_SUBJECT } } }];
    if (v.markdown !== (v.readMarkdown ?? "")) {
      if (v.markdown.trim()) ops.push({ op: "text", id: v.id, textType: "dms:md", content: v.markdown });
      else if (v.readMarkdown != null) ops.push({ op: "text", id: v.id, textType: "dms:md", content: null });
    }
    const order: Record<string, unknown> = { ops };
    if (v.id && v.version != null) order.expectVersions = { [v.id]: v.version };
    return { path: "/v1/orders", body: order };
  }
  const body: Record<string, unknown> = { mailbox: v.mailbox };
  listOf(body, "to", v.to); listOf(body, "cc", v.cc); listOf(body, "bcc", v.bcc);
  if (v.subject.trim()) body.subject = v.subject;
  if (v.markdown.trim()) body.markdown = v.markdown;
  if (v.answering && (mode === "reply" || mode === "replyAll")) body.answering = v.answering;
  return { path: "/v1/modules/mail/ops/draft", body };
}

let seq = 0;

/**
 * `<mail-compose>`: set `api`, `t`, `mailboxes` (and `reread` for an edit) and then call
 * `start(mode, values)`. Events (bubbling; named apart from those of the frame's actions):
 * `compose-saved` with `{mail, mode, answer}` after the server took the call, `compose-cancel`.
 * A repeat of the same values after no answer, `idempotency.in_progress` or a gateway's 502, 503
 * or 504 goes with the same `Idempotency-Key`; changed values get a new one.
 */
export class MailCompose extends I3cmElement {
  mode: ComposeMode = "new";
  values: ComposeValues = composeValues();
  mailboxes: MailboxChoice[] = [];
  /** Warnings to show above the fields (the addresses `reply` left out). */
  notes: string[] = [];
  busy = false;
  failure: unknown = null;
  /** After a conflict while editing: reads the draft's version and text again (the page's). */
  reread: ((id: string) => Promise<{ version: number | null; readMarkdown: string | null }>) | null = null;
  /** The edit met a newer version: the form offers to read it again, the values typed stay. */
  conflict = false;
  private keys = new RetryKeys();
  private uid = `mc${++seq}`;

  override update(): void { /* drawn by start() */ }

  /** Open the form for a mode with its values. */
  start(mode: ComposeMode, values: Partial<ComposeValues>, notes: string[] = []): void {
    this.mode = mode;
    this.values = composeValues(values);
    if (!this.values.mailbox && mode !== "forward" && mode !== "edit" && this.mailboxes.length === 1) this.values.mailbox = this.mailboxes[0].id;
    this.notes = notes;
    this.failure = null;
    this.conflict = false;
    this.busy = false;
    this.keys = new RetryKeys();
    this.draw();
    (this.querySelector<HTMLElement>("[data-focus=\"first\"]"))?.focus();
  }

  private heading(t: T): string {
    switch (this.mode) {
      case "reply": return text(t, "mail-ui-compose-reply", "Reply");
      case "replyAll": return text(t, "mail-ui-compose-reply-all", "Reply to all");
      case "forward": return text(t, "mail-ui-compose-forward", "Forward");
      case "edit": return text(t, "mail-ui-compose-edit", "Edit draft");
      default: return text(t, "mail-ui-compose-new", "New mail");
    }
  }

  private field(key: string, label: string, input: HTMLElement, hint?: string): HTMLElement {
    const id = `${this.uid}-${key}`;
    input.setAttribute("id", id);
    const hintEl = hint ? el("span", { class: "mail-hint", id: `${id}-hint` }, hint) : null;
    if (hintEl) input.setAttribute("aria-describedby", `${id}-hint`);
    return el("div", { class: `mail-field mail-compose-${key}` }, el("label", { for: id }, label), input, hintEl);
  }

  draw(): void {
    const t = this.t as T, v = this.values, busy = this.busy;
    const addr = (key: "to" | "cc" | "bcc", label: string, first = false) => {
      const input = el("input", { type: "text", class: `mail-compose-input-${key}`, value: v[key].join(", "), disabled: busy, "data-focus": first ? "first" : key,
        oninput: (ev: Event) => { this.values[key] = splitAddresses(String((ev.target as HTMLInputElement | null)?.value ?? "")); } }) as HTMLInputElement;
      input.value = v[key].join(", ");
      return this.field(key, label, input, first ? text(t, "mail-ui-compose-addresses-hint", "Plain addresses, separated by commas.") : undefined);
    };
    const rows: Array<HTMLElement | null> = [];
    if (this.mode !== "edit") {
      const select = el("select", { class: "mail-compose-input-mailbox", disabled: busy, "data-focus": this.mode === "forward" ? "mailbox" : "first",
        onchange: (ev: Event) => { this.values.mailbox = String((ev.target as HTMLSelectElement | null)?.value ?? ""); } },
      this.mode === "forward" ? el("option", { value: "", selected: v.mailbox === "" }, text(t, "mail-ui-compose-mailbox-of-mail", "The mailbox of the mail")) : el("option", { value: "", selected: v.mailbox === "" }, "—"),
      ...this.mailboxes.map((m) => el("option", { value: m.id, selected: m.id === v.mailbox }, m.name || m.id))) as HTMLSelectElement;
      select.value = v.mailbox;
      rows.push(this.field("mailbox", text(t, "mail-ui-compose-from", "From mailbox"), select));
    }
    rows.push(addr("to", text(t, "mail-ui-compose-to", "To"), this.mode === "edit" || this.mode === "forward"));
    rows.push(addr("cc", text(t, "mail-ui-compose-cc", "Cc")));
    rows.push(addr("bcc", text(t, "mail-ui-compose-bcc", "Bcc")));
    if (this.mode !== "forward") {
      const subject = el("input", { type: "text", class: "mail-compose-input-subject", value: v.subject, disabled: busy, "data-focus": "subject",
        oninput: (ev: Event) => { this.values.subject = String((ev.target as HTMLInputElement | null)?.value ?? ""); } }) as HTMLInputElement;
      subject.value = v.subject;
      rows.push(this.field("subject", text(t, "mail-ui-compose-subject", "Subject"), subject));
    }
    const body = el("textarea", { class: "mail-compose-input-markdown", rows: "12", disabled: busy, "data-focus": "markdown",
      oninput: (ev: Event) => { this.values.markdown = String((ev.target as HTMLTextAreaElement | null)?.value ?? ""); } }, v.markdown) as HTMLTextAreaElement;
    body.value = v.markdown;
    rows.push(this.field("markdown", this.mode === "forward" ? text(t, "mail-ui-compose-additional", "Text above the forwarded mail") : text(t, "mail-ui-compose-text", "Text"), body,
      text(t, "mail-ui-compose-markdown-hint", "Markdown.")));
    if (this.mode === "forward") {
      rows.push(el("label", { class: "mail-switch mail-compose-as-attachment" },
        el("input", { type: "checkbox", class: "mail-compose-input-asAttachment", checked: v.asAttachment, disabled: busy,
          onchange: (ev: Event) => { this.values.asAttachment = !!(ev.target as HTMLInputElement | null)?.checked; } }),
        " ", text(t, "mail-ui-compose-as-attachment", "Forward the original as an attachment")));
    }
    const submitLabel = this.mode === "edit" ? text(t, "mail-ui-save", "Save")
      : this.mode === "forward" ? text(t, "mail-ui-compose-make-forward", "Make the forward draft")
      : text(t, "mail-ui-compose-make-draft", "Save as draft");
    const buttons = el("div", { class: "mail-form-buttons" },
      el("button", { type: "button", class: "mail-compose-submit", disabled: busy, "aria-busy": busy ? "true" : false, onclick: () => void this.submit() }, busy ? text(t, "mail-form-sending", "Sending…") : submitLabel),
      el("button", { type: "button", class: "mail-compose-cancel", disabled: busy, onclick: () => this.dispatchEvent(new CustomEvent("compose-cancel", { bubbles: true })) }, text(t, "mail-ui-cancel", "Cancel")));
    this.replaceChildren(
      el("section", { class: "mail-compose-box", "aria-label": this.heading(t) },
        el("h3", {}, this.heading(t)),
        ...this.notes.map((n) => el("p", { class: "mail-hint mail-compose-note" }, n)),
        ...rows,
        this.failure ? errorView(this.failure, this.api) : null,
        this.conflict && this.reread ? el("button", { type: "button", class: "mail-compose-reread", disabled: busy, onclick: () => void this.readAgain() },
          text(t, "mail-ui-compose-reread", "Read the draft again")) : null,
        buttons));
  }

  /** After a conflict: take the draft's current version and text as the base, keep every value
   *  typed; saving then writes them over that version. */
  async readAgain(): Promise<void> {
    const id = this.values.id, reread = this.reread;
    if (!this.conflict || !reread || !isId(id) || this.busy) return;
    this.busy = true;
    this.draw();
    try {
      const { version, readMarkdown } = await reread(id);
      this.values.version = version;
      this.values.readMarkdown = readMarkdown;
      this.conflict = false;
      this.failure = null;
      this.notes = [...this.notes, text(this.t as T, "mail-ui-compose-reread-done", "The draft was read again; your values are kept. Save to write them over the newer version.")];
    } catch (e) {
      this.failure = e;
    }
    this.busy = false;
    this.draw();
  }

  /** Send the form; true once the server took it. */
  async submit(): Promise<boolean> {
    if (this.busy) return false;
    const t = this.t as T, v = this.values;
    if ((this.mode !== "edit" && this.mode !== "forward" && !isId(v.mailbox)) || ((this.mode === "edit" || this.mode === "forward") && !isId(v.id))
      || (this.mode === "edit" && v.version == null)) {
      this.failure = new Error(text(t, "mail-ui-compose-no-mailbox", "Choose the mailbox to write from."));
      this.draw();
      return false;
    }
    const { path, body } = composeCall(this.mode, v);
    this.busy = true;
    this.failure = null;
    this.draw();
    let answer: unknown;
    try {
      answer = await this.keys.post(this.api, path, body);
    } catch (e) {
      this.busy = false;
      this.conflict = this.mode === "edit" && e instanceof ApiError && e.error_id === "version.changed";
      this.failure = this.conflict
        ? new Error(text(t, "mail-ui-compose-conflict", "Someone else changed the draft meanwhile. Your values are kept: read the draft again, then save."))
        : e;
      this.draw();
      this.querySelector<HTMLElement>(".mail-compose-submit")?.focus();
      return false;
    }
    this.busy = false;
    const mail = this.mode === "edit" ? v.id : (answer as { mail?: unknown } | null)?.mail;
    this.dispatchEvent(new CustomEvent("compose-saved", { detail: { mail: isId(mail) ? mail : null, mode: this.mode, answer }, bubbles: true }));
    return true;
  }
}
