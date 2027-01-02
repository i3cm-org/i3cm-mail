// <mail-mailboxes>: the administration page of the mailboxes. A list of the mailboxes the caller
// reads (with a search), a form for a new mailbox (`createMailbox`) and, at the mailbox chosen,
// its two switches, the line of a protecting room, linking it to its room and the seats of that
// room. The server decides every call; the page offers what the frame offers.
import { I3cmElement, el, loadBatches, type Api } from "@i3cm/ui";
import { RetryKeys, attrsOf, errorView, getJson, isId, pageStyle, protectedLine, text, yesNo, type Obj, type T } from "./common.ts";
import type { FieldDef } from "./operation-form.ts";

export const MAILBOX = "mail:Mailbox";

/** The fields of `createMailbox`: every parameter the operation takes. */
export const CREATE_MAILBOX_SCHEMA: FieldDef[] = [
  { name: "name", labelKey: "mail-ui-field-name", label: "Name", kind: "text", required: true },
  { name: "server", labelKey: "mail-ui-field-server", label: "IMAP server", kind: "text", required: true },
  { name: "account", labelKey: "mail-ui-field-account", label: "Account", kind: "text", required: true },
  { name: "credentialRef", labelKey: "mail-ui-field-credentialRef", label: "Credential reference", kind: "text",
    hintKey: "mail-ui-hint-credentialRef", hint: "The name under which the drone keeps the password; never the password itself." },
  { name: "description", labelKey: "mail-ui-field-description", label: "Description", kind: "textarea" },
  { name: "readers", labelKey: "mail-ui-field-readers", label: "Readers", kind: "principals", multiple: true, include: ["person", "group", "drone"],
    hintKey: "mail-ui-hint-readers", hint: "Seated on the seat informed of the new mailbox's room, where you may grant memberships." },
  { name: "parent", labelKey: "mail-ui-field-parent", label: "Parent room", kind: "ref", refType: "base:Room",
    hintKey: "mail-ui-hint-parent", hint: "The room mail or a room below it; mail when empty." },
  { name: "smtpServer", labelKey: "mail-ui-field-smtpServer", label: "SMTP server", kind: "text" },
  { name: "smtpSecurity", labelKey: "mail-ui-field-smtpSecurity", label: "SMTP security", kind: "enum",
    options: [{ value: "tls", labelKey: "mail-Mailbox-smtpSecurity-tls", label: "TLS" }, { value: "starttls", labelKey: "mail-Mailbox-smtpSecurity-starttls", label: "STARTTLS" }] },
  { name: "smtpAccount", labelKey: "mail-ui-field-smtpAccount", label: "SMTP account", kind: "text" },
  { name: "smtpCredentialRef", labelKey: "mail-ui-field-smtpCredentialRef", label: "SMTP credential reference", kind: "text" },
  { name: "sendFrom", labelKey: "mail-ui-field-sendFrom", label: "Send from (address)", kind: "text" },
  { name: "appendSent", labelKey: "mail-ui-field-appendSent", label: "Store sent mails in the IMAP folder", kind: "boolean", default: false },
  { name: "depositWithPassword", labelKey: "mail-ui-field-depositWithPassword", label: "Deposit drafts with the IMAP password", kind: "boolean", default: false },
  { name: "fetch", labelKey: "mail-ui-field-fetch", label: "Fetch mails", kind: "boolean", default: true },
  { name: "sendRate", labelKey: "mail-ui-field-sendRate", label: "Mails per minute (1 to 600)", kind: "number" },
  { name: "sendWindow", labelKey: "mail-ui-field-sendWindow", label: "Send window (1 to 1000)", kind: "number" },
];

/** What the list and the detail show of a mailbox. */
export interface MailboxRow {
  id: string;
  version: number | null;
  name: string;
  server: string;
  account: string;
  access: string;
  depositWithPassword: boolean;
  fetch: boolean;
  connection: boolean;
  protectedBy: string | null;
  /**
   * Whether the caller may write the mailbox now (`_may` of `GET /v1/objects/{id}`, the part
   * `mail:Mailbox` where the kernel tells it by type); null where the answer does not say
   * (lists and batches send no `_may`).
   */
  mayWrite: boolean | null;
}

