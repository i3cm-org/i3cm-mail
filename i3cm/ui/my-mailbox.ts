// <mail-my-mailbox>: the page of a person's own mailbox. It tells whether the person has one
// (name, account, access) and offers to make one (`createOwnMailbox`, for people only). The own
// mailbox is the one whose room the person holds the seat `owner` of itself, not through a group,
// with `server` `client`: the rule the module follows.
import { I3cmElement, el, loadBatches, type Api } from "@i3cm/ui";
import { attrsOf, errorView, getJson, isId, pageStyle, text, type Obj, type T } from "./common.ts";
import { MAILBOX } from "./mailboxes.ts";
import type { FieldDef } from "./operation-form.ts";

export const CREATE_OWN_SCHEMA: FieldDef[] = [
  { name: "account", labelKey: "mail-ui-field-own-account", label: "Address", kind: "text", required: true,
    hintKey: "mail-ui-hint-own-account", hint: "The address of the mailbox your mail client reads." },
  { name: "name", labelKey: "mail-ui-field-name", label: "Name", kind: "text", hintKey: "mail-ui-hint-own-name", hint: "The address when empty." },
  { name: "description", labelKey: "mail-ui-field-description", label: "Description", kind: "textarea" },
];

/** Mailboxes with `server` `client` read per page when the seat names no mailbox, and the most
 *  pages read (20 000 mailboxes). */
export const OWN_PAGE = 500;
const OWN_PAGES = 40;

/** A seat of `GET /v1/me/seats` (the fields read here). */
interface SeatEntry { room?: unknown; seat?: unknown; kind?: unknown; via?: unknown; serves?: Array<{ id?: unknown }> }

/** What the page shows of the own mailbox. */
export interface OwnMailbox { id: string; name: string; account: string; access: string }

const roomsOf = (o: Obj): string[] => {
  const out: string[] = [];
  if (typeof o.room === "string") out.push(o.room);
  if (Array.isArray(o.rooms)) for (const r of o.rooms) if (typeof r === "string") out.push(r);
  if (Array.isArray(o.placements)) for (const p of o.placements as Array<{ room?: unknown }>) if (typeof p?.room === "string") out.push(p.room);
  return out;
};

/**
 * The caller's own mailboxes: the rooms of kind `mail:mailbox` where it holds `owner` directly;
 * the mailbox each serves (from `serves`, else among the mailboxes with `server` `client` the
 * caller reads, by the room they lie in), with `server` `client`.
 */
export async function findOwn(api: Api): Promise<OwnMailbox[]> {
  const answer = (await getJson(api, "/v1/me/seats")) as { seats?: SeatEntry[] };
  const seats = (answer?.seats ?? []).filter((s) => s.kind === "mail:mailbox" && s.seat === "owner" && s.via == null && typeof s.room === "string");
  if (!seats.length) return [];
  const rooms = new Set(seats.map((s) => String(s.room).toLowerCase()));
  let ids = seats.flatMap((s) => (s.serves ?? []).map((x) => x?.id)).filter(isId);
  let objects: Obj[] = ids.length ? await loadBatches<Obj>(api, ids) : [];
  if (!objects.length) {
    // page by page (by key, `after`) until the own one is found or the list ends
    const where = encodeURIComponent("server = 'client'");
    let after: string | null = null;
    for (let page = 0; page < OWN_PAGES && !objects.length; page++) {
      const list = (await getJson(api, `/v1/types/${encodeURIComponent(MAILBOX)}/objects?where=${where}&limit=${OWN_PAGE}${after ? `&after=${encodeURIComponent(after)}` : ""}`)) as Array<{ id?: unknown }>;
      ids = (Array.isArray(list) ? list : []).map((x) => x?.id).filter(isId);
      objects = (ids.length ? await loadBatches<Obj>(api, ids) : []).filter((o) => roomsOf(o).some((r) => rooms.has(r.toLowerCase())));
      if (ids.length < OWN_PAGE) break;
      after = ids[ids.length - 1];
    }
  }
  return objects.map((o) => ({ o, a: attrsOf(o, MAILBOX) })).filter(({ a }) => a.server === "client").map(({ o, a }) => ({
    id: String(o.id),
    name: typeof a.name === "string" ? a.name : "",
    account: typeof a.account === "string" ? a.account : "",
    access: typeof a.access === "string" ? a.access : "client",
  }));
}

type Form = HTMLElement & { schema?: unknown };

export class MyMailboxElement extends I3cmElement {
  own: OwnMailbox[] = [];
  loaded = false;
  error: unknown = null;
  private form: Form | null = null;
  private started = false;

  override update(): void {
    if (!this.api) return;
    if (!this.started) {
      this.started = true;
      void this.load();
    }
  }

  async load(): Promise<void> {
    try {
      this.own = await findOwn(this.api);
      this.error = null;
    } catch (e) {
      this.error = e;
    }
    this.loaded = true;
    this.draw();
  }

  private formOf(): Form {
    if (this.form) return this.form;
    const f = el("mail-operation-form", { operation: "mail:createOwnMailbox", "submit-label-key": "mail-ui-create-own", "submit-label": "Create my mailbox" }) as Form;
    f.schema = CREATE_OWN_SCHEMA;
    f.addEventListener("done", () => void this.load());
    Object.assign(f, { api: this.api, mt: this.t });
    this.form = f;
    return f;
  }

  draw(): void {
    const t = this.t as T;
    const head = el("h2", {}, text(t, "mail-page-my-mailbox", "My mailbox"));
    if (!this.loaded) {
      this.replaceChildren(pageStyle(), head, el("p", { class: "mail-status", "aria-busy": "true" }, text(t, "mail-ui-loading", "Loading…")));
      return;
    }
    if (this.error) {
      this.replaceChildren(pageStyle(), head, errorView(this.error, this.api),
        el("button", { type: "button", class: "mail-retry", onclick: () => void this.load() }, text(t, "mail-ui-retry", "Try again")));
      return;
    }
    if (!this.own.length) {
      this.replaceChildren(pageStyle(), head,
        el("p", { class: "mail-status" }, text(t, "mail-ui-no-own", "You have no mailbox of your own yet.")),
        el("p", { class: "mail-hint" }, text(t, "mail-ui-own-hint", "Your own mailbox holds the mails your mail client brings in; only you read it.")),
        this.formOf());
      return;
    }
    this.replaceChildren(pageStyle(), head,
      el("p", { class: "mail-status" }, text(t, "mail-ui-has-own", "You have a mailbox of your own.")),
      ...this.own.map((m) => el("dl", { class: "mail-facts" },
        el("dt", {}, text(t, "mail-ui-field-name", "Name")), el("dd", {}, m.name),
        el("dt", {}, text(t, "mail-ui-field-own-account", "Address")), el("dd", {}, m.account),
        el("dt", {}, text(t, "mail-ui-access", "Access")), el("dd", {}, m.access))));
  }
}