/** A mailbox as read: its attributes with the defaults the module applies. */
export function rowOf(o: Obj): MailboxRow {
  const a = attrsOf(o, MAILBOX);
  const s = (k: string) => (typeof a[k] === "string" ? a[k] as string : "");
  return {
    id: String(o.id ?? ""),
    version: typeof o._version === "number" ? o._version : null,
    name: s("name"),
    server: s("server"),
    account: s("account"),
    access: s("access") || "imap-password",
    depositWithPassword: a.depositWithPassword === true,
    fetch: a.fetch !== false,
    connection: typeof a.connection === "string" && a.connection !== "",
    protectedBy: typeof o.protectedBy === "string" && o.protectedBy ? o.protectedBy : null,
    mayWrite: mayWriteOf(o),
  };
}

/** `_may` of a mailbox read with `GET /v1/objects/{id}`: its part `mail:Mailbox`, else `write`. */
function mayWriteOf(o: Obj): boolean | null {
  const byType = o._may?.writeTypes?.[MAILBOX];
  if (typeof byType === "boolean") return byType;
  const w = o._may?.write;
  return typeof w === "boolean" ? w : null;
}

/**
 * The line of a protection at a chosen mailbox: the protecting room when the mailbox is
 * write-protected (`protectedBy`); without it, where the caller may not write the mailbox
 * (`_may`) and a room of the mailbox is protected (`roomProtected`), the note that it is written
 * only through an unprotected room of the mailbox. A mailbox that lies in an unprotected room as
 * well (a work room of the module) carries no `protectedBy`, and the kernel counts a right under
 * a protection only along a path outside protected rooms. Without any protection a missing right
 * is only that: no note.
 */
export function protectionOf(t: T, m: MailboxRow, api: Api | undefined, roomProtected = false): HTMLElement | null {
  const line = protectedLine(m.protectedBy, api);
  if (line) return line;
  if (m.mayWrite !== false || !roomProtected) return null;
  return el("p", { class: "mail-hint mail-write-note" },
    text(t, "mail-ui-write-unprotected-only", "Writing only through an unprotected room of the mailbox."));
}

/** The rooms an object names it lies in (`room`, `rooms`, `placements`). */
function roomsOfObj(o: Obj): string[] {
  const out: string[] = [];
  if (typeof o.room === "string") out.push(o.room);
  if (Array.isArray(o.rooms)) for (const x of o.rooms) if (typeof x === "string") out.push(x);
  if (Array.isArray(o.placements)) for (const p of o.placements as Array<{ room?: unknown }>) if (typeof p?.room === "string") out.push(p.room);
  return out;
}

/** Whether one of `rooms` is protected against writing (`GET /v1/rooms/{id}`, `protected`); a
 *  room the caller cannot read counts as not protected. */
export async function anyProtected(api: Api, rooms: string[]): Promise<boolean> {
  for (const room of [...new Set(rooms)]) {
    try {
      const v = (await getJson(api, `/v1/rooms/${encodeURIComponent(room)}`)) as { protected?: unknown };
      if (v?.protected === true) return true;
    } catch { /* not readable: not known as protected */ }
  }
  return false;
}

/** An item of `<base-list-view>`: the name, the access and server line, the switches as badge. */
export function itemOf(t: T, r: MailboxRow): { displayName: string; secondary: string; badge: string; icon: string; row: MailboxRow } {
  const flags = [
    text(t, "mail-ui-flag-fetch", "fetch: {v}", { v: yesNo(t, r.fetch) }),
    text(t, "mail-ui-flag-deposit", "deposit with password: {v}", { v: yesNo(t, r.depositWithPassword) }),
    text(t, "mail-ui-flag-connection", "connection: {v}", { v: yesNo(t, r.connection) }),
  ];
  if (r.protectedBy) flags.push(text(t, "mail-ui-flag-protected", "write-protected"));
  return {
    displayName: r.name || r.id,
    secondary: text(t, "mail-ui-mailbox-line", "{access} · {server} / {account}", { access: r.access, server: r.server, account: r.account }),
    badge: flags.join(" · "),
    icon: "object",
    row: r,
  };
}

type ListSource = (offset: number, limit: number, next: string | null) => Promise<{ items: unknown[]; next: string | null }>;

/**
 * One page of mailboxes for the list: `GET /v1/types/mail:Mailbox/objects` (paged by key with
 * `after`, the search slot with `q`), the objects read in batches for their attributes.
 */
export async function mailboxPage(api: Api, q: string, limit: number, after: string | null): Promise<{ rows: MailboxRow[]; next: string | null }> {
  let path = `/v1/types/${encodeURIComponent(MAILBOX)}/objects?limit=${limit}`;
  if (after) path += `&after=${encodeURIComponent(after)}`;
  if (q.trim().length >= 2) path += `&q=${encodeURIComponent(q.trim())}&prefix=true`;
  const list = (await getJson(api, path)) as Array<{ id?: unknown }>;
  const ids = (Array.isArray(list) ? list : []).map((x) => x?.id).filter((x): x is string => typeof x === "string");
  const objects = ids.length ? await loadBatches<Obj>(api, ids) : [];
  return { rows: objects.map(rowOf), next: ids.length >= limit ? ids[ids.length - 1] : null };
}

type ListView = HTMLElement & { source?: ListSource };
type Seats = HTMLElement & { api?: Api };

export class MailboxesElement extends I3cmElement {
  query = "";
  creating = false;
  selected: MailboxRow | null = null;
  room: string | null = null;
  /** A room of the chosen mailbox is protected against writing (asked only without the right). */
  roomProtected = false;
  /** The switches as edited, before they are saved. */
  draft: { depositWithPassword: boolean; fetch: boolean } | null = null;
  busy = false;
  message: HTMLElement | null = null;
  private list: ListView | null = null;
  private form: HTMLElement | null = null;
  private action: HTMLElement | null = null;
  /** The last link answered `more`: the person is told to press it again. */
  private moreNote = false;
  private seats: Seats | null = null;
  private detailBox: HTMLElement | null = null;
  private started = false;
  private readGen = 0;
  /** The element of the detail (`data-focus`) that had the focus when it was last drawn. */
  private lastFocus: string | null = null;
  /** Save again after a network failure: the same order with the same key. */
  private keys = new RetryKeys();

  override update(): void {
    if (!this.api) return;
    if (!this.started) {
      this.started = true;
      this.build();
    }
  }

  /** The source of the list for the current search. */
  source(): ListSource {
    const q = this.query;
    return async (_offset, limit, next) => {
      const { rows, next: after } = await mailboxPage(this.api, q, limit, next);
      return { items: rows.map((r) => itemOf(this.t, r)), next: after };
    };
  }

  private build(): void {
    const t = this.t;
    this.list = el("base-list-view", { label: text(t, "mail-ui-mailboxes", "Mailboxes") }) as ListView;
    this.list.addEventListener("open", (ev: Event) => {
      const it = (ev as CustomEvent).detail as { row?: MailboxRow } | null;
      if (it?.row) void this.select(it.row.id);
    });
    this.list.source = this.source();
    const search = el("input", { type: "search", class: "mail-search", "aria-label": text(t, "mail-ui-search-mailboxes", "Search mailboxes"),
      placeholder: text(t, "mail-ui-search-mailboxes", "Search mailboxes"),
      oninput: (ev: Event) => this.search(String((ev.target as HTMLInputElement | null)?.value ?? "")) });
    const newButton = el("button", { type: "button", class: "mail-new", "aria-expanded": "false", onclick: () => this.toggleCreate() },
      text(t, "mail-ui-new-mailbox", "New mailbox"));
    this.form = el("div", { class: "mail-create", hidden: true });
    this.detailBox = el("section", { class: "mail-detail", "aria-live": "polite" });
    this.replaceChildren(pageStyle(),
      el("h2", {}, text(t, "mail-page-mailboxes", "Mailboxes")),
      el("div", { class: "mail-toolbar" }, search, newButton),
      this.form, this.list, this.detailBox);
  }

  /** A new search: the list reads from the start. */
  search(q: string): void {
    this.query = q;
    if (this.list) this.list.source = this.source();
  }

  /** Show or hide the form for a new mailbox. */
  toggleCreate(): void {
    if (!this.form) return;
    this.creating = !this.creating;
    this.form.hidden = !this.creating;
    this.querySelector(".mail-new")?.setAttribute("aria-expanded", String(this.creating));
    if (this.creating && !this.form.children.length) {
      const f = el("mail-operation-form", { operation: "mail:createMailbox", "submit-label-key": "mail-ui-create-mailbox", "submit-label": "Create mailbox" }) as HTMLElement & { schema?: unknown };
      f.schema = CREATE_MAILBOX_SCHEMA;
      f.addEventListener("done", (ev: Event) => {
        const r = ((ev as CustomEvent).detail?.result ?? {}) as { mailbox?: unknown };
        this.search(this.query);
        if (isId(r.mailbox)) void this.select(r.mailbox);
      });
      // wired before it is put into the page: a form without api announces itself
      // (`i3cm-operation-form`) for the frame to wire it
      Object.assign(f, { api: this.api, mt: this.t });
      this.form.append(f);
    }
  }

  /** Choose a mailbox: read it and the room it points to. */
  async select(id: string): Promise<void> {
    const gen = ++this.readGen;
    this.message = null;
    try {
      const o = (await getJson(this.api, `/v1/objects/${encodeURIComponent(id)}`)) as Obj;
      const ends = (await getJson(this.api, `/v1/objects/${encodeURIComponent(id)}/ends/room?limit=1`)) as Array<{ id?: unknown }>;
      const r = Array.isArray(ends) ? ends.find((x) => typeof x?.id === "string")?.id : undefined;
      const row = rowOf(o);
      // without protectedBy and without the right: is a room of the mailbox protected?
      const protectedRoom = row.mayWrite === false && !row.protectedBy
        ? await anyProtected(this.api, [...(typeof r === "string" ? [r] : []), ...roomsOfObj(o)]) : false;
      if (gen !== this.readGen) return;
      const roomBefore = this.room, idBefore = this.selected?.id;
      this.selected = row;
      this.roomProtected = protectedRoom;
      this.room = typeof r === "string" ? r : null;
      this.draft = { depositWithPassword: this.selected.depositWithPassword, fetch: this.selected.fetch };
      if (idBefore !== id) { this.action = null; this.moreNote = false; }
      if (idBefore !== id || roomBefore !== this.room) this.seats = null;
    } catch (e) {
      if (gen !== this.readGen) return;
      this.selected = null;
      this.message = errorView(e, this.api);
    }
    this.drawDetail();
  }

  /** Save the switches that changed, against the version read. */
  async saveSwitches(): Promise<void> {
    const m = this.selected, d = this.draft;
    if (!m || !d || this.busy) return;
    const changed: Record<string, boolean> = {};
    if (d.depositWithPassword !== m.depositWithPassword) changed.depositWithPassword = d.depositWithPassword;
    if (d.fetch !== m.fetch) changed.fetch = d.fetch;
    if (!Object.keys(changed).length) {
      this.message = el("p", { class: "mail-status", role: "status" }, text(this.t, "mail-ui-nothing-changed", "Nothing changed."));
      this.drawDetail();
      return;
    }
    const order: Record<string, unknown> = { ops: [{ op: "update", id: m.id, types: { [MAILBOX]: changed } }] };
    if (m.version != null) order.expectVersions = { [m.id]: m.version };
    this.busy = true;
    this.drawDetail();
    try {
      await this.keys.post(this.api, "/v1/orders", order);
      this.busy = false;
      this.changed({ id: m.id });
      await this.select(m.id);
      // a failed read after saving keeps its message
      if (this.selected) this.message = el("p", { class: "mail-done", role: "status" }, text(this.t, "mail-ui-saved", "Saved."));
      if (this.list) this.list.source = this.source();
    } catch (e) {
      this.busy = false;
      const conflict = (e as { error_id?: unknown })?.error_id === "version.changed";
      if (conflict) {
        await this.select(m.id);
        // the state found, with only the switches this person changed put over it
        const draft = this.draft;
        if (draft) for (const k of Object.keys(changed) as Array<keyof typeof changed>) draft[k as "fetch" | "depositWithPassword"] = changed[k];
        // a failed read keeps its message
        if (this.selected) this.message = el("p", { class: "mail-error", role: "alert" },
          text(this.t, "mail-ui-conflict", "Someone else changed the mailbox meanwhile. The state found is shown; your switches are kept: save again."));
      } else {
        this.message = errorView(e, this.api);
      }
    }
    this.drawDetail();
  }

  private actionOf(m: MailboxRow): HTMLElement {
    if (this.action) return this.action;
    const a = el("base-action", { op: "mail/linkMailboxRoom", params: JSON.stringify({ id: m.id }) },
      text(this.t, "mail-ui-link-room", "Link to its room"));
    a.addEventListener("done", (ev: Event) => {
      const r = ((ev as CustomEvent).detail ?? {}) as { more?: unknown; next?: unknown };
      // a move that needs further calls goes on with the same action: the person presses it again
      const more = r.more === true && typeof r.next === "string";
      a.setAttribute("params", JSON.stringify(more ? { id: m.id, next: r.next } : { id: m.id }));
      this.moreNote = more;
      void this.select(m.id);
    });
    this.action = a;
    return a;
  }

  private seatsOf(m: MailboxRow, room: string): Seats {
    if (this.seats) return this.seats;
    const s = el("base-room-seats", { room, object: m.id, level: "4", heading: text(this.t, "mail-ui-seats", "Seats of the mailbox's room") }) as Seats;
    s.api = this.api;
    this.seats = s;
    return s;
  }

  drawDetail(): void {
    const box = this.detailBox;
    if (!box) return;
    const t = this.t, m = this.selected, d = this.draft;
    if (!m || !d) {
      box.replaceChildren(...(this.message ? [this.message] : []));
      return;
    }
    const dl = el("dl", { class: "mail-facts" },
      el("dt", {}, text(t, "mail-ui-field-name", "Name")), el("dd", {}, m.name),
      el("dt", {}, text(t, "mail-ui-access", "Access")), el("dd", {}, m.access),
      el("dt", {}, text(t, "mail-ui-field-server", "IMAP server")), el("dd", {}, m.server),
      el("dt", {}, text(t, "mail-ui-field-account", "Account")), el("dd", {}, m.account),
      el("dt", {}, text(t, "mail-ui-connection", "Mailbox connection")), el("dd", {}, yesNo(t, m.connection)),
      el("dt", {}, text(t, "mail-ui-room", "Room")), el("dd", {}, this.room ? text(t, "mail-ui-room-linked", "linked") : text(t, "mail-ui-no-room", "none: link the mailbox to its room")));
    const check = (key: "depositWithPassword" | "fetch", labelKey: string, label: string) =>
      el("label", { class: "mail-switch" },
        el("input", { type: "checkbox", class: `mail-switch-${key}`, "data-focus": `switch-${key}`, checked: d[key], disabled: this.busy,
          onchange: (ev: Event) => { if (this.draft) this.draft[key] = !!(ev.target as HTMLInputElement | null)?.checked; } }),
        " ", text(t, labelKey, label));
    const switches = el("fieldset", { class: "mail-switches" },
      el("legend", {}, text(t, "mail-ui-switches", "Switches")),
      check("depositWithPassword", "mail-ui-field-depositWithPassword", "Deposit drafts with the IMAP password"),
      check("fetch", "mail-ui-field-fetch", "Fetch mails"),
      el("button", { type: "button", class: "mail-save", "data-focus": "save", disabled: this.busy, onclick: () => void this.saveSwitches() }, text(t, "mail-ui-save", "Save")));
    // drawn anew: a switch or Save that had the focus has it again (while saving Save is
    // disabled, and the focus waits on the detail)
    const doc = globalThis.document as Document | undefined;
    // inside a shadow root the document names only its host
    const root = (box.getRootNode?.() ?? doc) as (Document | ShadowRoot | undefined);
    const active = root?.activeElement ?? doc?.activeElement ?? null;
    const had = active && box.contains(active) ? active.getAttribute("data-focus")
      // lost to the drawing while saving (on the page's body): the same place again
      : !active || active === doc?.body ? this.lastFocus : null;
    // kept only across a save under way; given back once, then forgotten
    this.lastFocus = this.busy ? had : null;
    box.replaceChildren(
      el("h3", {}, m.name || m.id),
      protectionOf(t, m, this.api, this.roomProtected) ?? "",
      dl, switches,
      this.message ?? "",
      el("div", { class: "mail-actions" }, this.actionOf(m),
        this.moreNote ? el("p", { class: "mail-status", role: "status" }, text(t, "mail-ui-link-more", "Not all mails were moved yet: press “Link to its room” again.")) : ""),
      this.room ? this.seatsOf(m, this.room) : "");
    if (had) box.querySelector<HTMLElement>(`[data-focus="${had}"]`)?.focus();
  }
}
